//! 应用状态与逻辑（与界面框架无关的部分），以及 CPUI 的 App 入口。
//!
//! 帧路径：libmpv 渲染线程产出 RGBA → 每路最新帧信箱 → `update` 取帧并新建 Bitmap →
//! `ui` 以 1:1 像素绘制；pacer 线程每 16.67 ms 调用一次 `Waker::wake`。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpui::{App, AppControl, Appearance, Bitmap, Options, Ui, Waker};

use crate::combination::{CombinationSignature, CombinationWatch};
use crate::files::FilesPanelState;
use crate::keypoll::{advance_hold, HoldAction, HoldState, KeyPoll};
use crate::layout::{self, Layout, Ratios, Splitter};
use crate::model;
use crate::player::{MpvLibrary, MpvPlayer, PlaybackStatus};
use crate::stats::{self, PaneReport, PaneStat, Stats};
use crate::storage::{self, CombinationEntry, CombinationStore, HistoryEntry, HistoryStore, Settings};
use crate::theme;
use crate::video::{self, RenderJob, RenderState};

/// 顶栏高度（逻辑像素）。
pub const TOOLBAR_HEIGHT: f32 = 50.0;
/// 底栏高度（逻辑像素）。
pub const FOOTER_HEIGHT: f32 = 28.0;
/// 历史自动落盘间隔。
pub const HISTORY_SAVE_INTERVAL: Duration = Duration::from_secs(5);
/// 状态刷新（进度条、待处理的续播跳转）的节拍间隔。
pub const TICK_INTERVAL: Duration = Duration::from_millis(200);
/// pacer 的唤醒周期（约 60 Hz）。
const PACER_PERIOD: Duration = Duration::from_nanos(16_666_667);

/// 侧边面板种类，同一时刻最多打开一个。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    /// 文件浏览器。
    Files,
    /// 播放历史与历史组合。
    History,
    /// 设置。
    Settings,
}

/// 历史面板的两个标签页。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryTab {
    /// 播放历史。
    Plays,
    /// 历史组合。
    Combinations,
}

/// 居中的通知对话框内容。
#[derive(Clone, Debug, Default)]
pub struct Notice {
    /// 标题。
    pub title: String,
    /// 正文。
    pub message: String,
}

/// 正在拖动的布局分隔线。
#[derive(Clone, Copy, Debug)]
pub struct SplitDrag {
    /// 被拖动的分隔线方向；交叉点为 [`Splitter::Both`]，移动后锁定为单个方向。
    pub split: Splitter,
    /// 指针到竖向分隔线左边缘的偏移（逻辑像素）。
    pub offset_x: f32,
    /// 指针到横向分隔线上边缘的偏移（逻辑像素）。
    pub offset_y: f32,
    /// 按下时的舞台坐标 x（逻辑像素）。
    pub origin_x: f32,
    /// 按下时的舞台坐标 y（逻辑像素）。
    pub origin_y: f32,
}

/// 一个播放槽位（最多四路）。
pub struct Slot {
    /// 已打开文件的路径；None 表示空槽。
    pub path: Option<String>,
    /// libmpv 播放器。
    pub player: Option<Arc<MpvPlayer>>,
    /// 该路选中的基线倍速。
    pub base_rate: f64,
    /// 该路选中的跳转档位（秒）。
    pub step_seconds: i64,
    /// 等待时长有效后执行的续播跳转（毫秒）。
    pub pending_seek: Option<i64>,
    /// 槽位代号，每次装载/清空都会递增，用于丢弃旧帧。
    pub epoch: u64,
    /// 当前用于显示的位图。
    pub frame: Option<Bitmap>,
    /// 已安装的帧序号，用于统计 shown。
    pub frame_seq: u64,
    /// 已展示过的帧序号。
    pub shown_seq: u64,
    /// 最近一帧随带的状态快照。
    pub status: PlaybackStatus,
    /// 最近一帧的实际物理像素尺寸。
    pub bitmap_px: (u32, u32),
    /// 从信箱取走的帧数。
    pub consumed: u64,
}

impl Slot {
    /// 创建空槽：无文件、默认倍速 1.0、档位 10 秒，代号为 `epoch`。
    fn new(epoch: u64) -> Self {
        Self {
            path: None,
            player: None,
            base_rate: 1.0,
            step_seconds: 10,
            pending_seek: None,
            epoch,
            frame: None,
            frame_seq: 0,
            shown_seq: 0,
            status: PlaybackStatus::default(),
            bitmap_px: (0, 0),
            consumed: 0,
        }
    }

    /// 清空槽位并换成新代号 `epoch`。
    fn clear(&mut self, epoch: u64) {
        *self = Self::new(epoch);
    }

    /// 槽位是否已装载文件。
    pub fn loaded(&self) -> bool {
        self.path.is_some() && self.player.is_some()
    }
}

