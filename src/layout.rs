//! 七种布局与可拖动分隔线的纯计算逻辑（从 Fyne 版 internal/layout 移植）。

use serde::{Deserialize, Serialize};

/// 当前支持的布局；数组顺序就是工具栏顺序和数字快捷键 1–7 的顺序。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    One,
    TwoV,
    TwoH,
    ThreeL,
    ThreeR,
    ThreeQ,
    Four,
}

impl Layout {
    pub const ALL: [Layout; 7] = [
        Layout::One,
        Layout::TwoV,
        Layout::TwoH,
        Layout::ThreeL,
        Layout::ThreeR,
        Layout::ThreeQ,
        Layout::Four,
    ];

    /// 该布局显示多少个已装载画格。
    pub fn pane_count(self) -> usize {
        match self {
            Layout::One => 1,
            Layout::TwoV | Layout::TwoH => 2,
            Layout::ThreeL | Layout::ThreeR | Layout::ThreeQ => 3,
            Layout::Four => 4,
        }
    }

    /// 布局是否适用于正好 `n` 路视频；窗口层传入的 n 至少为 1。
    pub fn valid_for(self, n: usize) -> bool {
        self.pane_count() == n
    }

    /// 装载数量变化导致当前布局失效时使用的默认布局。
    pub fn default_for(n: usize) -> Layout {
        match n {
            1 => Layout::One,
            2 => Layout::TwoV,
            3 => Layout::ThreeL,
            _ => Layout::Four,
        }
    }

    pub fn from_index(index: usize) -> Option<Layout> {
        Self::ALL.get(index).copied()
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|it| *it == self).unwrap_or(0)
    }
}

/// 舞台坐标系中的一个矩形。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// 横纵两个分隔位置的逻辑比例。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ratios {
    pub x: f32,
    pub y: f32,
}

impl Default for Ratios {
    fn default() -> Self {
        Self { x: 0.5, y: 0.5 }
    }
}

impl Ratios {
    /// 把横纵比例限制在 0.1..=0.9。
    pub fn clamped(self) -> Self {
        Self {
            x: self.x.clamp(MIN_RATIO, MAX_RATIO),
            y: self.y.clamp(MIN_RATIO, MAX_RATIO),
        }
    }
}

/// 分隔线占用的视觉/拖动空间。
pub const GAP: f32 = 5.0;
pub const MIN_RATIO: f32 = 0.1;
pub const MAX_RATIO: f32 = 0.9;

/// 计算七个布局中每个已装载画格的矩形。
pub fn compute(layout: Layout, w: f32, h: f32, ratios: Ratios, gap: f32) -> Vec<Rect> {
    let ratios = ratios.clamped();
    let inner_w = w - gap;
    let inner_h = h - gap;
    let lw = inner_w * ratios.x;
    let rw = inner_w - lw;
    let th = inner_h * ratios.y;
    let bh = inner_h - th;

    match layout {
        Layout::One => vec![Rect { x: 0.0, y: 0.0, w, h }],
        Layout::TwoV => vec![
            Rect { x: 0.0, y: 0.0, w: lw, h },
            Rect { x: lw + gap, y: 0.0, w: rw, h },
        ],
        Layout::TwoH => vec![
            Rect { x: 0.0, y: 0.0, w, h: th },
            Rect { x: 0.0, y: th + gap, w, h: bh },
        ],
        Layout::ThreeL => vec![
            Rect { x: 0.0, y: 0.0, w: lw, h },
            Rect { x: lw + gap, y: 0.0, w: rw, h: th },
            Rect { x: lw + gap, y: th + gap, w: rw, h: bh },
        ],
        Layout::ThreeR => vec![
            Rect { x: 0.0, y: 0.0, w: lw, h: th },
            Rect { x: 0.0, y: th + gap, w: lw, h: bh },
            Rect { x: lw + gap, y: 0.0, w: rw, h },
        ],
        Layout::ThreeQ => vec![
            Rect { x: 0.0, y: 0.0, w: lw, h: th },
            Rect { x: lw + gap, y: 0.0, w: rw, h: th },
            Rect { x: 0.0, y: th + gap, w: lw, h: bh },
        ],
        Layout::Four => vec![
            Rect { x: 0.0, y: 0.0, w: lw, h: th },
            Rect { x: lw + gap, y: 0.0, w: rw, h: th },
            Rect { x: 0.0, y: th + gap, w: lw, h: bh },
            Rect { x: lw + gap, y: th + gap, w: rw, h: bh },
        ],
    }
}

/// ThreeQ 右下角空位的矩形；其他布局返回 None。
pub fn empty_cell(layout: Layout, w: f32, h: f32, ratios: Ratios, gap: f32) -> Option<Rect> {
    if layout != Layout::ThreeQ {
        return None;
    }
    let ratios = ratios.clamped();
    let inner_w = w - gap;
    let inner_h = h - gap;
    let x = inner_w * ratios.x + gap;
    let y = inner_h * ratios.y + gap;
    Some(Rect {
        x,
        y,
        w: inner_w - inner_w * ratios.x,
        h: inner_h - inner_h * ratios.y,
    })
}

