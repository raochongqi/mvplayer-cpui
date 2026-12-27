//! 帧邮箱、渲染线程与渲染线程统计。
//!
//! mpv 的软件帧由专用线程按固定节拍取出，转换为 RGBA 交给 UI 线程；该线程只保留每路最新一帧，
//! UI 来不及消费时旧帧被覆盖并计为丢帧。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::player::{MpvPlayer, PlaybackStatus};

/// 渲染线程两次取帧之间的目标间隔。
pub const FRAME_PERIOD: Duration = Duration::from_millis(16);
/// 单个窗格位图允许的最大宽度（物理像素）。
pub const MAX_WIDTH: u32 = 3840;
/// 单个窗格位图允许的最大高度（物理像素）。
pub const MAX_HEIGHT: u32 = 2160;

/// 一路视频的渲染任务：槽位、该槽位当前的代号与播放器。
#[derive(Clone)]
pub struct RenderJob {
    pub slot: usize,
    pub epoch: u64,
    pub player: Arc<MpvPlayer>,
}

/// 一帧 RGBA 位图：非预乘、行优先、左上角原点，长度为 `width * height * 4`。
#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub data: Arc<[u8]>,
}

/// 渲染线程写给 UI 线程的最新一帧，连同该帧对应的槽位代号与播放状态快照。
#[derive(Clone)]
pub struct LatestFrame {
    pub epoch: u64,
    pub frame: Frame,
    pub status: PlaybackStatus,
}

/// 渲染线程与 UI 线程共享的状态：任务表、每路渲染目标尺寸、最新帧与统计。
pub struct RenderState {
    jobs: Mutex<Vec<RenderJob>>,
    widths: [AtomicU64; 4],
    heights: [AtomicU64; 4],
    stop: AtomicBool,
    wake: Condvar,
    latest: [Mutex<Option<LatestFrame>>; 4],
    produced: [AtomicU64; 4],
    dropped: [AtomicU64; 4],
    render_ns_sum: [AtomicU64; 4],
    render_ns_max: [AtomicU64; 4],
}

impl RenderState {
    /// 创建空状态：没有任务，每路目标尺寸为 0，统计为 0。
    pub fn new() -> Self {
        Self {
            jobs: Mutex::new(Vec::new()),
            widths: std::array::from_fn(|_| AtomicU64::new(0)),
            heights: std::array::from_fn(|_| AtomicU64::new(0)),
            stop: AtomicBool::new(false),
            wake: Condvar::new(),
            latest: std::array::from_fn(|_| Mutex::new(None)),
            produced: std::array::from_fn(|_| AtomicU64::new(0)),
            dropped: std::array::from_fn(|_| AtomicU64::new(0)),
            render_ns_sum: std::array::from_fn(|_| AtomicU64::new(0)),
            render_ns_max: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }

    /// 替换渲染任务表并唤醒渲染线程。
    pub fn replace_jobs(&self, jobs: Vec<RenderJob>) {
        *self.jobs.lock().unwrap() = jobs;
        self.wake.notify_all();
    }

    /// 设置某一路的渲染目标尺寸（物理像素）；长度会被截断到 u32 并夹在 1..=上限。
    pub fn set_target(&self, slot: usize, width: u32, height: u32) {
        if slot >= 4 { return; }
        let w = width.clamp(1, MAX_WIDTH);
        let h = height.clamp(1, MAX_HEIGHT);
        self.widths[slot].store(u64::from(w), Ordering::Relaxed);
        self.heights[slot].store(u64::from(h), Ordering::Relaxed);
    }

    /// 设置特殊值 0 表示该路不使用（同步窗格目标时用于空槽），并丢弃信箱中的待消费帧。
    pub fn clear_target(&self, slot: usize) {
        if slot >= 4 { return; }
        self.widths[slot].store(0, Ordering::Relaxed);
        self.heights[slot].store(0, Ordering::Relaxed);
        *self.latest[slot].lock().unwrap() = None;
    }

    /// 读取某一路当前的渲染目标尺寸；未设置时为 (0, 0)。
    fn target(&self, slot: usize) -> (u32, u32) {
        (self.widths[slot].load(Ordering::Relaxed) as u32, self.heights[slot].load(Ordering::Relaxed) as u32)
    }

    /// 发布某一路的新帧：覆盖信箱中未消费的旧帧（计 1 次丢帧）并累计产出数。
    pub fn publish_latest(&self, slot: usize, latest: LatestFrame) {
        if slot >= 4 { return; }
        let mut guard = self.latest[slot].lock().unwrap();
        if guard.is_some() {
            self.dropped[slot].fetch_add(1, Ordering::Relaxed);
        }
        *guard = Some(latest);
        drop(guard);
        self.produced[slot].fetch_add(1, Ordering::Relaxed);
    }

    /// 取走并清空某一路信箱中的最新帧。
    pub fn take_latest(&self, slot: usize) -> Option<LatestFrame> {
        if slot >= 4 { return None; }
        self.latest[slot].lock().unwrap().take()
    }

    /// 该路信箱里是否还有上一帧未被 UI 取走。
    pub fn has_unconsumed(&self, slot: usize) -> bool {
        if slot >= 4 { return false; }
        self.latest[slot].lock().unwrap().is_some()
    }

    /// 该路累计产出的帧数。
    pub fn produced(&self, slot: usize) -> u64 {
        if slot >= 4 { return 0; }
        self.produced[slot].load(Ordering::Relaxed)
    }

    /// 该路因信箱未及时消费而被覆盖的帧数。
    pub fn dropped(&self, slot: usize) -> u64 {
        if slot >= 4 { return 0; }
        self.dropped[slot].load(Ordering::Relaxed)
    }

    /// 记录一次 `render_rgba` 的耗时（纳秒）。
    pub fn record_render(&self, slot: usize, elapsed: Duration) {
        if slot >= 4 { return; }
        let ns = elapsed.as_nanos().min(u64::MAX as u128) as u64;
        self.render_ns_sum[slot].fetch_add(ns, Ordering::Relaxed);
        self.render_ns_max[slot].fetch_max(ns, Ordering::Relaxed);
    }

    /// 该路渲染耗时统计：`(累计纳秒, 最大纳秒)`，累计除以产出的帧数即均值。
    pub fn render_stats(&self, slot: usize) -> (u64, u64) {
        if slot >= 4 { return (0, 0); }
        (self.render_ns_sum[slot].load(Ordering::Relaxed), self.render_ns_max[slot].load(Ordering::Relaxed))
    }

    /// 请求渲染线程退出并唤醒它。
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.wake.notify_all();
    }