/// 应用全部状态。
pub struct AppState {
    /// 已保存的设置。
    pub settings: Settings,
    settings_path: PathBuf,
    /// 播放历史。
    pub history: HistoryStore,
    history_path: PathBuf,
    /// 历史组合。
    pub combinations: CombinationStore,
    combinations_path: PathBuf,
    /// 历史组合里缺失文件的路径集合。
    pub combo_missing_paths: BTreeSet<String>,
    combo_watch: CombinationWatch,
    /// 设置面板中「播放历史」开关的草稿。
    pub settings_history_draft: bool,
    /// 设置面板中倍速列表输入框。
    pub draft_rates: String,
    /// 设置面板中跳转档位输入框。
    pub draft_steps: String,
    /// 设置面板中组合等待输入框。
    pub draft_wait: String,
    /// 当前打开的面板。
    pub panel: Option<Panel>,
    /// 当前通知；非 None 时通知对话框优先显示。
    pub notice: Option<Notice>,
    /// 历史面板当前标签页。
    pub history_tab: HistoryTab,
    /// 文件面板状态。
    pub files: FilesPanelState,
    mpv_api: Option<Arc<MpvLibrary>>,
    /// 四个播放槽位。
    pub slots: [Slot; 4],
    next_epoch: u64,
    /// 当前布局。
    pub layout: Layout,
    /// 分隔线比例。
    pub ratios: Ratios,
    /// 全局叠加倍速。
    pub overlay: f64,
    /// 叠加步长。
    pub overlay_step: f64,
    /// 全局跳转档位（秒）。
    pub global_step: i64,
    /// 全局倍速下拉当前显示值。
    pub global_speed_label: String,
    /// 每路进度条值（0..=1）。
    pub sliders: [f64; 4],
    /// 每路进度条是否正被拖动。
    pub slider_dragging: [bool; 4],
    /// 正在拖动的分隔线。
    pub split_drag: Option<SplitDrag>,
    /// 渲染线程共享状态。
    shared: Arc<RenderState>,
    render_worker: Option<Vec<JoinHandle<()>>>,
    pacer: Option<JoinHandle<()>>,
    pacer_stop: Arc<AtomicBool>,
    waker: Option<Waker>,
    started: bool,
    last_tick: Instant,
    last_hist_save: Instant,
    keypoll: KeyPoll,
    hold: HoldState,
    /// 运行统计。
    pub stats: Stats,
    /// 通知里显示过的致命错误，写入统计报告。
    last_error: Option<String>,
    stats_written: bool,
}

impl AppState {
    /// 读取设置、历史与历史组合并创建全部状态；随后处理 `MVPLAYER_OPEN` / `MVPLAYER_PANEL`。
    pub fn new() -> Self {
        let dir = storage::app_data_dir();
        let settings_path = dir.join("settings.json");
        let history_path = dir.join("history.json");
        let combinations_path = dir.join("combinations.json");
        let settings = storage::load_settings(&settings_path);
        let history = storage::load_history(&history_path).unwrap_or_else(|_| HistoryStore::new());
        let combinations = storage::load_combinations(&combinations_path).unwrap_or_else(|_| CombinationStore::new());
        let (mpv_api, notice) = match MpvLibrary::load() {
            Ok(api) => (Some(api), None),
            Err(err) => {
                log::error!("libmpv 加载失败：{err}");
                (None, Some(Notice { title: "无法加载 libmpv".into(), message: err }))
            }
        };
        let mut state = Self {
            settings,
            settings_path,
            history,
            history_path,
            combinations,
            combinations_path,
            combo_missing_paths: BTreeSet::new(),
            combo_watch: CombinationWatch::new(),
            settings_history_draft: true,
            draft_rates: String::new(),
            draft_steps: String::new(),
            draft_wait: String::new(),
            panel: None,
            notice,
            history_tab: HistoryTab::Plays,
            files: FilesPanelState::new_home(),
            mpv_api,
            slots: std::array::from_fn(|i| Slot::new(i as u64)),
            next_epoch: 10,
            layout: Layout::One,
            ratios: Ratios::default(),
            overlay: 0.0,
            overlay_step: 0.25,
            global_step: 10,
            global_speed_label: "1.0×".to_string(),
            sliders: [0.0; 4],
            slider_dragging: [false; 4],
            split_drag: None,
            shared: Arc::new(RenderState::new()),
            render_worker: None,
            pacer: None,
            pacer_stop: Arc::new(AtomicBool::new(false)),
            waker: None,
            started: false,
            last_tick: Instant::now(),
            last_hist_save: Instant::now(),
            keypoll: KeyPoll::new(),
            hold: HoldState::default(),
            stats: Stats::from_env(),
            last_error: None,
            stats_written: false,
        };
        state.refresh_combination_missing_flags();
        if let Ok(raw) = std::env::var("MVPLAYER_OPEN") {
            for part in raw.split(';') {
                let part = part.trim();
                if !part.is_empty() {
                    state.add_file(Path::new(part));
                }
            }
        }
        if let Ok(raw) = std::env::var("MVPLAYER_PANEL") {
            match raw.trim() {
                "files" => state.open_panel(Panel::Files),
                "history" => state.open_panel(Panel::History),
                "settings" => state.open_panel(Panel::Settings),
                _ => {}
            }
        }
        state
    }

