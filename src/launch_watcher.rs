use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use crate::bigwalk::PROCESS_NAME;
use crate::platform;

#[derive(Clone, Copy, Debug)]
pub enum LaunchPhase {
    Generating,
    GenerationDone,
    Ready,
    Exited,
    Crashed,
}

const POLL: Duration = Duration::from_millis(400);
// the process can blink while steam hands over, so only give up after a few misses in a row
const MISSES_BEFORE_EXIT: u32 = 5;
const GENERATION_NEEDED: &str = "Running Cpp2IL to generate dummy assemblies";
const MOD_ALIVE: &str = "Chainloader startup complete";

// tails the BepInEx log so the launcher can explain one-time interop generation
pub struct GameStartupWatcher {
    cancel: Arc<AtomicBool>,
    game: Arc<AtomicU32>,
    crash_marker: PathBuf,
}

impl GameStartupWatcher {
    pub fn start(game_path: &Path, report: impl Fn(LaunchPhase) + Send + 'static) -> GameStartupWatcher {
        let log_path = game_path.join("BepInEx").join("LogOutput.log");
        let crash_marker = game_path.join("UserData").join("BigWalkVRInstaller").join("GameSession.lock");
        // everything already in there belongs to the previous run
        let offset = fs::metadata(&log_path).map_or(0, |metadata| metadata.len());
        fs::create_dir_all(crash_marker.parent().unwrap()).unwrap();
        fs::write(&crash_marker, chrono::Utc::now().to_rfc3339()).unwrap();
        let watcher = GameStartupWatcher { cancel: Arc::new(AtomicBool::new(false)), game: Arc::new(AtomicU32::new(0)), crash_marker: crash_marker.clone() };
        let cancel = watcher.cancel.clone();
        let game = watcher.game.clone();
        std::thread::spawn(move || watch(log_path, offset, crash_marker, cancel, game, report));
        watcher
    }

    pub fn stop(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    // best effort, the tracked process is the one that gets stopped
    pub fn stop_game(&self) {
        let _ = fs::remove_file(&self.crash_marker);
        let pid = match self.game.load(Ordering::SeqCst) {
            0 => platform::find_process(PROCESS_NAME),
            pid => Some(pid),
        };
        if let Some(pid) = pid {
            platform::kill_process(pid);
        }
    }
}

fn watch(log_path: PathBuf, mut offset: u64, crash_marker: PathBuf, cancel: Arc<AtomicBool>, game: Arc<AtomicU32>, report: impl Fn(LaunchPhase)) {
    let report = |phase| {
        if !cancel.load(Ordering::SeqCst) {
            report(phase);
        }
    };
    let (mut saw_game, mut ready, mut generating, mut misses) = (false, false, false, 0);
    while !cancel.load(Ordering::SeqCst) {
        // once the mod is up there is nothing left to read, so just watch the process
        if !ready {
            for line in read_new_lines(&log_path, &mut offset) {
                if line.contains(GENERATION_NEEDED) {
                    generating = true;
                    report(LaunchPhase::Generating);
                } else if line.contains(MOD_ALIVE) {
                    if generating {
                        report(LaunchPhase::GenerationDone);
                    }
                    ready = true;
                    report(LaunchPhase::Ready);
                    break;
                }
            }
        }

        // steam owns the launch, so the game is found by name once and then tracked by pid
        let tracked = game.load(Ordering::SeqCst);
        let alive = if tracked != 0 && platform::process_alive(tracked) {
            true
        } else {
            let found = platform::find_process(PROCESS_NAME);
            game.store(found.unwrap_or(0), Ordering::SeqCst);
            found.is_some()
        };
        if alive {
            saw_game = true;
            misses = 0;
        } else if saw_game {
            misses += 1;
            if misses >= MISSES_BEFORE_EXIT {
                let crashed = crash_marker.exists();
                if crashed {
                    let _ = fs::remove_file(&crash_marker);
                }
                report(if crashed { LaunchPhase::Crashed } else { LaunchPhase::Exited });
                return;
            }
        }
        std::thread::sleep(POLL);
    }
}

// reads whole lines only, a half written tail stays for the next poll
fn read_new_lines(path: &Path, offset: &mut u64) -> Vec<String> {
    let Ok(mut file) = File::open(path) else { return Vec::new() };
    let Ok(length) = file.metadata().map(|metadata| metadata.len()) else { return Vec::new() };
    // BepInEx recreated the log
    if length < *offset {
        *offset = 0;
    }
    if length == *offset || file.seek(SeekFrom::Start(*offset)).is_err() {
        return Vec::new();
    }
    let mut buffer = Vec::new();
    if file.take(length - *offset).read_to_end(&mut buffer).is_err() {
        return Vec::new();
    }
    let Some(cut) = buffer.iter().rposition(|&byte| byte == b'\n') else { return Vec::new() };
    *offset += cut as u64 + 1;
    String::from_utf8_lossy(&buffer[..cut]).split('\n').map(String::from).collect()
}
