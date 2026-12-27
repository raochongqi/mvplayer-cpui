//! CPUI 原生控件界面：工具栏、舞台窗格、底栏、文件/历史/设置面板与通知。
//! 视频位图与布局分隔带之外的所有控件均使用 CPUI 原生控件。

use std::path::Path;

use cpui::{Bitmap, CursorIcon, IconName, Key, Place, Response, Shortcut, Ui};

use crate::app::{AppState, HistoryTab, Panel, SplitDrag, FOOTER_HEIGHT, TOOLBAR_HEIGHT};
use crate::combination::CombinationSignature;
use crate::files;
use crate::layout::{self, Layout, Splitter};
use crate::model;
use crate::theme;

/// 布局按钮的显示名。
fn layout_name(layout: Layout) -> &'static str {
    match layout {
        Layout::One => "独占",
        Layout::TwoV => "左右双列",
        Layout::TwoH => "上下双列",
        Layout::ThreeL => "左一右二",
        Layout::ThreeR => "左二右一",
        Layout::ThreeQ => "左上三格",
        Layout::Four => "四宫格",
    }
}

/// 布局按钮的图标（尽量贴近旧版的形状语义）。
fn layout_icon(layout: Layout) -> IconName {
    match layout {
        Layout::One => IconName::WindowMaximize,
        Layout::TwoV => IconName::Compare,
        Layout::TwoH => IconName::SingleColumn,
        Layout::ThreeL => IconName::PanelRight,
        Layout::ThreeR => IconName::Sidebar,
        Layout::ThreeQ => IconName::SplitView,
        Layout::Four => IconName::Modules,
    }
}

/// 面板/通知对话框的公共键。
const PANEL_DIALOG: &str = "panel";
/// 通知对话框的键。
const NOTICE_DIALOG: &str = "notice";
/// 交叉点命中后判定拖动方向的位移阈值（逻辑像素）。
const DRAG_LOCK_DISTANCE: f32 = 3.0;

/// 延迟到根容器末尾统一声明的 tooltip：目标控件响应与提示文本。
type Tooltips = Vec<(Response, String)>;

/// 每帧界面入口：读取窗口几何、同步渲染目标、绘制工具栏/舞台/底栏与对话框，再处理全局按键与拖放。
pub fn ui_frame(state: &mut AppState, ui: &mut Ui<'_>) {
    ui.profile_frames(true);
    let (ww, wh) = ui.window_size();
    let scale = ui.scale_factor();
    let safe_scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let stage_w = ww.max(0.0);
    let stage_h = (wh - TOOLBAR_HEIGHT - FOOTER_HEIGHT).max(0.0);
    state.stats.window_logical = (ww, wh);
    state.stats.scale = safe_scale;
    state.stats.window_px = (
        (ww * safe_scale).round().max(0.0) as u32,
        (wh * safe_scale).round().max(0.0) as u32,
    );
    handle_split_drag(state, ui, stage_w, stage_h);
    state.sync_frame_targets(stage_w, stage_h, safe_scale);

    let mut tooltips: Tooltips = Vec::new();
    ui.column().w_fill().h_fill().bg(theme::BG).children(|ui| {
        // 舞台先声明、工具栏与底栏后声明，下拉浮层才能盖住窗格；
        // tooltip 统一留到全部内容之后声明，避免被任何窗格、工具栏或底栏遮挡。
        draw_stage(state, ui, stage_w, stage_h, safe_scale, &mut tooltips);
        draw_toolbar(state, ui, &mut tooltips);
        ui.column().w_fill().h(stage_h).children(|_ui| {});
        draw_footer(state, ui);
        for (response, text) in &tooltips {
            ui.tooltip(response, text);
        }
    });


    draw_dialogs(state, ui);
    handle_keys(state, ui);
    handle_dropped(state, ui);
    state.stats.ingest(ui.frame_times());
}

/// 顶栏：左侧打开/历史/布局，中间全局跳转与全部暂停，右侧全局倍速/叠加/设置。
fn draw_toolbar(state: &mut AppState, ui: &mut Ui<'_>, tooltips: &mut Tooltips) {
    ui.row()
        .w_fill()
        .h(TOOLBAR_HEIGHT)
        .bg(theme::CHROME)
        .items_center()
        .justify_between()
        .px(10.0)
        .gap(10.0)
        .children(|ui| {
            toolbar_left(state, ui, tooltips);
            toolbar_center(state, ui, tooltips);
            toolbar_right(state, ui, tooltips);
        });
}