    /// 记录当前是实时显示的帧数。
    pub fn filled_count(&self) -> usize {
        self.slots.iter().filter(|s| s.loaded()).count()
    }

    /// 布局选择按钮的有效路数（至少 1，空舞台也可选一号布局）。
    pub fn layout_count(&self) -> usize {
        self.filled_count().max(1)
    }

    /// 已装载槽位的下标，按槽位顺序。
    pub fn visible_slots(&self) -> Vec<usize> {
        (0..4).filter(|&i| self.slots[i].loaded()).collect()
    }

    /// 是否至少有一路处于播放中（已装载、未暂停、未到结尾）。
    pub fn any_playing(&self) -> bool {
        self.slots.iter().any(|s| s.loaded() && !s.status.paused && !s.status.ended)
    }

    /// 选择布局；仅在路数匹配时生效。
    /// 再次选择当前布局时复位分隔线比例；切换到其他布局保留比例。
    pub fn set_layout(&mut self, layout: Layout) {
        if layout.valid_for(self.layout_count()) {
            if self.layout == layout {
                self.ratios = Ratios::default();
            }
            self.layout = layout;
        }
    }

    /// 装配数量变化后，当前布局失效则换成默认布局。
    fn ensure_layout_for_count(&mut self) {
        let n = self.filled_count();
        if n == 0 {
            self.layout = Layout::One;
        } else if !self.layout.valid_for(n) {
            self.layout = Layout::default_for(n);
        }
    }

    /// 把已装载槽位写入渲染线程任务表。
    fn publish_jobs(&mut self) {
        let jobs: Vec<RenderJob> = (0..4)
            .filter_map(|i| {
                let slot = &self.slots[i];
                match (&slot.player, &slot.path) {
                    (Some(player), Some(_)) => Some(RenderJob { slot: i, epoch: slot.epoch, player: player.clone() }),
                    _ => None,
                }
            })
            .collect();
        self.shared.replace_jobs(jobs);
    }

    /// 首次 update：保存 Waker、开始计时并启动渲染线程与 pacer。
    fn start(&mut self, app: &AppControl<'_>) {
        self.started = true;
        self.stats.ensure_started(Instant::now());
        let waker = app.waker();
        self.waker = Some(waker.clone());
        if self.render_worker.is_none() {
            match video::spawn_render_worker(Arc::clone(&self.shared)) {
                Ok(handles) => self.render_worker = Some(handles),
                Err(err) => log::error!("启动渲染线程失败：{err}"),
            }
        }
        if self.pacer.is_none() {
            let stop = Arc::clone(&self.pacer_stop);
            let pacer_waker = waker;
            match std::thread::Builder::new().name("mvplayer-pacer".into()).spawn(move || {
                let mut next = Instant::now() + PACER_PERIOD;
                while !stop.load(Ordering::Relaxed) {
                    let now = Instant::now();
                    if next > now {
                        std::thread::sleep(next - now);
                    }
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    pacer_waker.wake();
                    next += PACER_PERIOD;
                    let after = Instant::now();
                    if next < after {
                        next = after + PACER_PERIOD;
                    }
                }
            }) {
                Ok(handle) => self.pacer = Some(handle),
                Err(err) => log::error!("启动 pacer 线程失败：{err}"),
            }
        }
    }

    /// 停止 pacer 与渲染线程并等待它们退出。
    fn shutdown(&mut self) {
        self.pacer_stop.store(true, Ordering::Relaxed);
        self.shared.stop();
        let _ = self.waker.as_ref().map(|w| w.wake());
        if let Some(handle) = self.pacer.take() {
            let _ = handle.join();
        }
        if let Some(handles) = self.render_worker.take() {
            for handle in handles {
                let _ = handle.join();
            }
        }
    }

