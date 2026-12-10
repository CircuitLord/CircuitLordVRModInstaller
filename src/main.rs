#![cfg_attr(windows, windows_subsystem = "windows")]

mod i18n;
mod winicon;
mod app;
mod bepinex;
mod bigwalk;
mod crash_report;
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

/// 系统界面语言：中文返回 zh_CN，其余返回空（用英文原文）。
fn ui_language() -> &'static str {
    #[cfg(windows)]
    unsafe {
        unsafe extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        // LANG_CHINESE = 0x04，取主语言 ID 的低 10 位
        if GetUserDefaultUILanguage() & 0x3ff == 0x04 {
            return "zh_CN";
        }
    }
    ""
}

fn main() {
    // 优先用上次选择的语言，否则跟随系统
    let (saved, _) = settings::Settings::load();
    let language = saved.language.clone().unwrap_or_else(|| ui_language().to_string());
    i18n::set_language(language == "zh_CN");
    // 只有中文才加载语言包，英文保持源码原文
    if language == "zh_CN" {
        let _ = slint::select_bundled_translation("zh_CN");
    }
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