/// 顶栏左组：打开视频、历史入口、竖分隔与七个布局按钮。
fn toolbar_left(state: &mut AppState, ui: &mut Ui<'_>, tooltips: &mut Tooltips) {
    ui.row().items_center().gap(6.0).children(|ui| {
        if ui.button("打开视频").primary().small().icon(IconName::Plus).clicked() {
            state.open_panel(Panel::Files);
        }
        let history_count = state.history.len();
        let history_label = if history_count > 0 {
            format!("历史 {history_count}")
        } else {
            "历史".to_string()
        };
        if ui.button(history_label).ghost().small().icon(IconName::List).clicked() {
            state.open_panel(Panel::History);
        }
        ui.vertical_separator();
        let count = state.layout_count();
        let active = state.layout;
        for (index, layout) in Layout::ALL.iter().enumerate() {
            let valid = layout.valid_for(count);
            let name = layout_name(*layout);
            let tip = if valid {
                format!("{}（{}）", name, index + 1)
            } else {
                format!("{}：需要 {} 路视频", name, layout.pane_count())
            };
            let response = if active == *layout {
                ui.button("")
                    .small()
                    .icon(layout_icon(*layout))
                    .icon_only()
                    .primary()
                    .disabled(!valid)
                    .response()
            } else {
                ui.button("")
                    .small()
                    .icon(layout_icon(*layout))
                    .icon_only()
                    .ghost()
                    .disabled(!valid)
                    .response()
            };
            tooltips.push((response, tip));
            if response.clicked() && valid {
                state.set_layout(*layout);
            }
        }
    });
}

/// 顶栏中组：全局档位「« 档位 »」与全部暂停/播放。
fn toolbar_center(state: &mut AppState, ui: &mut Ui<'_>, tooltips: &mut Tooltips) {
    ui.row().items_center().gap(6.0).children(|ui| {
        ui.text("全局").text_size(11.0).text_color(theme::MUTED);
        let back = ui.button("«").ghost().small().response();
        tooltips.push((back, "全局后退一个档位".to_string()));
        if back.clicked() {
            let delta = model::step_ms(state.global_step);
            state.seek_all(-delta);
        }
        let options = step_options(&state.settings.steps, state.global_step);
        let mut current = state.global_step;
        if ui.select(&mut current, &options).small().changed() {
            state.global_step = current;
        }
        let forward = ui.button("»").ghost().small().response();
        tooltips.push((forward, "全局前进一个档位".to_string()));
        if forward.clicked() {
            let delta = model::step_ms(state.global_step);
            state.seek_all(delta);
        }
        let label = if state.any_playing() || state.filled_count() == 0 {
            "Ⅱ 全部暂停"
        } else {
            "▶ 全部播放"
        };
        if ui.button(label).ghost().small().clicked() {
            state.toggle_all();
        }
    });
}

/// 把设置里的跳转档位转成下拉选项；当前值不在设置列表时补一项，保证现有档位仍能显示。
///
/// # 参数
/// - `steps`：设置中的档位文本，例如 `10s`；
/// - `current`：当前使用的档位秒数。
///
/// # 返回值
/// 按设置顺序排列的（秒数，显示文本）列表，必要时末尾追加当前值。
fn step_options(steps: &[String], current: i64) -> Vec<(i64, String)> {
    let mut options: Vec<(i64, String)> = steps
        .iter()
        .filter_map(|label| model::parse_step(label).map(|v| (v, label.clone())))
        .collect();
    if !options.iter().any(|(v, _)| *v == current) {
        options.push((current, format!("{current}s")));
    }
    options
}

/// 计算位图在窗格内的等比显示比例，正常尺寸保持 1:1，仅超出时缩小。
///
/// # 参数
/// - `pane_w`/`pane_h`：窗格逻辑宽高；
/// - `content_w`/`content_h`：位图换算后的逻辑宽高。
///
/// # 返回值
/// 0..=1 的比例；内容尺寸非正数时返回 1。
fn fit_scale(pane_w: f32, pane_h: f32, content_w: f32, content_h: f32) -> f32 {
    if content_w > 0.0 && content_h > 0.0 {
        (pane_w / content_w).min(pane_h / content_h).min(1.0).max(0.0)
    } else {
        1.0
    }
}

/// 顶栏右组：全局倍速、叠加倍速步进与设置入口。
fn toolbar_right(state: &mut AppState, ui: &mut Ui<'_>, tooltips: &mut Tooltips) {
    ui.row().items_center().gap(6.0).children(|ui| {
        ui.text("全局倍速").text_size(11.0).text_color(theme::MUTED);
        let rate_options: Vec<(String, String)> = model::preset_rates()
            .into_iter()
            .map(|label| (label.clone(), label))
            .collect();
        let rate_changed = ui
            .select(&mut state.global_speed_label, &rate_options)
            .small()
            .changed();
        if rate_changed {
            let label = state.global_speed_label.clone();
            if let Some(rate) = model::parse_rate(&label) {
                state.set_all_rates(rate);
            }
        }
        ui.text("叠加").text_size(11.0).text_color(theme::MUTED);
        let less = ui.button("−").ghost().small().response();
        tooltips.push((less, "叠加倍速减一步长".to_string()));
        if less.clicked() {
            let next = state.overlay - state.overlay_step;
            state.set_overlay(next);
        }
        let mut step_options: Vec<(f64, String)> = model::overlay_steps()
            .into_iter()
            .filter_map(|label| label.parse::<f64>().ok().map(|v| (v, label)))
            .collect();
        if !step_options.iter().any(|(v, _)| (*v - state.overlay_step).abs() < 1e-9) {
            step_options.push((state.overlay_step, format!("{}", state.overlay_step)));
        }
        let mut step = state.overlay_step;
        if ui.select(&mut step, &step_options).small().changed() {
            state.overlay_step = step;
        }
        let more = ui.button("＋").ghost().small().response();
        tooltips.push((more, "叠加倍速加一步长".to_string()));
        if more.clicked() {
            let next = state.overlay + state.overlay_step;
            state.set_overlay(next);
        }
        ui.badge(model::overlay_label(state.overlay));
        let settings = ui
            .button("")
            .ghost()
            .small()
            .icon(IconName::Gear)
            .icon_only()
            .response();
        tooltips.push((settings, "设置".to_string()));
        if settings.clicked() {
            state.open_panel(Panel::Settings);
        }
    });
}