    /// 收尾：停止线程、持久化历史与组合并写统计报告；重复调用无副作用。
    fn finish(&mut self) {
        if self.stats_written {
            return;
        }
        self.stats_written = true;
        self.shutdown();
        self.persist_history_now();
        self.poll_combination_watch();
        self.refresh_combination_missing_flags();
        let panes: Vec<PaneReport> = (0..4)
            .filter_map(|i| {
                let slot = &self.slots[i];
                let path = slot.path.clone()?;
                let produced = self.shared.produced(i);
                let (render_ns_sum, render_ns_max) = self.shared.render_stats(i);
                Some(PaneReport {
                    slot: i,
                    path,
                    bitmap_px: slot.bitmap_px,
                    render_us_mean: if produced > 0 { (render_ns_sum as f64 / produced as f64) / 1000.0 } else { 0.0 },
                    render_us_max: render_ns_max as f64 / 1000.0,
                    produced,
                    consumed: slot.consumed,
                    dropped: self.shared.dropped(i),
                    error: None,
                })
            })
            .collect();
        stats::write_report(&self.stats, &panes, self.last_error.as_deref());
        let paint = stats::dist(&self.stats.paint_ms).map(|d| d.mean).unwrap_or(0.0);
        let mut fps_text = Vec::new();
        for i in 0..4 {
            let stat = &self.stats.panes[i];
            let span = match (stat.first_shown, stat.last_shown) {
                (Some(a), Some(b)) => b.duration_since(a).as_secs_f64(),
                _ => 0.0,
            };
            let fps = if stat.shown >= 2 && span > 0.0 { (stat.shown - 1) as f64 / span } else { 0.0 };
            fps_text.push(format!("{fps:.2}"));
        }
        eprintln!("mvplayer: ui_frames={} paint={:.2}ms fps=[{}]", self.stats.ui_frames(), paint, fps_text.join(", "));
    }

    /// 从信箱取走各路最新帧并新建 Bitmap；代号不匹配的旧帧直接丢弃。
    fn pump_frames(&mut self) {
        for i in 0..4 {
            let Some(latest) = self.shared.take_latest(i) else { continue; };
            let slot = &mut self.slots[i];
            if latest.epoch != slot.epoch || slot.player.is_none() || slot.path.is_none() {
                continue;
            }
            let started = Instant::now();
            let Some(bitmap) = Bitmap::from_rgba(latest.frame.width, latest.frame.height, latest.frame.data.clone()) else { continue; };
            let bitmap_ns = started.elapsed().as_nanos();
            slot.frame = Some(bitmap);
            slot.status = latest.status;
            slot.bitmap_px = (latest.frame.width, latest.frame.height);
            slot.frame_seq += 1;
            slot.consumed += 1;
            let now = Instant::now();
            self.stats.panes[i].note_bitmap(bitmap_ns);
            self.stats.panes[i].note_shown(now);
        }
    }

    /// 200 ms 节拍：执行续播跳转、同步进度条、定期落盘与组合观察。
    fn on_tick(&mut self) {
        for i in 0..4 {
            if let Some(player) = self.slots[i].player.clone() {
                let duration = self.slots[i].status.duration_ms;
                if let Some(pending) = self.slots[i].pending_seek {
                    if duration > 0 {
                        self.slots[i].pending_seek = None;
                        let _ = player.seek_to(pending);
                        self.slots[i].status.position_ms = pending;
                        self.slots[i].status.ended = false;
                    }
                }
                let status = self.slots[i].status;
                if !self.slider_dragging[i] && status.duration_ms > 0 {
                    let fraction = (status.position_ms as f64 / status.duration_ms as f64).clamp(0.0, 1.0);
                    if (self.sliders[i] - fraction).abs() > 0.0002 {
                        self.sliders[i] = fraction;
                    }
                }
            }
        }
        if self.last_hist_save.elapsed() >= HISTORY_SAVE_INTERVAL {
            self.last_hist_save = Instant::now();
            self.persist_history_now();
        }
        self.poll_combination_watch();
    }

    /// 用物理键状态推进按住状态机并执行跳转。
    fn poll_hold(&mut self, now: Instant) {
        let blocked = self.panel.is_some() || self.notice.is_some();
        let is_down = self.hold.dir.and_then(|dir| self.keypoll.is_down(dir));
        let step_ms = model::step_ms(self.global_step);
        match advance_hold(&mut self.hold, is_down, blocked, now, step_ms) {
            HoldAction::ShortPress(ms) | HoldAction::Step(ms) => self.seek_all(ms),
            HoldAction::None => {}
        }
    }

    /// 某一路的基线倍速与全局叠加合成后的有效倍速（已夹在 0.5..=8.0）。
    pub fn effective_of(&self, slot: usize) -> f64 {
        model::effective_rate(self.slots[slot].base_rate, self.overlay)
    }

    /// 设置全部已装载路的基线倍速并应用到播放器。
    pub fn set_all_rates(&mut self, rate: f64) {
        for i in 0..4 {
            if self.slots[i].loaded() {
                self.slots[i].base_rate = rate;
                if let Some(player) = &self.slots[i].player {
                    let _ = player.set_rate(self.effective_of(i));
                }
            }
        }
    }

    /// 设置某一路的基线倍速并应用到播放器。
    pub fn set_pane_rate(&mut self, slot: usize, rate: f64) {
        if slot >= 4 || !self.slots[slot].loaded() { return; }
        self.slots[slot].base_rate = rate;
        if let Some(player) = &self.slots[slot].player {
            let _ = player.set_rate(self.effective_of(slot));
        }
    }

