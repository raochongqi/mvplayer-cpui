//! 键盘按住检测：CPUI 只提供按下事件，按住连跳由 `device_query` 轮询物理键状态实现。
//!
//! 不支持查询的系统（或初始化失败）返回 `None`，调用方退化为按下即跳一次。

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use device_query::{DeviceQuery, DeviceState, Keycode};

/// 按住多少毫秒后开始第一次连跳。
pub const HOLD_DELAY: Duration = Duration::from_millis(500);

/// 一次轮询的推进结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldAction {
    /// 无变化。
    None,
    /// 短按后松开：跳一次 `dir * step_ms`（`dir` 为方向，`step_ms` 为推进时传入的档位毫秒数）。
    ShortPress(i64),
    /// 按住达到节拍：再跳一次 `dir * step_ms`。
    Step(i64),
}

/// ←/→ 的按住状态机。
#[derive(Clone, Debug)]
pub struct HoldState {
    pub dir: Option<i64>,
    next_step: Instant,
    ticks: u32,
}

impl Default for HoldState {
    fn default() -> Self {
        Self { dir: None, next_step: Instant::now(), ticks: 0 }
    }
}

impl HoldState {
    /// 开始按住 `dir`（-1 左，+1 右）；同一时刻只有一个方向处于按住状态。
    ///
    /// 已经按着同一方向时（Windows 键盘自动重复会反复上报按下事件）保持原计时，不重新开始。
    pub fn start(&mut self, dir: i64, now: Instant) {
        if self.dir == Some(dir) {
            return;
        }
        self.dir = Some(dir);
        self.ticks = 0;
        self.next_step = now + HOLD_DELAY;
    }

    /// 取消当前按住状态。
    pub fn cancel(&mut self) {
        self.dir = None;
        self.ticks = 0;
    }

    /// 是否有方向正被按住。
    pub fn active(&self) -> bool {
        self.dir.is_some()
    }
}

/// 按当前物理键状态推进按住状态机。
///
/// # 参数
/// - `hold`：状态机；
/// - `is_down`：目标方向键当前是否按下，`None` 表示无法查询；
/// - `blocked`：当前是否应屏蔽（对话框打开或输入框聚焦）；
/// - `now`：本帧时间；
/// - `step_ms`：一次跳转的毫秒数，由调用方取当前档位。
///
/// # 返回值
/// 松开时若从未触发连跳返回 `ShortPress`；按住满 `HOLD_DELAY` 后每满一个节拍返回 `Step`。
pub fn advance_hold(
    hold: &mut HoldState,
    is_down: Option<bool>,
    blocked: bool,
    now: Instant,
    step_ms: i64,
) -> HoldAction {
    let Some(dir) = hold.dir else { return HoldAction::None; };
    if blocked {
        hold.cancel();
        return HoldAction::None;
    }
    match is_down {
        Some(true) => {
            if now >= hold.next_step {
                hold.ticks += 1;
                hold.next_step = now + HOLD_DELAY;
                HoldAction::Step(dir * step_ms)
            } else {
                HoldAction::None
            }
        }
        Some(false) => {
            let ticks = hold.ticks;
            hold.cancel();
            if ticks == 0 { HoldAction::ShortPress(dir * step_ms) } else { HoldAction::None }
        }
        None => {
            hold.cancel();
            HoldAction::None
        }
    }
}

/// 物理键查询器；初始化失败时 `state` 为 `None`。
pub struct KeyPoll {
    state: Option<DeviceState>,
}

impl KeyPoll {
    /// 创建设备状态；平台不支持或初始化 panic 时退化为不可用。
    pub fn new() -> Self {
        let state = catch_unwind(AssertUnwindSafe(DeviceState::new)).ok();
        Self { state }
    }

    /// 查询 ←（`dir < 0`）或 →（`dir >= 0`）当前是否按下；无法查询时返回 `None`。
    pub fn is_down(&self, dir: i64) -> Option<bool> {
        let state = self.state.as_ref()?;
        let target = if dir < 0 { Keycode::Left } else { Keycode::Right };
        let keys = catch_unwind(AssertUnwindSafe(|| state.get_keys())).ok()?;
        Some(keys.contains(&target))
    }
}

