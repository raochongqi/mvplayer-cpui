#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

/// 把 libmpv 与播放器的日志写到 stderr；release 版在 Windows 上没有控制台，Linux 终端可见。
#[cfg(target_os = "linux")]
struct StderrLogger;

#[cfg(target_os = "linux")]
impl log::Log for StderrLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Debug
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            eprintln!("[{}] {}", record.level(), record.args());
        }
    }

    fn flush(&self) {}
}

#[cfg(target_os = "linux")]
static STDERR_LOGGER: StderrLogger = StderrLogger;

fn main() {
    #[cfg(target_os = "linux")]
    {
        let _ = log::set_logger(&STDERR_LOGGER);
        log::set_max_level(log::LevelFilter::Debug);
    }
    mvplayer_cpui::app::run();
}
