//! 运行统计与 JSON 报告：窗口/帧耗时、每路帧计数、位图构建耗时与帧间隔。
//!
//! 仅在设置 `MVPLAYER_STATS` 环境变量时写报告；统计采集本身始终开启（开销为几次纳秒计数与向量追加）。

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use cpui::FrameTiming;

/// 一次运行中单路视频的统计。
#[derive(Default)]
pub struct PaneStat {
    /// 第一次展示给 UI 的帧的时间。
    pub first_shown: Option<Instant>,
    /// 最近一次展示给 UI 的帧的时间。
    pub last_shown: Option<Instant>,
    /// 展示给 UI 的帧数。
    pub shown: u64,
    /// 相邻两帧展示时间间隔（毫秒）。
    pub intervals: Vec<f64>,
    /// 为该路新建 Bitmap 的次数。
    pub bitmap_builds: u64,
    /// 着色器/缩放等由 CPUI 内部完成；此处只累计 `Bitmap::from_rgba` 的纳秒数。
    pub bitmap_ns_sum: u128,
    /// 单次新建 `Bitmap::from_rgba` 的最长纳秒数。
    pub bitmap_ns_max: u128,
}

impl PaneStat {
    /// 记录一次 UI 取到新帧并展示的时刻，同时更新帧间隔统计。
    pub fn note_shown(&mut self, now: Instant) {
        if let Some(prev) = self.last_shown {
            self.intervals.push(now.duration_since(prev).as_secs_f64() * 1000.0);
        } else {
            self.first_shown = Some(now);
        }
        self.last_shown = Some(now);
        self.shown += 1;
    }

    /// 记录一次新建 Bitmap 的耗时。
    pub fn note_bitmap(&mut self, elapsed_ns: u128) {
        self.bitmap_builds += 1;
        self.bitmap_ns_sum += elapsed_ns;
        if elapsed_ns > self.bitmap_ns_max {
            self.bitmap_ns_max = elapsed_ns;
        }
    }
}

/// 一组样本的均值、p95 与最大值（毫秒）。
#[derive(Clone, Copy, Default)]
pub struct Dist {
    pub mean: f64,
    pub p95: f64,
    pub max: f64,
}

/// 计算样本分布；空样本返回 None。p95 取排序后 `ceil(0.95 n) - 1` 位置的值。
pub fn dist(values: &[f64]) -> Option<Dist> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let n = sorted.len();
    let idx = ((n as f64 * 0.95).ceil() as usize).saturating_sub(1).min(n - 1);
    let mean = values.iter().sum::<f64>() / n as f64;
    Some(Dist { mean, p95: sorted[idx], max: sorted[n - 1] })
}

/// 把样本分布写成 `{"mean":..,"p95":..,"max":..}`；无样本时为 `null`。
pub fn dist_json(values: &[f64]) -> String {
    match dist(values) {
        Some(d) => format!("{{\"mean\": {:.3}, \"p95\": {:.3}, \"max\": {:.3}}}", d.mean, d.p95, d.max),
        None => "null".to_string(),
    }
}

/// JSON 字符串字面量转义。
pub fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// 整个应用的运行统计。
pub struct Stats {
    /// 报告输出路径（`MVPLAYER_STATS`）；None 表示不写报告。
    pub report_path: Option<PathBuf>,
    /// 计时起点（首次 update）。
    pub start: Option<Instant>,
    /// `MVPLAYER_RUN_SECONDS`：自动退出秒数，0/未设置表示不自动退出。
    pub run_seconds: f64,
    /// 窗口逻辑尺寸。
    pub window_logical: (f32, f32),
    /// 窗口物理像素尺寸。
    pub window_px: (u32, u32),
    /// 缩放因子。
    pub scale: f32,
    /// 每帧 CPUI 布局耗时（含 ui() 调用）。
    pub layout_ms: Vec<f64>,
    /// 每帧 CPUI 绘制耗时。
    pub paint_ms: Vec<f64>,
    /// 每帧总耗时。
    pub total_ms: Vec<f64>,
    /// 上一次读取到的最新帧耗时指纹，用于去重多 pass 与环形缓冲。
    last_timing: Option<[u128; 4]>,
    /// 四路统计。
    pub panes: [PaneStat; 4],
    /// 已经观察过的帧耗时总数（含被环形缓冲挤掉的）。
    observed_timings: u64,
}