impl Default for KeyPoll {
    fn default() -> Self { Self::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用的全局档位（毫秒）。
    const STEP_MS: i64 = 5_000;

    #[test]
    fn 短按在松开时只跳一次() {
        let t0 = Instant::now();
        let mut hold = HoldState::default();
        hold.start(-1, t0);
        assert_eq!(advance_hold(&mut hold, Some(true), false, t0 + Duration::from_millis(100), STEP_MS), HoldAction::None);
        assert_eq!(advance_hold(&mut hold, Some(false), false, t0 + Duration::from_millis(200), STEP_MS), HoldAction::ShortPress(-STEP_MS));
        assert!(!hold.active());
        assert_eq!(advance_hold(&mut hold, Some(false), false, t0 + Duration::from_millis(300), STEP_MS), HoldAction::None);
    }

    #[test]
    fn 按住五百毫秒后每五百毫秒连跳() {
        let t0 = Instant::now();
        let mut hold = HoldState::default();
        hold.start(1, t0);
        assert_eq!(advance_hold(&mut hold, Some(true), false, t0 + Duration::from_millis(499), STEP_MS), HoldAction::None);
        assert_eq!(advance_hold(&mut hold, Some(true), false, t0 + Duration::from_millis(500), STEP_MS), HoldAction::Step(STEP_MS));
        assert_eq!(advance_hold(&mut hold, Some(true), false, t0 + Duration::from_millis(800), STEP_MS), HoldAction::None);
        assert_eq!(advance_hold(&mut hold, Some(true), false, t0 + Duration::from_millis(1000), STEP_MS), HoldAction::Step(STEP_MS));
        assert_eq!(advance_hold(&mut hold, Some(false), false, t0 + Duration::from_millis(1200), STEP_MS), HoldAction::None);
    }

    #[test]
    fn 屏蔽或无法查询时取消按住() {
        let t0 = Instant::now();
        let mut hold = HoldState::default();
        hold.start(-1, t0);
        assert_eq!(advance_hold(&mut hold, Some(false), true, t0 + Duration::from_millis(600), STEP_MS), HoldAction::None);
        assert!(!hold.active());
        hold.start(1, t0);
        assert_eq!(advance_hold(&mut hold, None, false, t0 + Duration::from_millis(600), STEP_MS), HoldAction::None);
        assert!(!hold.active());
    }

    #[test]
    fn 自动重复不重置连跳计时() {
        let t0 = Instant::now();
        let mut hold = HoldState::default();
        hold.start(1, t0);
        hold.start(1, t0 + Duration::from_millis(100));
        hold.start(1, t0 + Duration::from_millis(200));
        assert_eq!(advance_hold(&mut hold, Some(true), false, t0 + Duration::from_millis(400), STEP_MS), HoldAction::None);
        assert_eq!(advance_hold(&mut hold, Some(true), false, t0 + Duration::from_millis(500), STEP_MS), HoldAction::Step(STEP_MS));
        assert_eq!(advance_hold(&mut hold, Some(true), false, t0 + Duration::from_millis(900), STEP_MS), HoldAction::None);
        assert_eq!(advance_hold(&mut hold, Some(true), false, t0 + Duration::from_millis(1000), STEP_MS), HoldAction::Step(STEP_MS));
        assert_eq!(advance_hold(&mut hold, Some(false), false, t0 + Duration::from_millis(1100), STEP_MS), HoldAction::None);
    }

    #[test]
    fn 连跳使用每次推进传入的当前档位() {
        let t0 = Instant::now();
        let mut hold = HoldState::default();
        hold.start(1, t0);
        assert_eq!(advance_hold(&mut hold, Some(true), false, t0 + Duration::from_millis(500), 5_000), HoldAction::Step(5_000));
        assert_eq!(advance_hold(&mut hold, Some(true), false, t0 + Duration::from_millis(1000), 15_000), HoldAction::Step(15_000));
        assert_eq!(advance_hold(&mut hold, Some(false), false, t0 + Duration::from_millis(1100), 15_000), HoldAction::None);
        hold.start(-1, t0);
        assert_eq!(advance_hold(&mut hold, Some(false), false, t0 + Duration::from_millis(200), 3_000), HoldAction::ShortPress(-3_000));
    }
}
