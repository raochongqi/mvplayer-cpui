//! Fyne mvPlayer 的深灰蓝配色映射到 CPUI 主题 token；界面自绘部分直接使用下列常量。

use cpui::{Color, Theme};

pub const BG: Color = Color::hex(0x17181A);
pub const CHROME: Color = Color::hex(0x1A1C1F);
pub const PANE: Color = Color::hex(0x1E2023);
pub const LINE: Color = Color::hex(0x2A2D31);
pub const TEXT: Color = Color::hex(0xD7D9DD);
pub const MUTED: Color = Color::hex(0x8A8F98);
pub const ACCENT: Color = Color::hex(0x5B8CFF);
pub const HOVER: Color = Color::hex(0x23262A);
pub const ACCENT_WEAK: Color = ACCENT.alpha(0.16);
pub const CHIP_BG: Color = Color::hex(0x0A0B0D).alpha(0.55);
pub const HUD_BG: Color = Color::hex(0x0A0B0D).alpha(0.62);
pub const EMPTY_BORDER: Color = Color::hex(0x34383D);

/// cpui 的主键映射：保留默认字号、控件高度与动画，只替换颜色与圆角。
///
/// # 返回值
/// 暗色主题，供 `Options::theme` 传入。
pub fn app_theme() -> Theme {
    let mut t = Theme::dark();
    t.background = BG;
    t.foreground = TEXT;
    t.surface = CHROME;
    t.muted = PANE;
    t.muted_foreground = MUTED;
    t.border = LINE;
    t.border_strong = Color::hex(0x3A3F45);
    t.accent = ACCENT;
    t.accent_hover = Color::hex(0x709BFF);
    t.accent_active = Color::hex(0x4C7BF0);
    t.accent_foreground = Color::hex(0x0A0B0D);
    t.secondary = CHROME;
    t.secondary_foreground = TEXT;
    t.ring = ACCENT;
    t.selection = ACCENT.alpha(0.25);
    t.scrim = Color::hex(0x0A0B0D).alpha(0.60);
    t
}