impl Stats {
    /// 按环境变量创建：`MVPLAYER_STATS` 为报告路径，`MVPLAYER_RUN_SECONDS` 为自动退出秒数。
    pub fn from_env() -> Self {
        let report_path = std::env::var_os("MVPLAYER_STATS").filter(|v| !v.is_empty()).map(PathBuf::from);
        let run_seconds = std::env::var("MVPLAYER_RUN_SECONDS")
            .ok()
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(0.0);
        Self {
            report_path,
            start: None,
            run_seconds,
            window_logical: (0.0, 0.0),
            window_px: (0, 0),
            scale: 0.0,
            layout_ms: Vec::new(),
            paint_ms: Vec::new(),
            total_ms: Vec::new(),
            last_timing: None,
            panes: std::array::from_fn(|_| PaneStat::default()),
            observed_timings: 0,
        }
    }

    /// 首次更新时开始计时。
    pub fn ensure_started(&mut self, now: Instant) {
        if self.start.is_none() {
            self.start = Some(now);
        }
    }

    /// 自动退出时刻；未设置 `MVPLAYER_RUN_SECONDS` 或尚未开始计时时为 None。
    pub fn deadline(&self) -> Option<Instant> {
        if self.run_seconds <= 0.0 {
            return None;
        }
        self.start.map(|s| s + std::time::Duration::from_secs_f64(self.run_seconds))
    }

    /// 吸收 CPUI 暴露的帧耗时：只处理指纹不同于上次的新条目，跳过环形缓冲里已记录的前缀。
    pub fn ingest(&mut self, times: &[FrameTiming]) {
        if times.is_empty() {
            return;
        }
        let fp = |t: &FrameTiming| [t.input.as_nanos(), t.layout.as_nanos(), t.paint.as_nanos(), t.total.as_nanos()];
        let start = match self.last_timing {
            Some(last) => match times.iter().rposition(|t| fp(t) == last) {
                Some(index) => index + 1,
                None => 0,
            },
            None => 0,
        };
        for t in &times[start..] {
            self.layout_ms.push(t.layout.as_secs_f64() * 1000.0);
            self.paint_ms.push(t.paint.as_secs_f64() * 1000.0);
            self.total_ms.push(t.total.as_secs_f64() * 1000.0);
            self.observed_timings += 1;
        }
        if let Some(last) = times.last() {
            self.last_timing = Some(fp(last));
        }
    }

    /// 已记录的 CPUI 帧数（含被 120 条环形缓冲挤掉的）。
    pub fn ui_frames(&self) -> u64 {
        self.observed_timings
    }
}

/// 写报告所需的一路当前信息。
pub struct PaneReport {
    pub slot: usize,
    pub path: String,
    pub bitmap_px: (u32, u32),
    pub render_us_mean: f64,
    pub render_us_max: f64,
    pub produced: u64,
    pub consumed: u64,
    pub dropped: u64,
    pub error: Option<String>,
}