/// 可拖动的分隔线方向。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Splitter {
    None,
    Vertical,
    Horizontal,
    /// 横竖分隔线在交叉点重叠：按下后按实际移动方向选择其中一条。
    Both,
}

pub fn has_vertical(layout: Layout) -> bool {
    matches!(layout, Layout::TwoV | Layout::ThreeL | Layout::ThreeR | Layout::ThreeQ | Layout::Four)
}

pub fn has_horizontal(layout: Layout) -> bool {
    matches!(
        layout,
        Layout::TwoH | Layout::ThreeL | Layout::ThreeR | Layout::ThreeQ | Layout::Four
    )
}

/// 水平分隔带在舞台横轴上的覆盖范围 `(起点, 终点)`；没有水平分隔时返回 None。
/// ThreeL 的分隔线只在右列、ThreeR 只在左列，其他水平分隔布局覆盖整个舞台宽度。
pub fn horizontal_span(layout: Layout, w: f32, ratios: Ratios) -> Option<(f32, f32)> {
    let lw = (w - GAP) * ratios.clamped().x;
    match layout {
        Layout::TwoH | Layout::ThreeQ | Layout::Four => Some((0.0, w)),
        Layout::ThreeL => Some((lw + GAP, w)),
        Layout::ThreeR => Some((0.0, lw)),
        _ => None,
    }
}

/// 返回布局实际暴露且指针位于其内的分隔线。Fyne 版中实际可拖区域就是 5px gap。
/// 横竖两条分隔线同时命中（交叉点）时返回 [`Splitter::Both`]。
pub fn hit_test(layout: Layout, w: f32, h: f32, ratios: Ratios, x: f32, y: f32, tol: f32) -> Splitter {
    let ratios = ratios.clamped();
    let vertical = if has_vertical(layout) {
        let line = (w - GAP) * ratios.x;
        x >= line - tol && x <= line + GAP + tol
    } else {
        false
    };
    let horizontal = if let Some((start, end)) = horizontal_span(layout, w, ratios) {
        let line = (h - GAP) * ratios.y;
        x >= start && x <= end && y >= line - tol && y <= line + GAP + tol
    } else {
        false
    };
    match (vertical, horizontal) {
        (true, true) => Splitter::Both,
        (true, false) => Splitter::Vertical,
        (false, true) => Splitter::Horizontal,
        (false, false) => Splitter::None,
    }
}