    /// 设置全局叠加倍速并重新应用到全部已装载播放器。
    pub fn set_overlay(&mut self, value: f64) {
        self.overlay = model::clamp_overlay(value);
        for i in 0..4 {
            if let Some(player) = &self.slots[i].player {
                let _ = player.set_rate(self.effective_of(i));
            }
        }
    }

    /// 全局相对跳转：对每路按 `delta_ms` 平移并夹在 0..=时长。
    pub fn seek_all(&mut self, delta_ms: i64) {
        for i in 0..4 {
            self.seek_pane_by(i, delta_ms);
        }
    }

    /// 单路相对跳转：按 `delta_ms` 平移并乐观更新状态与进度条。
    fn seek_pane_by(&mut self, slot: usize, delta_ms: i64) {
        let Some(player) = self.slots[slot].player.clone() else { return; };
        let duration = self.slots[slot].status.duration_ms.max(0);
        if duration <= 0 { return; }
        let target = (self.slots[slot].status.position_ms + delta_ms).clamp(0, duration);
        let _ = player.seek_to(target);
        self.slots[slot].status.position_ms = target;
        self.slots[slot].status.ended = false;
        if !self.slider_dragging[slot] {
            self.sliders[slot] = (target as f64 / duration as f64).clamp(0.0, 1.0);
        }
    }

    /// 按比例跳转某一路（进度条拖动/点击）。
    pub fn seek_pane_fraction(&mut self, slot: usize, fraction: f64) {
        if slot >= 4 { return; }
        let Some(player) = self.slots[slot].player.clone() else { return; };
        let duration = self.slots[slot].status.duration_ms;
        if duration <= 0 { return; }
        let fraction = fraction.clamp(0.0, 1.0);
        let target = (duration as f64 * fraction) as i64;
        let _ = player.seek_to(target);
        self.slots[slot].status.position_ms = target;
        self.slots[slot].status.ended = false;
        self.sliders[slot] = fraction;
    }

    /// 按该路选中的档位跳转 `dir` 个档位。
    pub fn nudge_pane(&mut self, slot: usize, dir: i64) {
        if slot >= 4 { return; }
        let ms = model::step_ms(self.slots[slot].step_seconds) * dir;
        self.seek_pane_by(slot, ms);
    }

    /// 切换某一路播放/暂停；暂停时记录历史并落盘。
    pub fn toggle_pane(&mut self, slot: usize) {
        if slot >= 4 { return; }
        let Some(player) = self.slots[slot].player.clone() else { return; };
        if self.slots[slot].path.is_none() { return; }
        let status = self.slots[slot].status;
        if status.paused || status.ended {
            let _ = player.play();
            self.slots[slot].status.paused = false;
            self.slots[slot].status.ended = false;
        } else {
            let _ = player.pause();
            self.slots[slot].status.paused = true;
            self.record_pane(slot);
            self.save_history_now();
        }
    }

    /// 全局播放/暂停：有任一路在播则全部暂停，否则全部播放。
    pub fn toggle_all(&mut self) {
        if self.any_playing() {
            for i in 0..4 {
                if self.slots[i].loaded() {
                    if let Some(player) = self.slots[i].player.clone() {
                        let _ = player.pause();
                        self.slots[i].status.paused = true;
                        self.record_pane(i);
                    }
                }
            }
            self.save_history_now();
        } else {
            for i in 0..4 {
                if self.slots[i].loaded() {
                    if let Some(player) = self.slots[i].player.clone() {
                        let _ = player.play();
                        self.slots[i].status.paused = false;
                        self.slots[i].status.ended = false;
                    }
                }
            }
        }
    }

    /// 打开一个视频到第一个空槽；失败时设置通知，不改变槽位。
    pub fn add_file(&mut self, path: &Path) {
        let Some(index) = (0..4).find(|&i| self.slots[i].path.is_none()) else {
            self.notice = Some(Notice { title: "已是 4 路".into(), message: "请先移除一路再打开新文件。".into() });
            return;
        };
        let Some(api) = self.mpv_api.clone() else {
            self.notice = Some(Notice { title: "无法播放".into(), message: "libmpv 尚未加载，无法打开视频。".into() });
            return;
        };
        let player = match MpvPlayer::new(api) {
            Ok(player) => Arc::new(player),
            Err(err) => {
                self.notice = Some(Notice { title: "无法播放".into(), message: err });
                return;
            }
        };
        if let Err(err) = player.open(path) {
            let message = format!("{}\n{err}", path.display());
            self.last_error = Some(message.clone());
            self.notice = Some(Notice { title: "打不开视频".into(), message });
            return;
        }
        let epoch = self.now_epoch();
        let _ = player.set_rate(model::effective_rate(1.0, self.overlay));
        let _ = player.play();
        let path_str = path.to_string_lossy().into_owned();
        let mut pending = None;
        let mut fresh_entry = None;
        if self.settings.history {
            if let Some((size, mtime)) = storage::file_stat(path) {
                if let Some(existing) = self.history.get(&path_str, size, mtime) {
                    if existing.resumable() {
                        pending = Some(existing.position_ms);
                    }
                }
                if pending.is_none() {
                    fresh_entry = Some(HistoryEntry {
                        path: path_str.clone(),
                        size,
                        mtime,
                        position_ms: 0,
                        duration_ms: 0,
                        updated_at: storage::now_unix(),
                    });
                }
            }
        }
        if let Some(entry) = fresh_entry {
            self.history.put(entry);
        }
        let mut slot = Slot::new(epoch);
        slot.path = Some(path_str);
        slot.player = Some(player);
        slot.pending_seek = pending;
        self.slots[index] = slot;
        self.slider_dragging[index] = false;
        self.sliders[index] = 0.0;
        self.stats.panes[index] = PaneStat::default();
        self.ensure_layout_for_count();
        self.publish_jobs();
    }

