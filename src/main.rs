#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod bepinex;
mod bigwalk;
mod crash_report;
mod custom_mods;
#[cfg(target_os = "linux")]
mod dashboard;
mod fs_util;
mod launch_watcher;
mod log;
mod manifest;
mod packages;
mod platform;
mod repo;
mod settings;
#[cfg(windows)]
mod setup;
mod texture_streaming;
mod titanfall;
mod version;

slint::include_modules!();

pub const VERSION: &str = env!("INSTALLER_VERSION");

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    log::write(format!("start v{VERSION} args=[{}] os={}", args.join(" "), platform::os_version()));
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::write(format!("panic: {info}\n{}", std::backtrace::Backtrace::force_capture()));
        default_hook(info);
    }));
    if let Some(code) = platform::run_command_line(&args) {
        std::process::exit(code);
    }
    app::run();
}
