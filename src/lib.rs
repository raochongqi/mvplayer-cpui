//! mvplayer-cpui：mvPlayer 的 CPUI 0.4.3 重写（最多四路 libmpv，CPU 合成）。

pub mod app;
mod app_ui;
pub mod combination;
pub mod files;
pub mod keypoll;
pub mod layout;
#[cfg(target_os = "linux")]
pub(crate) mod mpv_gl;
pub mod model;
pub mod player;
pub mod stats;
pub mod storage;
pub mod theme;
pub mod video;