    /// 生成下一个槽位代号。
    fn now_epoch(&mut self) -> u64 {
        let epoch = self.next_epoch;
        self.next_epoch = self.next_epoch.wrapping_add(1);
        epoch
    }

    /// 移除某一路：记录历史、清空槽位并更新布局与任务表。
    pub fn remove_pane(&mut self, index: usize) {
        if index >= 4 || self.slots[index].path.is_none() { return; }
        self.record_pane(index);
        self.save_history_now();
        let epoch = self.now_epoch();
        self.slots[index].clear(epoch);
        self.slider_dragging[index] = false;
        self.sliders[index] = 0.0;
        self.shared.clear_target(index);
        self.stats.panes[index] = PaneStat::default();
        self.ensure_layout_for_count();
        self.publish_jobs();
    }

    /// 把某一路当前进度写入内存中的播放历史（仅在开启历史且文件可读时）。
    fn record_pane(&mut self, index: usize) {
        if !self.settings.history { return; }
        let Some(path) = self.slots[index].path.clone() else { return; };
        if self.slots[index].player.is_none() { return; }
        let Some((size, mtime)) = storage::file_stat(Path::new(&path)) else { return; };
        let status = self.slots[index].status;
        self.history.put(HistoryEntry {
            path,
            size,
            mtime,
            position_ms: status.position_ms,
            duration_ms: status.duration_ms,
            updated_at: storage::now_unix(),
        });
    }

    /// 记录全部已装载路的进度到内存历史。
    fn record_history_now(&mut self) {
        for i in 0..4 {
            self.record_pane(i);
        }
    }

    /// 若开启历史则裁剪并落盘播放历史。
    fn save_history_now(&mut self) {
        if !self.settings.history { return; }
        self.history.prune(200);
        if let Err(err) = self.history.save(&self.history_path) {
            log::error!("保存播放历史失败：{err}");
        }
    }

    /// 记录全部进度并落盘。
    fn persist_history_now(&mut self) {
        self.record_history_now();
        self.save_history_now();
    }

    /// 清空播放历史并落盘（即使关闭了历史记录也清除磁盘上的旧记录）。
    pub fn clear_history(&mut self) {
        self.history.clear();
        if let Err(err) = self.history.save(&self.history_path) {
            log::error!("保存播放历史失败：{err}");
        }
    }

    /// 当前槽位与布局组成的组合签名；空舞台或布局与路数不匹配时为 None。
    fn combination_signature(&self) -> Option<CombinationSignature> {
        let files: Vec<String> = (0..4)
            .filter_map(|i| {
                let slot = &self.slots[i];
                if slot.loaded() { slot.path.clone() } else { None }
            })
            .collect();
        CombinationSignature::new(self.layout, files)
    }

    /// 观察当前组合；稳定达到等待时间时写入历史组合。
    fn poll_combination_watch(&mut self) {
        let wait = Duration::from_secs(u64::from(self.settings.combination_wait_secs));
        let signature = self.combination_signature();
        if let Some(signature) = self.combo_watch.observe(signature, Instant::now(), wait) {
            self.remember_combination(signature);
        }
    }

    /// 写入一条历史组合并保存。
    fn remember_combination(&mut self, signature: CombinationSignature) {
        self.combinations.put(CombinationEntry {
            layout: signature.layout,
            files: signature.files,
            remembered_at: storage::now_unix(),
        });
        self.save_combinations_now();
    }

    /// 裁剪、保存历史组合并刷新缺失标记。
    fn save_combinations_now(&mut self) {
        self.combinations.prune(storage::MAX_COMBINATIONS);
        if let Err(err) = self.combinations.save(&self.combinations_path) {
            log::error!("保存历史组合失败：{err}");
        }
        self.refresh_combination_missing_flags();
    }