    /// 渲染线程是否已被请求退出。
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

impl Default for RenderState {
    fn default() -> Self { Self::new() }
}

/// 把 mpv 交出的 RGBA 像素封装成帧；像素数与尺寸不匹配或尺寸为 0 时返回 None。
pub fn make_frame(width: u32, height: u32, pixels: Vec<u8>) -> Option<Frame> {
    if width == 0 || height == 0 { return None; }
    let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    if pixels.len() != expected { return None; }
    Some(Frame { width, height, data: Arc::from(pixels) })
}

/// 已经渲染过一帧且目标尺寸变化时，需要让 libmpv 重绘缓存的当前帧。
fn needs_redraw(rendered: Option<(u32, u32)>, target: (u32, u32)) -> bool {
    rendered.is_some_and(|size| size != target)
}

/// 启动渲染线程：每个槽位一条线程，各自每 `FRAME_PERIOD` 把本路最新的 RGBA 帧放入信箱。
pub fn spawn_render_worker(shared: Arc<RenderState>) -> std::io::Result<Vec<JoinHandle<()>>> {
    let mut handles = Vec::with_capacity(4);
    for slot in 0..4 {
        let shared = Arc::clone(&shared);
        let handle = std::thread::Builder::new().name(format!("mvplayer-render-{slot}")).spawn(move || {
            let mut active: Option<ActiveRender> = None;
            let mut rendered: Option<(u32, u32)> = None;
            while !shared.stopped() {
                let tick_start = Instant::now();
                let job = shared.jobs.lock().unwrap().iter().find(|j| j.slot == slot).cloned();
                let Some(job) = job else {
                    bind_active(&mut active, &mut rendered, None);
                    let guard = shared.jobs.lock().unwrap();
                    if !shared.stopped() {
                        let _ = shared.wake.wait_timeout(guard, FRAME_PERIOD);
                    }
                    continue;
                };
                let key = Arc::as_ptr(&job.player) as usize;
                bind_active(&mut active, &mut rendered, Some((key, &job.player)));
                let (w, h) = shared.target(slot);
                if w > 0 && h > 0 && !shared.has_unconsumed(slot) {
                    let force = needs_redraw(rendered, (w, h));
                    let started = Instant::now();
                    if let Some((pixels, status)) = job.player.render_rgba(w, h, force) {
                        if let Some(frame) = make_frame(w, h, pixels) {
                            shared.record_render(slot, started.elapsed());
                            shared.publish_latest(slot, LatestFrame { epoch: job.epoch, frame, status });
                            rendered = Some((w, h));
                        }
                    }
                }
                let elapsed = tick_start.elapsed();
                if let Some(rest) = FRAME_PERIOD.checked_sub(elapsed) {
                    let guard = shared.jobs.lock().unwrap();
                    if !shared.stopped() {
                        let _ = shared.wake.wait_timeout(guard, rest);
                    }
                }
            }
        })?;
        handles.push(handle);
    }
    Ok(handles)
}

/// 渲染线程释放播放器绑定前需要做的线程级清理。
trait RenderBinding {
    fn release_thread(&self);
}

impl RenderBinding for MpvPlayer {
    fn release_thread(&self) {
        self.release_render_gl();
    }
}

/// 渲染线程当前对应的播放器；线程切换播放器、失去任务或退出时先释放本线程绑定的 OpenGL 上下文。
struct ActiveRender<T: RenderBinding = MpvPlayer> {
    key: usize,
    player: Arc<T>,
}

impl<T: RenderBinding> Drop for ActiveRender<T> {
    fn drop(&mut self) {
        self.player.release_thread();
    }
}

/// 按当前任务更新槽位绑定的播放器；没有任务时释放绑定，并清除已渲染尺寸标记。
/// 返回 `false` 表示当前没有可渲染任务。
fn bind_active<T: RenderBinding>(
    active: &mut Option<ActiveRender<T>>,
    rendered: &mut Option<(u32, u32)>,
    job: Option<(usize, &Arc<T>)>,
) -> bool {
    let Some((key, player)) = job else {
        *active = None;
        *rendered = None;
        return false;
    };
    if active.as_ref().is_none_or(|current| current.key != key) {
        *active = Some(ActiveRender { key, player: Arc::clone(player) });
        *rendered = None;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::PlaybackStatus;

    fn frame(w: u32, h: u32, fill: u8) -> Frame {
        Frame { width: w, height: h, data: vec![fill; (w * h * 4) as usize].into() }
    }

    #[test]
    fn 信箱覆盖旧帧计为丢帧() {
        let state = RenderState::new();
        let status = PlaybackStatus::default();
        let a = LatestFrame { epoch: 1, frame: frame(2, 2, 1), status: status.clone() };
        let b = LatestFrame { epoch: 1, frame: frame(2, 2, 2), status: status.clone() };
        state.publish_latest(0, a.clone());
        assert_eq!(state.dropped(0), 0);
        state.publish_latest(0, b.clone());
        assert_eq!(state.dropped(0), 1);
        assert_eq!(state.produced(0), 2);
        let taken = state.take_latest(0).unwrap();
        assert_eq!(taken.frame.data[0], 2);
        assert!(state.take_latest(0).is_none());
        state.publish_latest(0, b);
        assert_eq!(state.dropped(0), 1);
    }

    #[test]
    fn 目标尺寸被夹在有效范围() {
        let state = RenderState::new();
        state.set_target(1, 0, 99999);
        assert_eq!(state.target(0), (0, 0));
        assert_eq!(state.target(1), (1, MAX_HEIGHT));
        state.set_target(2, MAX_WIDTH + 100, 540);
        assert_eq!(state.target(2), (MAX_WIDTH, 540));
        state.clear_target(2);
        assert_eq!(state.target(2), (0, 0));
    }

    #[test]
    fn 清空目标时丢弃信箱中的待消费帧() {
        let state = RenderState::new();
        state.publish_latest(0, LatestFrame { epoch: 1, frame: frame(2, 2, 1), status: PlaybackStatus::default() });
        state.clear_target(0);
        assert!(state.take_latest(0).is_none());
        assert!(!state.has_unconsumed(0));
    }

    #[test]
    fn 失去任务后释放播放器引用并重置重绘尺寸() {
        struct Probe {
            releases: Arc<AtomicU64>,
        }
        impl RenderBinding for Probe {
            fn release_thread(&self) {
                self.releases.fetch_add(1, Ordering::Relaxed);
            }
        }

        let releases = Arc::new(AtomicU64::new(0));
        let player = Arc::new(Probe { releases: Arc::clone(&releases) });
        let mut active: Option<ActiveRender<Probe>> = None;
        let mut rendered = Some((640, 360));
        let key = Arc::as_ptr(&player) as usize;
        assert!(bind_active(&mut active, &mut rendered, Some((key, &player))));
        assert_eq!(Arc::strong_count(&player), 2);
        assert_eq!(releases.load(Ordering::Relaxed), 0);

        assert!(!bind_active(&mut active, &mut rendered, None));
        assert_eq!(Arc::strong_count(&player), 1);
        assert_eq!(releases.load(Ordering::Relaxed), 1);
        assert!(rendered.is_none());
    }

    #[test]
    fn 帧长度必须与尺寸匹配() {
        assert!(make_frame(0, 2, Vec::new()).is_none());
        assert!(make_frame(2, 2, vec![0; 15]).is_none());
        assert!(make_frame(2, 2, vec![0; 16]).is_some());
        let f = make_frame(3, 1, vec![7; 12]).unwrap();
        assert_eq!((f.width, f.height), (3, 1));
        assert_eq!(f.data.len(), 12);
    }

    #[test]
    fn 首次和同尺寸不强制重绘而变化尺寸后重绘() {
        assert!(!needs_redraw(None, (640, 360)));
        assert!(!needs_redraw(Some((640, 360)), (640, 360)));
        assert!(needs_redraw(Some((640, 360)), (320, 360)));
    }
}
