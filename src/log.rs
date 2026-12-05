use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

// persistent installer log, ~/.local/share on linux and LocalAppData on windows
const MAX_BYTES: u64 = 2 * 1024 * 1024;
static LOCK: Mutex<()> = Mutex::new(());

pub static FILE_PATH: LazyLock<PathBuf> = LazyLock::new(|| crate::platform::local_app_data().join("CircuitLordVRModInstaller").join("installer.log"));
pub static OLD_FILE_PATH: LazyLock<PathBuf> = LazyLock::new(|| FILE_PATH.with_extension("old.log"));

const NEWLINE: &str = if cfg!(windows) { "\r\n" } else { "\n" };

pub fn write(message: impl AsRef<str>) {
    let _guard = LOCK.lock().unwrap();
    fs::create_dir_all(FILE_PATH.parent().unwrap()).unwrap();
    // keeps the previous log beside the current one
    if fs::metadata(&*FILE_PATH).is_ok_and(|file| file.len() > MAX_BYTES) {
        let _ = fs::remove_file(&*OLD_FILE_PATH);
        fs::rename(&*FILE_PATH, &*OLD_FILE_PATH).unwrap();
    }
    let mut file = OpenOptions::new().create(true).append(true).open(&*FILE_PATH).unwrap();
    let time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
    write!(file, "{time} {}{NEWLINE}", message.as_ref()).unwrap();
}

// .NET's round trip format, which the mods' tools read, chrono has no 7 digit fraction
pub fn utc_now_round_trip() -> String {
    let now = chrono::Utc::now();
    format!("{}.{:07}Z", now.format("%Y-%m-%dT%H:%M:%S"), now.timestamp_subsec_nanos() / 100)
}

pub fn error(context: &str, error: &anyhow::Error) {
    write(format!("{context}: {error:?}"));
}

#[cfg(test)]
mod tests {
    #[test]
    fn round_trip_time_has_seven_digits() {
        let time = super::utc_now_round_trip();
        assert_eq!(time.len(), "2026-12-04T21:09:39.1234567Z".len(), "{time}");
    }
}