    /// 重新计算历史组合中已不存在于磁盘的文件。
    pub fn refresh_combination_missing_flags(&mut self) {
        self.combo_missing_paths.clear();
        for entry in self.combinations.entries() {
            for file in &entry.files {
                if !Path::new(file).is_file() {
                    self.combo_missing_paths.insert(file.clone());
                }
            }
        }
    }

    /// 清空历史组合并落盘。
    pub fn clear_combinations(&mut self) {
        self.combinations.clear();
        if let Err(err) = self.combinations.save(&self.combinations_path) {
            log::error!("保存历史组合失败：{err}");
        }
        self.refresh_combination_missing_flags();
    }

    /// 切换历史面板标签页；切到组合页时刷新缺失标记。
    pub fn set_history_tab(&mut self, tab: HistoryTab) {
        self.history_tab = tab;
        if tab == HistoryTab::Combinations {
            self.refresh_combination_missing_flags();
        }
    }

    /// 恢复一个历史组合：校验布局与文件，清空已装载槽位后逐个打开并恢复布局。
    pub fn restore_combination(&mut self, signature: &CombinationSignature) {
        if signature.files.is_empty() || !signature.layout.valid_for(signature.files.len()) {
            self.notice = Some(Notice { title: "无法恢复组合".into(), message: "历史组合的布局与文件数不匹配。".into() });
            return;
        }
        let missing: Vec<String> = signature.files.iter().filter(|f| !Path::new(f).is_file()).cloned().collect();
        if !missing.is_empty() {
            self.notice = Some(Notice { title: "无法恢复组合".into(), message: format!("以下文件不存在：\n{}", missing.join("\n")) });
            return;
        }
        self.poll_combination_watch();
        self.panel = None;
        let loaded: Vec<usize> = (0..4).filter(|&i| self.slots[i].path.is_some()).collect();
        for index in loaded {
            self.remove_pane(index);
        }
        for file in &signature.files {
            self.add_file(Path::new(file));
        }
        if self.filled_count() == signature.files.len() && signature.layout.valid_for(signature.files.len()) {
            self.layout = signature.layout;
        }
        self.publish_jobs();
        self.refresh_combination_missing_flags();
    }

    /// 打开面板并刷新其草稿/标记；同时清除通知。
    pub fn open_panel(&mut self, panel: Panel) {
        self.cancel_hold();
        match panel {
            Panel::Files => { self.files = FilesPanelState::new_home(); }
            Panel::History => { self.refresh_combination_missing_flags(); }
            Panel::Settings => {
                self.settings_history_draft = self.settings.history;
                self.draft_rates = self.settings.rates.join(", ");
                self.draft_steps = self.settings.steps.join(", ");
                self.draft_wait = self.settings.combination_wait_secs.to_string();
            }
        }
        self.panel = Some(panel);
        self.notice = None;
    }

    /// 关闭当前面板。
    pub fn close_panel(&mut self) {
        self.panel = None;
    }

    /// 在文件面板中进入目录；读取成功返回 true。
    pub fn files_navigate(&mut self, dir: &Path) -> bool {
        self.files.navigate(dir)
    }

    /// 在文件面板中返回上一级；成功返回 true。
    pub fn files_up(&mut self) -> bool {
        self.files.up()
    }

    /// 切换文件面板中某个路径的勾选状态。
    pub fn files_toggle(&mut self, path: &Path) {
        self.files.toggle(path);
    }

    /// 关闭文件面板并逐个打开已勾选的文件。
    pub fn files_open_selected(&mut self) {
        let chosen = self.files.chosen();
        if chosen.is_empty() { return; }
        self.panel = None;
        for path in chosen {
            self.add_file(&path);
        }
    }

    /// 设置面板恢复默认草稿。
    pub fn settings_reset(&mut self) {
        self.draft_rates = storage::default_rates().join(", ");
        self.draft_steps = storage::default_steps().join(", ");
        self.draft_wait = storage::default_combination_wait_secs().to_string();
        self.settings_history_draft = true;
    }

    /// 校验并保存设置；等待时间非法时显示通知且保持面板打开。
    pub fn settings_save(&mut self) {
        let wait_secs = match self.draft_wait.trim().parse::<u32>() {
            Ok(value) if value <= storage::MAX_COMBINATION_WAIT_SECS => value,
            _ => {
                self.notice = Some(Notice { title: "等待时间无效".into(), message: "历史组合等待需为 0–600 的整数秒。".into() });
                return;
            }
        };
        let rates = model::split_list(&self.draft_rates);
        let steps = model::split_list(&self.draft_steps);
        let next = Settings { rates, steps, history: self.settings_history_draft, combination_wait_secs: wait_secs }.normalized();
        if let Err(err) = next.save(&self.settings_path) {
            log::error!("保存设置失败：{err}");
        }
        self.settings = next;
        self.panel = None;
    }