/// 把统计与各路当前信息汇总成 JSON 并写往 `stats.report_path`；返回是否尝试写过。
pub fn write_report(stats: &Stats, panes: &[PaneReport], error: Option<&str>) -> Option<PathBuf> {
    let path = stats.report_path.clone()?;
    let now = Instant::now();
    let run_s = stats.start.map(|s| now.duration_since(s).as_secs_f64()).unwrap_or(0.0);
    let ui_frames = stats.ui_frames();
    let ui_fps = if run_s > 0.0 { ui_frames as f64 / run_s } else { 0.0 };
    let bitmap_builds: u64 = stats.panes.iter().map(|p| p.bitmap_builds).sum();
    let bitmap_ns_sum: u128 = stats.panes.iter().map(|p| p.bitmap_ns_sum).sum();
    let bitmap_us_mean = if bitmap_builds > 0 { (bitmap_ns_sum as f64 / bitmap_builds as f64) / 1000.0 } else { 0.0 };
    let mut shown_total = 0u64;
    let mut dropped_total = 0u64;
    let mut fps_values: Vec<f64> = Vec::new();
    let mut panes_json = String::new();
    for r in panes {
        let stat = &stats.panes[r.slot.min(3)];
        let shown_span_s = match (stat.first_shown, stat.last_shown) {
            (Some(a), Some(b)) => b.duration_since(a).as_secs_f64(),
            _ => 0.0,
        };
        let shown_fps = if stat.shown >= 2 && shown_span_s > 0.0 { (stat.shown - 1) as f64 / shown_span_s } else { 0.0 };
        let first_frame_ms = match (stats.start, stat.first_shown) {
            (Some(s), Some(f)) => f.duration_since(s).as_secs_f64() * 1000.0,
            _ => 0.0,
        };
        let err_json = match &r.error { Some(e) => json_string(e), None => "null".to_string() };
        if !panes_json.is_empty() {
            panes_json.push(',');
        }
        panes_json.push_str(&format!(concat!(
            "\n    {{\n",
            "      \"slot\": {},\n",
            "      \"path\": {},\n",
            "      \"bitmap_px\": [{}, {}],\n",
            "      \"produced\": {},\n",
            "      \"consumed\": {},\n",
            "      \"shown\": {},\n",
            "      \"dropped\": {},\n",
            "      \"not_shown\": {},\n",
            "      \"shown_fps\": {:.3},\n",
            "      \"shown_span_s\": {:.3},\n",
            "      \"first_frame_ms\": {:.2},\n",
            "      \"interval_ms\": {},\n",
            "      \"bitmap_builds\": {},\n",
            "      \"bitmap_build_us_mean\": {:.2},\n",
            "      \"bitmap_build_us_max\": {:.2},\n",
            "      \"mpv_render_us_mean\": {:.2},\n",
            "      \"mpv_render_us_max\": {:.2},\n",
            "      \"error\": {}\n",
            "    }}"
        ),
            r.slot, json_string(&r.path), r.bitmap_px.0, r.bitmap_px.1, r.produced, r.consumed, stat.shown, r.dropped,
            r.produced.saturating_sub(stat.shown), shown_fps, shown_span_s, first_frame_ms, dist_json(&stat.intervals),
            stat.bitmap_builds,
            if stat.bitmap_builds > 0 { (stat.bitmap_ns_sum as f64 / stat.bitmap_builds as f64) / 1000.0 } else { 0.0 },
            stat.bitmap_ns_max as f64 / 1000.0, r.render_us_mean, r.render_us_max, err_json));
        shown_total += stat.shown;
        dropped_total += r.dropped;
        fps_values.push(shown_fps);
    }
    let fps_min = fps_values.iter().copied().fold(f64::INFINITY, f64::min).min(0.0);
    let fps_max = fps_values.iter().copied().fold(f64::NEG_INFINITY, f64::max).max(0.0);
    let fps_mean = if fps_values.is_empty() { 0.0 } else { fps_values.iter().sum::<f64>() / fps_values.len() as f64 };
    let error_json = match error { Some(e) => json_string(e), None => "null".to_string() };
    let json = format!(concat!(
        "{{\n",
        "  \"cpui_version\": \"0.4.3\",\n",
        "  \"mode\": \"mvplayer\",\n",
        "  \"window_px\": [{}, {}],\n",
        "  \"window_logical\": [{:.2}, {:.2}],\n",
        "  \"scale_factor\": {:.4},\n",
        "  \"run_s\": {:.3},\n",
        "  \"seconds_setting\": {:.3},\n",
        "  \"ui_frames\": {},\n",
        "  \"ui_frames_per_s\": {:.3},\n",
        "  \"bitmap_build_count\": {},\n",
        "  \"bitmap_build_us_mean\": {:.2},\n",
        "  \"pane_shown_fps_min\": {:.3},\n",
        "  \"pane_shown_fps_mean\": {:.3},\n",
        "  \"pane_shown_fps_max\": {:.3},\n",
        "  \"pane_shown_total\": {},\n",
        "  \"pane_dropped_total\": {},\n",
        "  \"cpui_layout_ms\": {},\n",
        "  \"cpui_paint_ms\": {},\n",
        "  \"cpui_total_ms\": {},\n",
        "  \"panes\": [{}],\n",
        "  \"error\": {}\n",
        "}}\n"
    ),
        stats.window_px.0, stats.window_px.1, stats.window_logical.0, stats.window_logical.1, stats.scale,
        run_s, stats.run_seconds, ui_frames, ui_fps, bitmap_builds, bitmap_us_mean,
        fps_min, fps_mean, fps_max, shown_total, dropped_total,
        dist_json(&stats.layout_ms), dist_json(&stats.paint_ms), dist_json(&stats.total_ms), panes_json, error_json);
    match fs::write(&path, json) {
        Ok(()) => { log::info!("统计报告已写入 {}", path.display()); }
        Err(err) => { log::error!("写统计报告失败 {}: {err}", path.display()); }
    }
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 分布取均值和上分位() {
        let d = dist(&[1.0, 2.0, 3.0, 4.0]).unwrap();
        assert!((d.mean - 2.5).abs() < 1e-9);
        assert_eq!(d.max, 4.0);
        assert_eq!(d.p95, 4.0);
        assert!(dist(&[]).is_none());
    }

    #[test]
    fn 字符串转义() {
        assert_eq!(json_string("a\"b\\c\n"), "\"a\\\"b\\\\c\\n\"");
    }

    #[test]
    fn 帧间隔只在第二帧起记录() {
        let mut p = PaneStat::default();
        let t0 = Instant::now();
        p.note_shown(t0);
        assert_eq!(p.shown, 1);
        assert!(p.intervals.is_empty());
        p.note_shown(t0 + std::time::Duration::from_millis(33));
        assert_eq!(p.shown, 2);
        assert_eq!(p.intervals.len(), 1);
    }
}