/// 底栏：左侧状态与倍速摘要，右侧固定快捷键提示。
fn draw_footer(state: &mut AppState, ui: &mut Ui<'_>) {
    let status = footer_status_text(state);
    ui.row()
        .w_fill()
        .h(FOOTER_HEIGHT)
        .bg(theme::CHROME)
        .items_center()
        .justify_between()
        .px(12.0)
        .gap(12.0)
        .children(|ui| {
            ui.text(status)
                .text_size(11.0)
                .text_color(theme::MUTED)
                .w_fill()
                .truncate();
            ui.text(format!(
                "空格 全局暂停　←/→ 全局 ±{}s　拖动中缝调整布局",
                state.global_step
            ))
                .text_size(11.0)
                .text_color(theme::MUTED);
        });
}

/// 组装底栏左侧的状态文本。
fn footer_status_text(state: &AppState) -> String {
    let filled = state.filled_count();
    if filled == 0 {
        return String::new();
    }
    let loaded: Vec<usize> = (0..4).filter(|&i| state.slots[i].loaded()).collect();
    let playing = loaded
        .iter()
        .filter(|&&i| {
            let status = state.slots[i].status;
            !status.paused && !status.ended
        })
        .count();
    let mut text = if playing == 0 {
        format!("{filled} 路已暂停")
    } else if playing == filled {
        format!("{filled} 路播放中")
    } else {
        format!("{playing} 路播放中 · {} 路已暂停", filled - playing)
    };
    let bases: Vec<f64> = loaded.iter().map(|&i| state.slots[i].base_rate).collect();
    let effective: Vec<f64> = loaded.iter().map(|&i| state.effective_of(i)).collect();
    text.push_str(&format!(
        " · 基线 {} · 叠加后 {}",
        model::rate_list(&bases),
        model::rate_list(&effective)
    ));
    text
}

