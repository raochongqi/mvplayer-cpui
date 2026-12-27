//! 与 Fyne 版行为一致的纯模型函数：倍速、时间、文本与控制器语义。

use chrono::{Local, TimeZone as _};

use crate::storage::HistoryEntry;

pub const MIN_RATE: f64 = 0.5;
pub const MAX_RATE: f64 = 8.0;
pub const MIN_OVERLAY: f64 = -0.5;
pub const MAX_OVERLAY: f64 = 7.5;

pub fn clamp_rate(rate: f64) -> f64 {
    rate.clamp(MIN_RATE, MAX_RATE)
}

pub fn effective_rate(base: f64, overlay: f64) -> f64 {
    clamp_rate(base + overlay)
}

pub fn clamp_overlay(v: f64) -> f64 {
    v.clamp(MIN_OVERLAY, MAX_OVERLAY)
}

/// 工具栏当前叠加值的文案，如 `＋0.25×` / `−0.25×`。
pub fn overlay_label(overlay: f64) -> String {
    if overlay < 0.0 {
        format!("−{:.2}×", -overlay)
    } else {
        format!("＋{:.2}×", overlay)
    }
}

/// Fyne 版的固定预设列表（工具栏的全局倍速下拉始终使用这一份）。
pub fn preset_rates() -> Vec<String> {
    ["0.5×", "0.75×", "1.0×", "1.25×", "1.5×", "2.0×", "3.0×", "4.0×", "6.0×", "8.0×"]
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// Fyne 版的固定全局档位列表。
pub fn preset_global_steps() -> Vec<String> {
    ["10s", "30s", "60s", "120s"]
        .into_iter()
        .map(str::to_string)
        .collect()
}

pub fn overlay_steps() -> Vec<String> {
    ["0.1", "0.25", "0.5", "1.0"]
        .into_iter()
        .map(str::to_string)
        .collect()
}

pub fn parse_rate(s: &str) -> Option<f64> {
    let s = s.trim().trim_end_matches('×').trim();
    s.parse::<f64>().ok()
}

pub fn parse_step(s: &str) -> Option<i64> {
    let s = s.trim().trim_end_matches('s').trim();
    s.parse::<i64>().ok()
}

pub fn step_ms(seconds: i64) -> i64 {
    seconds * 1000
}

/// 同时按英文逗号、中文逗号和 ASCII 空格切分，再按 Go `strings.TrimSpace` 的意图去空白。
pub fn split_list(s: &str) -> Vec<String> {
    s.split(|c| c == ',' || c == '，' || c == ' ')
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .map(str::to_string)
        .collect()
}

/// `00:12:34` / `00:12`；负值按 0。
pub fn clock(ms: i64) -> String {
    let total = ms.max(0) / 1000;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Fyne 的 `shortName`：只取文件名，超过 48 个字符时保留前 45 个并加省略号。
pub fn short_name(path: &std::path::Path) -> String {
    let base = path
        .file_name()
        .and_then(|x| x.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let chars: Vec<char> = base.chars().collect();
    if chars.len() > 48 {
        let mut out: String = chars.iter().take(45).collect();
        out.push('…');
        out
    } else {
        base
    }
}

/// Fyne `humanSize`：1024 进制，B 用整数，其他用一位小数。
pub fn human_size(size: i64) -> String {
    let mut v = size as f64;
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut i = 0usize;
    while v >= 1024.0 && i + 1 < units.len() {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{v:.0} {}", units[i])
    } else {
        format!("{v:.1} {}", units[i])
    }
}

/// 把 Unix 秒格式化成历史面板的「今天 / 昨天 / MM-DD HH:MM」。
pub fn relative_time_at(unix: i64, now: chrono::DateTime<Local>) -> String {
    let Some(t) = Local.timestamp_opt(unix, 0).single() else {
        return "—".to_string();
    };
    let today = now.date_naive();
    let tdate = t.date_naive();
    let yesterday = today.pred_opt().unwrap_or(today);
    if tdate >= today {
        format!("今天 {}", t.format("%H:%M"))
    } else if tdate == yesterday {
        format!("昨天 {}", t.format("%H:%M"))
    } else {
        t.format("%m-%d %H:%M").to_string()
    }
}

pub fn relative_time(unix: i64) -> String {
    relative_time_at(unix, Local::now())
}

/// 将 Unix 秒格式化成文件列表里的修改时间。
pub fn mtime_label(mtime: i64) -> String {
    match Local.timestamp_opt(mtime, 0).single() {
        Some(t) => t.format("%m-%d %H:%M").to_string(),
        None => "—".to_string(),
    }
}

/// Fyne `historySubtitle`：`上次看到 位置 [/ 时长] · 相对时间`。
pub fn history_subtitle(entry: &HistoryEntry) -> String {
    let mut pos = clock(entry.position_ms);
    if entry.duration_ms > 0 {
        pos.push_str(" / ");
        pos.push_str(&clock(entry.duration_ms));
    }
    format!("上次看到 {pos} · {}", relative_time(entry.updated_at))
}

/// 把基础倍速 / 叠加倍速列表格式化成状态栏用的一段文本。
pub fn rate_list(labels: &[f64]) -> String {
    labels
        .iter()
        .map(|v| format!("{v:.2}×"))
        .collect::<Vec<_>>()
        .join(" / ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_math_matches_fyne() {
        assert_eq!(clamp_overlay(99.0), 7.5);
        assert_eq!(clamp_overlay(-99.0), -0.5);
        assert_eq!(effective_rate(2.0, -0.5), 1.5);
        assert_eq!(effective_rate(8.0, 1.0), 8.0);
        assert_eq!(effective_rate(0.1, 0.0), 0.5);
        assert_eq!(overlay_label(0.0), "＋0.00×");
        assert_eq!(overlay_label(-0.25), "−0.25×");
    }

    #[test]
    fn parsing_and_splitting_match_fyne() {
        assert_eq!(parse_rate(" 1.25× "), Some(1.25));
        assert_eq!(parse_rate("1,5"), None);
        assert_eq!(parse_step("30s"), Some(30));
        assert_eq!(parse_step("30"), Some(30));
        assert_eq!(split_list("1.0×, 1.5×，2.0×   3.0×"), vec!["1.0×", "1.5×", "2.0×", "3.0×"]);
        assert!(split_list("").is_empty());
    }

    #[test]
    fn clock_and_short_name_match_fyne() {
        assert_eq!(clock(-5), "00:00");
        assert_eq!(clock(12_340), "00:12");
        assert_eq!(clock(3_661_000), "01:01:01");
        let long = format!("{}.mkv", "a".repeat(60));
        let short = short_name(std::path::Path::new(&long));
        assert_eq!(short.chars().count(), 46);
        assert!(short.ends_with('…'));
    }

    #[test]
    fn human_size_matches_fyne_examples() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(2 * 1024 * 1024 * 1024), "2.0 GB");
    }
}