    /// 从历史面板继续一个文件：关闭面板并打开。
    pub fn history_open_path(&mut self, path: String) {
        self.panel = None;
        self.add_file(Path::new(&path));
    }

    /// 关闭通知对话框。
    pub fn dismiss_notice(&mut self) {
        self.notice = None;
    }

    /// 开始按住 ←/→。
    pub fn begin_hold(&mut self, dir: i64) {
        self.hold.start(dir, Instant::now());
    }

    /// 取消按住状态。
    pub fn cancel_hold(&mut self) {
        self.hold.cancel();
    }

    /// 按住状态是否生效中。
    pub fn hold_active(&self) -> bool {
        self.hold.active()
    }

    /// 当前平台能否查询物理按键状态（device_query 可用时返回 true）。
    pub fn keypoll_available(&self) -> bool {
        self.keypoll.is_down(0).is_some()
    }

    /// 按舞台逻辑尺寸与缩放因子为每个已装载窗格设置渲染目标（物理像素，取偶数，夹在 2..=3840/2160）。
    pub fn sync_frame_targets(&mut self, stage_w: f32, stage_h: f32, scale: f32) {
        if !scale.is_finite() || scale <= 0.0 || stage_w <= 0.0 || stage_h <= 0.0 {
            return;
        }
        let visible = self.visible_slots();
        let rects = layout::compute(self.layout, stage_w, stage_h, self.ratios, layout::GAP);
        let mut used = [false; 4];
        for (slot, rect) in visible.iter().copied().zip(rects.iter()) {
            let pw = ((rect.w * scale).round() as i64).clamp(2, i64::from(video::MAX_WIDTH)) as u32;
            let ph = ((rect.h * scale).round() as i64).clamp(2, i64::from(video::MAX_HEIGHT)) as u32;
            let pw = (pw & !1).max(2).min(video::MAX_WIDTH);
            let ph = (ph & !1).max(2).min(video::MAX_HEIGHT);
            self.shared.set_target(slot, pw, ph);
            used[slot] = true;
        }
        for (slot, is_used) in used.iter().enumerate() {
            if !is_used {
                self.shared.clear_target(slot);
            }
        }
    }
}

impl App for AppState {
    /// 每帧界面绘制：由 `app_ui` 实现。
    fn ui(&mut self, ui: &mut Ui<'_>) {
        crate::app_ui::ui_frame(self, ui);
    }

    /// CPUI 的节拍回调：取帧、200 ms 状态刷新、按住轮询与自动退出。
    fn update(&mut self, app: &mut AppControl<'_>) {
        if app.windows().is_empty() {
            self.finish();
            app.quit();
            return;
        }
        if !self.started {
            self.start(app);
        }
        let now = Instant::now();
        if let Some(deadline) = self.stats.deadline() {
            if now >= deadline {
                self.finish();
                app.quit();
                return;
            }
        }
        self.pump_frames();
        if now.duration_since(self.last_tick) >= TICK_INTERVAL {
            self.last_tick = now;
            self.on_tick();
        }
        self.poll_hold(now);
    }
}

impl Drop for AppState {
    fn drop(&mut self) {
        self.finish();
    }
}

/// 解析 `MVPLAYER_WINDOW`（逻辑像素，形如 `1280x720`）；非法或缺省时返回 None。
fn window_override() -> Option<(f32, f32)> {
    let raw = std::env::var("MVPLAYER_WINDOW").ok()?;
    let raw = raw.trim().to_ascii_lowercase();
    let mut parts = raw.split('x');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(w), Some(h), None) => match (w.parse::<f32>(), h.parse::<f32>()) {
            (Ok(w), Ok(h)) if w.is_finite() && h.is_finite() && w >= 320.0 && h >= 240.0 => Some((w, h)),
            _ => None,
        },
        _ => None,
    }
}

/// 初始窗口逻辑尺寸；未设置合法的 `MVPLAYER_WINDOW` 时为 1280×800。
fn initial_window_logical() -> (f32, f32) {
    window_override().unwrap_or((1280.0, 800.0))
}

/// 启动 CPUI 事件循环运行 mvPlayer。
///
/// `MVPLAYER_WINDOW` 显式指定尺寸时把下限放宽到 320×240，供窗口尺寸受控的测试使用；默认下限 720×480。
pub fn run() {
    let (width, height) = initial_window_logical();
    let min = if window_override().is_some() { (320.0, 240.0) } else { (720.0, 480.0) };
    let options = Options::new("mvPlayer")
        .size(width, height)
        .min_size(min.0, min.1)
        .centered()
        .app_id("io.github.mvplayer")
        .appearance(Appearance::Dark)
        .theme(theme::app_theme());
    if let Err(err) = cpui::run(options, AppState::new()) {
        log::error!("mvplayer 运行失败：{err}");
        eprintln!("mvplayer: {err}");
    }
}