/// 把标签按字符数截短并补省略号；用于不带宽度约束的标题 chip。
fn clip_label(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// 舞台内容：空态卡片或各窗格（背景、视频位图、标题/倍率 chip、HUD）与分隔带。
fn draw_stage(
    state: &mut AppState,
    ui: &mut Ui<'_>,
    stage_w: f32,
    stage_h: f32,
    scale: f32,
    tooltips: &mut Tooltips,
) {
    let visible = state.visible_slots();
    if visible.is_empty() {
        draw_empty_stage(ui, stage_w, stage_h);
        return;
    }
    let rects = layout::compute(state.layout, stage_w, stage_h, state.ratios, layout::GAP);
    for (slot, rect) in visible.iter().copied().zip(rects.iter().copied()) {
        draw_pane(state, ui, slot, rect, scale);
    }
    if let Some(cell) = layout::empty_cell(state.layout, stage_w, stage_h, state.ratios, layout::GAP) {
        ui.overlay(Place::At(cell.x, TOOLBAR_HEIGHT + cell.y))
            .w(cell.w)
            .h(cell.h)
            .p(8.0)
            .children(|ui| {
                ui.column()
                    .w_fill()
                    .h_fill()
                    .bg(theme::PANE)
                    .rounded(4.0)
                    .border(1.0, theme::EMPTY_BORDER)
                    .items_center()
                    .justify_center()
                    .children(|ui| {
                        ui.text("空位 · 拖入视频")
                            .text_size(12.0)
                            .text_color(theme::MUTED);
                    });
            });
    }
    for split in [Splitter::Vertical, Splitter::Horizontal] {
        let (x, y, w, h) = match split {
            Splitter::Vertical if layout::has_vertical(state.layout) => {
                ((stage_w - layout::GAP) * state.ratios.x, 0.0, layout::GAP, stage_h)
            }
            Splitter::Horizontal => {
                let Some((start, end)) =
                    layout::horizontal_span(state.layout, stage_w, state.ratios)
                else {
                    continue;
                };
                (
                    start,
                    (stage_h - layout::GAP) * state.ratios.y,
                    end - start,
                    layout::GAP,
                )
            }
            _ => continue,
        };
        ui.overlay(Place::At(x, TOOLBAR_HEIGHT + y))
            .w(w)
            .h(h)
            .bg(theme::LINE)
            .children(|_ui| {});
    }
    // 所有窗格的画面与分隔带声明完后再声明 HUD，HUD 的下拉浮层才能盖住后续窗格。
    for (slot, rect) in visible.iter().copied().zip(rects.iter().copied()) {
        draw_hud(state, ui, slot, rect, tooltips);
    }
}

/// 无任何已装载视频时的舞台占位卡片。
fn draw_empty_stage(ui: &mut Ui<'_>, stage_w: f32, stage_h: f32) {
    ui.overlay(Place::At(0.0, TOOLBAR_HEIGHT))
        .w(stage_w)
        .h(stage_h)
        .items_center()
        .justify_center()
        .children(|ui| {
            ui.column()
                .p(24.0)
                .bg(theme::PANE)
                .rounded(4.0)
                .border(1.0, theme::EMPTY_BORDER)
                .children(|ui| {
                    ui.text("空位 · 拖入视频")
                        .text_size(12.0)
                        .text_color(theme::MUTED);
                });
        });
}

/// 单个窗格的底层内容：底色、居中视频位图、顶部标题与有效倍率；HUD 在舞台末尾单独绘制。
fn draw_pane(state: &mut AppState, ui: &mut Ui<'_>, slot: usize, rect: layout::Rect, scale: f32) {
    ui.overlay(Place::At(rect.x, TOOLBAR_HEIGHT + rect.y))
        .w(rect.w)
        .h(rect.h)
        .bg(theme::PANE)
        .overflow_hidden()
        .children(|_ui| {});

    let bitmap: Option<Bitmap> = state.slots[slot].frame.clone();
    if let Some(bitmap) = bitmap {
        let (bw, bh) = bitmap.size();
        let raw_w = bw as f32 / scale;
        let raw_h = bh as f32 / scale;
        // 目标尺寸更新前可能短暂收到旧尺寸帧，显示侧再限幅一次，正常播放保持 1:1。
        let fit = fit_scale(rect.w, rect.h, raw_w, raw_h);
        let lw = raw_w * fit;
        let lh = raw_h * fit;
        let x = rect.x + (rect.w - lw) * 0.5;
        let y = rect.y + (rect.h - lh) * 0.5;
        ui.overlay(Place::At(x, TOOLBAR_HEIGHT + y))
            .children(|ui| {
                ui.image(&bitmap).size(lw, lh);
            });
    }

    let title = state.slots[slot]
        .path
        .as_deref()
        .map(|p| model::short_name(Path::new(p)))
        .unwrap_or_else(|| "—".to_string());
    let effective = state.effective_of(slot);
    ui.overlay(Place::At(rect.x + 8.0, TOOLBAR_HEIGHT + rect.y + 8.0))
        .w((rect.w - 16.0).max(0.0))
        .flex_row()
        .items_center()
        .justify_between()
        .gap(6.0)
        .children(|ui| {
            ui.row()
                .max_w((rect.w - 140.0).max(80.0))
                .px(7.0)
                .py(2.0)
                .bg(theme::CHIP_BG)
                .rounded(3.0)
                .overflow_hidden()
                .children(|ui| {
                    ui.text(clip_label(&title, 28))
                        .text_size(12.0)
                        .text_color(theme::TEXT);
                });
            ui.row()
                .px(6.0)
                .py(2.0)
                .bg(theme::ACCENT_WEAK)
                .rounded(3.0)
                .children(|ui| {
                    ui.text(format!("{effective:.2}×"))
                        .text_size(11.0)
                        .text_color(theme::ACCENT);
                });
        });
}

/// 窗格底部 HUD：时间、进度滑块、档位下拉、后退/播放暂停/前进、倍速下拉与移除。
fn draw_hud(
    state: &mut AppState,
    ui: &mut Ui<'_>,
    slot: usize,
    rect: layout::Rect,
    tooltips: &mut Tooltips,
) {
    let y = rect.y + rect.h - 42.0;
    let status = state.slots[slot].status;
    ui.overlay(Place::At(rect.x, TOOLBAR_HEIGHT + y))
        .w(rect.w)
        .h(42.0)
        .bg(theme::HUD_BG)
        .children(|ui| {
            ui.row()
                .w_fill()
                .h_fill()
                .items_center()
                .gap(5.0)
                .px(6.0)
                .children(|ui| {
                    ui.text(format!(
                        "{} / {}",
                        model::clock(status.position_ms),
                        model::clock(status.duration_ms)
                    ))
                    .text_size(11.0)
                    .text_color(theme::TEXT)
                    .truncate();

                    let mut fraction = state.sliders[slot].clamp(0.0, 1.0);
                    if ui
                        .slider(&mut fraction, 0.0..=1.0)
                        .step(0.001)
                        .w_fill()
                        .changed()
                    {
                        state.seek_pane_fraction(slot, fraction);
                    }

                    let current_step = state.slots[slot].step_seconds;
                    let step_options = step_options(&state.settings.steps, current_step);
                    let mut step = current_step;
                    let step_response = ui.select(&mut step, &step_options).small().response();
                    tooltips.push((step_response, "这一路的跳转档位".to_string()));
                    if step_response.changed() {
                        state.slots[slot].step_seconds = step;
                    }

                    let back = ui
                        .button("")
                        .ghost()
                        .small()
                        .icon(IconName::Minus)
                        .icon_only()
                        .response();
                    tooltips.push((back, "后退一个档位".to_string()));
                    if back.clicked() {
                        state.nudge_pane(slot, -1);
                    }

                    let playing = !status.paused && !status.ended;
                    let play_icon = if playing { IconName::Pause } else { IconName::Play };
                    let play_tip = if playing { "暂停" } else { "播放" };
                    let play = ui
                        .button("")
                        .ghost()
                        .small()
                        .icon(play_icon)
                        .icon_only()
                        .response();
                    tooltips.push((play, play_tip.to_string()));
                    if play.clicked() {
                        state.toggle_pane(slot);
                    }

                    let forward = ui
                        .button("")
                        .ghost()
                        .small()
                        .icon(IconName::Plus)
                        .icon_only()
                        .response();
                    tooltips.push((forward, "前进一个档位".to_string()));
                    if forward.clicked() {
                        state.nudge_pane(slot, 1);
                    }

                    let mut rate_options: Vec<(f64, String)> = state
                        .settings
                        .rates
                        .iter()
                        .filter_map(|label| model::parse_rate(label).map(|v| (v, label.clone())))
                        .collect();
                    let current_rate = state.slots[slot].base_rate;
                    if !rate_options.iter().any(|(v, _)| (*v - current_rate).abs() < 1e-9) {
                        rate_options.push((current_rate, format!("{current_rate:.2}×")));
                    }
                    let mut rate = current_rate;
                    let rate_response = ui.select(&mut rate, &rate_options).small().response();
                    tooltips.push((rate_response, "这一路的基线倍速".to_string()));
                    if rate_response.changed() {
                        state.set_pane_rate(slot, rate);
                    }

                    let close = ui
                        .button("")
                        .ghost()
                        .small()
                        .icon(IconName::Close)
                        .icon_only()
                        .response();
                    tooltips.push((close, "移除这一路".to_string()));
                    if close.clicked() {
                        state.remove_pane(slot);
                    }
                });
        });
}

/// 处理布局分隔带的悬停光标、按下开始拖动、移动更新比例与松开结束。
///
/// 横竖分隔线在交叉点同时命中时先记为 [`Splitter::Both`]，指针移动超过
/// [`DRAG_LOCK_DISTANCE`] 后按位移较大的轴锁定为竖向或横向分隔线。
fn handle_split_drag(state: &mut AppState, ui: &mut Ui<'_>, stage_w: f32, stage_h: f32) {
    let modal_open = state.panel.is_some() || state.notice.is_some();
    if modal_open {
        state.split_drag = None;
        return;
    }
    let pointer = ui.pointer();
    let (down, pressed) = {
        let input = ui.input();
        (input.down, input.pressed)
    };
    if let Some(mut drag) = state.split_drag {
        if down {
            if let Some((x, y)) = pointer {
                let local_y = y - TOOLBAR_HEIGHT;
                if drag.split == Splitter::Both {
                    let dx = x - drag.origin_x;
                    let dy = local_y - drag.origin_y;
                    if dx.abs() >= DRAG_LOCK_DISTANCE || dy.abs() >= DRAG_LOCK_DISTANCE {
                        drag.split = if dx.abs() >= dy.abs() {
                            Splitter::Vertical
                        } else {
                            Splitter::Horizontal
                        };
                    }
                }
                state.split_drag = Some(drag);
                match drag.split {
                    Splitter::Vertical => {
                        state.ratios = layout::drag(
                            state.layout,
                            stage_w,
                            stage_h,
                            state.ratios,
                            drag.split,
                            x + drag.offset_x,
                            local_y,
                        );
                        ui.set_cursor(CursorIcon::ResizeColumn);
                    }
                    Splitter::Horizontal => {
                        state.ratios = layout::drag(
                            state.layout,
                            stage_w,
                            stage_h,
                            state.ratios,
                            drag.split,
                            x,
                            local_y + drag.offset_y,
                        );
                        ui.set_cursor(CursorIcon::ResizeRow);
                    }
                    _ => ui.set_cursor(CursorIcon::Move),
                }
            }
            return;
        }
        state.split_drag = None;
    }
    if let Some((x, y)) = pointer {
        if x >= 0.0 && x <= stage_w && y >= TOOLBAR_HEIGHT && y <= TOOLBAR_HEIGHT + stage_h {
            let local_y = y - TOOLBAR_HEIGHT;
            let split = layout::hit_test(state.layout, stage_w, stage_h, state.ratios, x, local_y, 4.0);
            let cursor = match split {
                Splitter::Vertical => CursorIcon::ResizeColumn,
                Splitter::Horizontal => CursorIcon::ResizeRow,
                Splitter::Both => CursorIcon::Move,
                Splitter::None => CursorIcon::Default,
            };
            if split != Splitter::None {
                if pressed {
                    let line_x = (stage_w - layout::GAP) * state.ratios.x;
                    let line_y = (stage_h - layout::GAP) * state.ratios.y;
                    state.split_drag = Some(SplitDrag {
                        split,
                        offset_x: line_x - x,
                        offset_y: line_y - local_y,
                        origin_x: x,
                        origin_y: local_y,
                    });
                }
                ui.set_cursor(cursor);
            }
        }
    }
}

/// 对话框：通知优先；否则按当前面板声明原生对话框并分派内容。
fn draw_dialogs(state: &mut AppState, ui: &mut Ui<'_>) {
    if let Some(notice) = state.notice.clone() {
        ui.open_dialog(NOTICE_DIALOG);
        let _ = ui.dialog(NOTICE_DIALOG).title(notice.title).children(|ui| {
            ui.text(notice.message)
                .text_size(12.0)
                .text_color(theme::TEXT);
            ui.row().w_fill().justify_end().children(|ui| {
                if ui.button("确定").primary().small().clicked() {
                    ui.close_dialog(NOTICE_DIALOG);
                    state.dismiss_notice();
                }
            });
        });
        if ui.dialog_dismissed(NOTICE_DIALOG) {
            state.dismiss_notice();
        }
        return;
    }
    let Some(panel) = state.panel else { return; };
    ui.open_dialog(PANEL_DIALOG);
    match panel {
        Panel::Files => {
            let _ = ui.dialog(PANEL_DIALOG).title("打开视频").children(|ui| {
                files_dialog(state, ui);
            });
        }
        Panel::History => {
            let _ = ui.dialog(PANEL_DIALOG).title("历史").children(|ui| {
                history_dialog(state, ui);
            });
        }
        Panel::Settings => {
            let _ = ui.dialog(PANEL_DIALOG).title("设置").children(|ui| {
                settings_dialog(state, ui);
            });
        }
    }
    if ui.dialog_dismissed(PANEL_DIALOG) {
        state.close_panel();
    }
}

/// 文件面板：路径行、列头、目录/文件行、提示与底部操作。
fn files_dialog(state: &mut AppState, ui: &mut Ui<'_>) {
    let chosen = state.files.chosen();
    let selected_count = chosen.len();
    let mut total_size: u64 = 0;
    for path in &chosen {
        if let Ok(meta) = std::fs::metadata(path) {
            total_size = total_size.saturating_add(meta.len());
        }
    }
    let free = 4usize.saturating_sub(state.filled_count());
    ui.text(format!("已选 {selected_count} 个 · 还能放 {free} 路"))
        .text_size(11.0)
        .text_color(theme::MUTED);

    ui.row().w_fill().items_center().gap(6.0).children(|ui| {
        ui.text(files::breadcrumb(&state.files.dir))
            .text_size(11.0)
            .text_color(theme::TEXT)
            .w_fill()
            .truncate();
        if ui
            .button("上一级")
            .ghost()
            .small()
            .icon(IconName::ArrowUp)
            .clicked()
        {
            state.files_up();
        }
    });

    ui.row().w_fill().h(24.0).items_center().gap(8.0).px(8.0).children(|ui| {
        ui.column().w(24.0).children(|_ui| {});
        ui.text("名称")
            .text_size(11.0)
            .text_color(theme::MUTED)
            .w_fill();
        ui.text("大小")
            .text_size(11.0)
            .text_color(theme::MUTED)
            .w(78.0);
        ui.text("修改时间")
            .text_size(11.0)
            .text_color(theme::MUTED)
            .w(92.0);
    });

    let entries = state.files.entries.clone();
    let selected_paths = state.files.selected.clone();
    ui.scroll().h(250.0).w_fill().children(|ui| {
        if entries.is_empty() {
            ui.text("此文件夹中没有视频文件")
                .text_size(12.0)
                .text_color(theme::MUTED);
            return;
        }
        for entry in entries {
            let selected = selected_paths.contains(&entry.path);
            let is_dir = entry.is_dir;
            let path = entry.path.clone();
            let name = entry.name.clone();
            let size_label = entry.size_label.clone();
            let modified_label = entry.modified_label.clone();
            let ((), response) = ui
                .row()
                .h(32.0)
                .w_fill()
                .gap(8.0)
                .px(8.0)
                .items_center()
                .when(selected, |style| style.bg(theme::ACCENT_WEAK))
                .hover(|style| style.bg(theme::HOVER))
                .children_with_response(|ui| {
                    if is_dir {
                        ui.text("▸")
                            .text_size(12.0)
                            .text_color(theme::MUTED)
                            .w(24.0);
                    } else {
                        let mut checked = selected;
                        let changed = ui.checkbox(&mut checked, "").changed();
                        if changed {
                            state.files_toggle(&path);
                        }
                    }
                    ui.text(name)
                        .text_size(12.0)
                        .text_color(theme::TEXT)
                        .w_fill()
                        .truncate();
                    ui.text(size_label)
                        .text_size(11.0)
                        .text_color(theme::MUTED)
                        .w(78.0);
                    ui.text(modified_label)
                        .text_size(11.0)
                        .text_color(theme::MUTED)
                        .w(92.0);
                });
            if response.clicked() {
                if is_dir {
                    state.files_navigate(&path);
                } else {
                    state.files_toggle(&path);
                }
            }
        }
    });

    ui.text("只显示视频文件（.mkv .mp4 .webm .mov .avi）· 点名称勾选，点文件夹进入")
        .text_size(11.0)
        .text_color(theme::MUTED);

    ui.row().w_fill().items_center().justify_between().gap(8.0).children(|ui| {
        ui.text(format!(
            "已选 {selected_count} 个 · 合计 {}",
            model::human_size(total_size as i64)
        ))
        .text_size(11.0)
        .text_color(theme::MUTED);
        ui.row().items_center().gap(6.0).children(|ui| {
            if ui.button("取消").ghost().small().clicked() {
                state.close_panel();
            }
            let open_label = if selected_count > 0 {
                format!("打开选中 ({selected_count})")
            } else {
                "打开选中".to_string()
            };
            if ui
                .button(open_label)
                .primary()
                .small()
                .disabled(selected_count == 0)
                .clicked()
            {
                state.files_open_selected();
            }
        });
    });
}

/// 历史面板：播放历史与历史组合两个标签页。
fn history_dialog(state: &mut AppState, ui: &mut Ui<'_>) {
    let tabs_changed = {
        let options = [(HistoryTab::Plays, "播放历史"), (HistoryTab::Combinations, "历史组合")];
        ui.tabs(&mut state.history_tab, &options).line().changed()
    };
    if tabs_changed {
        let tab = state.history_tab;
        state.set_history_tab(tab);
    }
    match state.history_tab {
        HistoryTab::Plays => history_plays(state, ui),
        HistoryTab::Combinations => history_combinations(state, ui),
    }
}

/// 播放历史列表。
fn history_plays(state: &mut AppState, ui: &mut Ui<'_>) {
    let entries = state.history.sorted_entries();
    ui.text(format!("共 {} 条", entries.len()))
        .text_size(11.0)
        .text_color(theme::MUTED);
    if entries.is_empty() {
        ui.text("还没有播放记录")
            .text_size(12.0)
            .text_color(theme::MUTED);
    } else {
        ui.scroll().h(250.0).w_fill().children(|ui| {
            for entry in entries {
                let opened = state
                    .slots
                    .iter()
                    .any(|slot| slot.path.as_deref() == Some(entry.path.as_str()));
                let subtitle = model::history_subtitle(&entry);
                let name = model::short_name(Path::new(&entry.path));
                let path = entry.path.clone();
                ui.row()
                    .w_fill()
                    .py(6.0)
                    .px(6.0)
                    .items_center()
                    .gap(8.0)
                    .when(opened, |style| style.bg(theme::ACCENT_WEAK))
                    .rounded(4.0)
                    .children(|ui| {
                        ui.column().w_fill().gap(2.0).children(|ui| {
                            ui.text(name)
                                .text_size(12.0)
                                .text_color(theme::TEXT)
                                .truncate();
                            ui.text(subtitle)
                                .text_size(11.0)
                                .text_color(theme::MUTED)
                                .truncate();
                        });
                        if ui.button("继续").ghost().small().clicked() {
                            state.history_open_path(path.clone());
                        }
                    });
            }
        });
    }
    ui.row().w_fill().items_center().justify_between().children(|ui| {
        if ui.button("清除历史").ghost().small().clicked() {
            state.clear_history();
        }
        if ui.button("关闭").ghost().small().clicked() {
            state.close_panel();
        }
    });
}

/// 历史组合列表。
fn history_combinations(state: &mut AppState, ui: &mut Ui<'_>) {
    let entries = state.combinations.sorted_entries();
    ui.text(format!("共 {} 条历史组合", entries.len()))
        .text_size(11.0)
        .text_color(theme::MUTED);
    if entries.is_empty() {
        let wait = state.settings.combination_wait_secs;
        let hint = if wait == 0 {
            "历史组合记录已关闭（等待时间为 0）".to_string()
        } else {
            format!("还没有历史组合；在某个布局停留 {wait} 秒后会自动记住")
        };
        ui.text(hint).text_size(12.0).text_color(theme::MUTED);
    } else {
        ui.scroll().h(250.0).w_fill().children(|ui| {
            for entry in entries {
                let header = format!(
                    "{} · {} 路 · 记住于 {}",
                    layout_name(entry.layout),
                    entry.files.len(),
                    model::relative_time(entry.remembered_at)
                );
                let signature = CombinationSignature::new(entry.layout, entry.files.clone());
                let files = entry.files.clone();
                ui.row()
                    .w_fill()
                    .py(6.0)
                    .px(6.0)
                    .items_start()
                    .gap(8.0)
                    .children(|ui| {
                        ui.column().w_fill().gap(2.0).children(|ui| {
                            ui.text(header)
                                .text_size(12.0)
                                .text_color(theme::TEXT)
                                .truncate();
                            for (index, file) in files.iter().enumerate() {
                                let missing = state.combo_missing_paths.contains(file);
                                let line = if missing {
                                    format!("{}  {}（缺失）", index + 1, model::short_name(Path::new(file)))
                                } else {
                                    format!("{}  {}", index + 1, model::short_name(Path::new(file)))
                                };
                                let color = if missing { theme::ACCENT } else { theme::MUTED };
                                ui.text(line).text_size(11.0).text_color(color).truncate();
                            }
                        });
                        if ui.button("恢复").ghost().small().clicked() {
                            if let Some(signature) = signature.clone() {
                                state.restore_combination(&signature);
                            }
                        }
                    });
            }
        });
    }
    ui.row().w_fill().items_center().justify_between().children(|ui| {
        if ui.button("清除历史组合").ghost().small().clicked() {
            state.clear_combinations();
        }
        if ui.button("关闭").ghost().small().clicked() {
            state.close_panel();
        }
    });
}

/// 设置面板：说明「点击保存后生效」，输入框绑定草稿，保存时校验。
fn settings_dialog(state: &mut AppState, ui: &mut Ui<'_>) {
    ui.text("点击保存后生效")
        .text_size(11.0)
        .text_color(theme::MUTED);

    ui.text("倍速列表").text_size(12.0).text_color(theme::TEXT);
    ui.text_input(&mut state.draft_rates).w_fill();
    ui.text("逗号分隔；出现在每路倍速下拉里")
        .text_size(11.0)
        .text_color(theme::MUTED);

    ui.text("跳转档位").text_size(12.0).text_color(theme::TEXT);
    ui.text_input(&mut state.draft_steps).w_fill();
    ui.text("逗号分隔；出现在每路与全局档位下拉里")
        .text_size(11.0)
        .text_color(theme::MUTED);

    ui.switch(&mut state.settings_history_draft, "播放历史");
    ui.text("记录每个文件的播放位置，重开时从上次位置继续")
        .text_size(11.0)
        .text_color(theme::MUTED);

    ui.row().w_fill().items_center().gap(6.0).children(|ui| {
        ui.text("历史组合等待").text_size(12.0).text_color(theme::TEXT);
        ui.text_input(&mut state.draft_wait).w(110.0);
        ui.text("秒").text_size(12.0).text_color(theme::TEXT);
    });
    ui.text("布局与已打开视频保持不变达到该时间后，自动记住当前组合；0 关闭，范围 0–600")
        .text_size(11.0)
        .text_color(theme::MUTED);

    ui.row().w_fill().items_center().justify_between().children(|ui| {
        if ui.button("恢复默认").ghost().small().clicked() {
            state.settings_reset();
        }
        ui.row().items_center().gap(6.0).children(|ui| {
            if ui.button("取消").ghost().small().clicked() {
                state.close_panel();
            }
            if ui.button("保存").primary().small().clicked() {
                state.settings_save();
            }
        });
    });
}

/// 全局键盘：面板/通知打开时不处理；否则处理 Esc、Space、1–7 与 ←/→（按住由 update 轮询 driver）。
fn handle_keys(state: &mut AppState, ui: &mut Ui<'_>) {
    if state.panel.is_some() || state.notice.is_some() {
        state.cancel_hold();
        return;
    }
    if ui.key_pressed(Key::Escape) {
        state.cancel_hold();
        ui.take_key(Key::Escape);
    }
    if ui.key_pressed(Key::Space) {
        state.toggle_all();
        ui.take_key(Key::Space);
    }
    for (index, layout) in Layout::ALL.iter().enumerate() {
        let ch = char::from_digit((index + 1) as u32, 10).unwrap_or('1');
        if ui.shortcut_pressed(Shortcut::new(ch)) && layout.valid_for(state.layout_count()) {
            state.set_layout(*layout);
        }
    }
    let supports_keypoll = state.keypoll_available();
    if supports_keypoll {
        if ui.key_pressed(Key::Left) {
            state.begin_hold(-1);
            ui.take_key(Key::Left);
        }
        if ui.key_pressed(Key::Right) {
            state.begin_hold(1);
            ui.take_key(Key::Right);
        }
    } else {
        if ui.key_pressed(Key::Left) {
            state.seek_all(-model::step_ms(state.global_step));
            ui.take_key(Key::Left);
        }
        if ui.key_pressed(Key::Right) {
            state.seek_all(model::step_ms(state.global_step));
            ui.take_key(Key::Right);
        }
    }
}

/// 处理系统文件拖放：逐个尝试打开到下一个空槽。
fn handle_dropped(state: &mut AppState, ui: &mut Ui<'_>) {
    let dropped = ui.input().dropped.clone();
    for path in dropped {
        state.add_file(&path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 档位下拉使用设置列表并在缺失时保留当前值() {
        let steps = ["5s".to_string(), "15s".to_string(), "bad".to_string()];
        assert_eq!(
            step_options(&steps, 10),
            vec![(5, "5s".to_string()), (15, "15s".to_string()), (10, "10s".to_string())]
        );
        assert_eq!(
            step_options(&steps, 15),
            vec![(5, "5s".to_string()), (15, "15s".to_string())]
        );
    }

    #[test]
    fn 位图正常保持原比例超出时按窗格限幅() {
        assert_eq!(fit_scale(800.0, 450.0, 640.0, 360.0), 1.0);
        assert_eq!(fit_scale(400.0, 450.0, 800.0, 400.0), 0.5);
        assert_eq!(fit_scale(800.0, 225.0, 800.0, 450.0), 0.5);
        assert_eq!(fit_scale(800.0, 450.0, 0.0, 450.0), 1.0);
    }
}