/// 把分隔线拖到绝对坐标后得到的新比例。
pub fn drag(layout: Layout, w: f32, h: f32, ratios: Ratios, split: Splitter, x: f32, y: f32) -> Ratios {
    let mut next = ratios.clamped();
    match split {
        Splitter::Vertical => {
            if w - GAP > 0.0 {
                next.x = (x / (w - GAP)).clamp(MIN_RATIO, MAX_RATIO);
            }
        }
        Splitter::Horizontal => {
            if h - GAP > 0.0 {
                next.y = (y / (h - GAP)).clamp(MIN_RATIO, MAX_RATIO);
            }
        }
        Splitter::Both => {
            if w - GAP > 0.0 {
                next.x = (x / (w - GAP)).clamp(MIN_RATIO, MAX_RATIO);
            }
            if h - GAP > 0.0 {
                next.y = (y / (h - GAP)).clamp(MIN_RATIO, MAX_RATIO);
            }
        }
        Splitter::None => {}
    }
    let _ = layout;
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.0001
    }

    #[test]
    fn all_layouts_have_the_expected_pane_counts() {
        let counts: Vec<usize> = Layout::ALL.iter().map(|l| l.pane_count()).collect();
        assert_eq!(counts, vec![1, 2, 2, 3, 3, 3, 4]);
        assert!(Layout::One.valid_for(1));
        assert!(!Layout::One.valid_for(2));
        assert_eq!(Layout::default_for(1), Layout::One);
        assert_eq!(Layout::default_for(2), Layout::TwoV);
        assert_eq!(Layout::default_for(3), Layout::ThreeL);
        assert_eq!(Layout::default_for(4), Layout::Four);
    }

    #[test]
    fn four_layout_stays_inside_the_stage_and_leaves_a_gap() {
        let rects = compute(Layout::Four, 1000.0, 600.0, Ratios::default(), GAP);
        assert_eq!(rects.len(), 4);
        assert!(close(rects[0].w, 497.5));
        assert!(close(rects[0].h, 297.5));
        assert!(close(rects[1].x, 502.5));
        assert!(close(rects[2].y, 302.5));
        assert!(close(rects[3].x, 502.5));
        assert!(close(rects[3].y, 302.5));
        assert!(close(rects[3].x + rects[3].w, 1000.0));
        assert!(close(rects[3].y + rects[3].h, 600.0));
    }

    #[test]
    fn three_q_exposes_its_bottom_right_empty_cell() {
        let r = Ratios::default();
        let rects = compute(Layout::ThreeQ, 1000.0, 600.0, r, GAP);
        let empty = empty_cell(Layout::ThreeQ, 1000.0, 600.0, r, GAP).unwrap();
        assert_eq!(rects.len(), 3);
        assert!(close(empty.x, 502.5));
        assert!(close(empty.y, 302.5));
        assert!(empty_cell(Layout::Four, 1000.0, 600.0, r, GAP).is_none());
    }

    #[test]
    fn ratios_are_clamped_and_dragging_uses_whole_stage_minus_gap() {
        let r = Ratios { x: -2.0, y: 9.0 }.clamped();
        assert_eq!(r, Ratios { x: 0.1, y: 0.9 });
        let r = drag(Layout::TwoV, 1000.0, 600.0, Ratios::default(), Splitter::Vertical, 502.5, 0.0);
        assert!(close(r.x, 502.5 / 995.0));
        let r = drag(Layout::TwoH, 1000.0, 600.0, Ratios::default(), Splitter::Horizontal, 0.0, -10.0);
        assert!(close(r.y, 0.1));
    }

    #[test]
    fn hit_test_only_uses_splitters_that_the_layout_actually_draws() {
        let r = Ratios::default();
        assert_eq!(hit_test(Layout::One, 1000.0, 600.0, r, 497.5, 0.0, 0.0), Splitter::None);
        assert_eq!(hit_test(Layout::TwoV, 1000.0, 600.0, r, 497.5, 0.0, 0.0), Splitter::Vertical);
        assert_eq!(hit_test(Layout::TwoV, 1000.0, 600.0, r, 600.0, 0.0, 0.0), Splitter::None);
        assert_eq!(hit_test(Layout::TwoH, 1000.0, 600.0, r, 0.0, 297.5, 0.0), Splitter::Horizontal);
        assert_eq!(hit_test(Layout::ThreeQ, 1000.0, 600.0, r, 497.5, 297.5, 0.0), Splitter::Both);
        assert_eq!(hit_test(Layout::Four, 1000.0, 600.0, r, 200.0, 297.5, 0.0), Splitter::Horizontal);
        assert_eq!(hit_test(Layout::Four, 1000.0, 600.0, r, 497.5, 100.0, 0.0), Splitter::Vertical);
        assert_eq!(hit_test(Layout::Four, 1000.0, 600.0, r, 200.0, 100.0, 0.0), Splitter::None);
        assert_eq!(hit_test(Layout::Four, 1000.0, 600.0, r, 497.5, 297.5, 0.0), Splitter::Both);
        assert_eq!(hit_test(Layout::ThreeL, 1000.0, 600.0, r, 200.0, 297.5, 0.0), Splitter::None);
        assert_eq!(hit_test(Layout::ThreeL, 1000.0, 600.0, r, 800.0, 297.5, 0.0), Splitter::Horizontal);
        assert_eq!(hit_test(Layout::ThreeL, 1000.0, 600.0, r, 497.5, 297.5, 0.0), Splitter::Vertical);
        assert_eq!(hit_test(Layout::ThreeR, 1000.0, 600.0, r, 200.0, 297.5, 0.0), Splitter::Horizontal);
        assert_eq!(hit_test(Layout::ThreeR, 1000.0, 600.0, r, 800.0, 297.5, 0.0), Splitter::None);
    }

    #[test]
    fn horizontal_band_spans_only_the_columns_it_divides() {
        let r = Ratios::default();
        assert_eq!(horizontal_span(Layout::Four, 1000.0, r), Some((0.0, 1000.0)));
        assert_eq!(horizontal_span(Layout::ThreeQ, 1000.0, r), Some((0.0, 1000.0)));
        assert_eq!(horizontal_span(Layout::TwoH, 1000.0, r), Some((0.0, 1000.0)));
        assert_eq!(horizontal_span(Layout::ThreeL, 1000.0, r), Some((502.5, 1000.0)));
        assert_eq!(horizontal_span(Layout::ThreeR, 1000.0, r), Some((0.0, 497.5)));
        assert!(horizontal_span(Layout::TwoV, 1000.0, r).is_none());
        assert!(horizontal_span(Layout::One, 1000.0, r).is_none());
    }

    #[test]
    fn dragging_a_crossing_updates_both_axes() {
        let r = drag(Layout::Four, 1000.0, 600.0, Ratios::default(), Splitter::Both, 200.0, 450.0);
        assert!(close(r.x, 200.0 / 995.0));
        assert!(close(r.y, 450.0 / 595.0));
    }
}
