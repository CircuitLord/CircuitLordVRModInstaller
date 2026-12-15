use crate::i18n;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;

use crate::packages::owned_files;
use crate::{log, platform, repo};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TitanfallCrashMetadata {
    generated_utc: String,
    installer_version: String,
    mod_version: Option<String>,
    northstar_version: Option<String>,
    mod_sha256: Option<String>,
    os_version: String,
    is64_bit_operating_system: bool,
    capture_session: Option<String>,
    captured_mod_sha256: Option<String>,
    latest_session: Option<String>,
}

// session.json of xrkit's crash monitor: sha256 of the binaries it ran by file name, sessions of monitors before it name none
#[derive(Deserialize)]
struct TitanfallCaptureIdentity {
    #[serde(default)]
    files: BTreeMap<String, String>,
}

const SESSION_FILES: [&str; 18] = [
    "session.json", "monitor.txt", "incident.txt", "capture.txt", "stacks.txt", "stderr.txt", "diagnostics.txt", "exceptions.txt", "launcher.txt", "memory.txt", "engine.txt", "events.txt", "runtime.txt", "frames.csv", "northstar.txt", "LogOutput.log", "Player.log", "VirtualDesktop-OpenXR.log",
];

// entry name to file, in zip order
type Files = BTreeMap<String, PathBuf>;

pub fn create(game: &Path, output_directory: Option<&Path>) -> Result<PathBuf> {
    let mut logs = Files::new();
    logs.insert("BepInEx-LogOutput.log".into(), game.join("BepInEx").join("LogOutput.log"));
    logs.insert("Unity-Player.log".into(), platform::home().join("AppData").join("LocalLow").join("House House").join("Big Walk").join("Player.log"));

    // unity's crash handler keeps the crashing session's log and stack, the live Player.log is replaced on relaunch
    let crashes = std::env::temp_dir().join("House House").join("Big Walk").join("Crashes");
    if let Some(crash) = subdirectories(&crashes).into_iter().max_by_key(|directory| modified(directory)) {
        for name in ["error.log", "Player.log"] {
            logs.insert(format!("UnityCrash/{name}"), crash.join(name));
        }
    }

    let sessions = sessions(&game.join("BepInEx").join("crashes"));
    let session = newest_incident(&sessions);
    if let Some(session) = session {
        add_session_files(&mut logs, session, "Capture");
    }
    // crashes on the same evening often share a cause
    for earlier in sessions.iter().filter(|candidate| Some(*candidate) != session && has_incident(candidate)) {
        add_session_files(&mut logs, earlier, &format!("EarlierCrashes/{}", file_name(earlier)));
    }
    if let Some(latest) = sessions.first() {
        add_session_files(&mut logs, latest, "LatestSession");
    }

    if !logs.values().any(|path| path.is_file()) {
        bail!(i18n::t("No Big Walk log files were found."));
    }
    add_installer_logs(&mut logs);
    let report = report_path(&output_directory.map_or_else(platform::crash_report_directory, Path::to_path_buf), "BigWalkVR");
    let mut archive = zip::ZipWriter::new(File::create(&report)?);
    for (name, path) in &logs {
        if path.is_file() {
            add_file(&mut archive, path, name)?;
        }
    }
    for (name, text) in [("WindowsCrashEvents.txt", platform::crash_events("Big Walk.exe")), ("WindowsGpuResets.txt", platform::gpu_reset_events())] {
        if let Some(text) = text {
            archive.start_file(name, options())?;
            archive.write_all(text.as_bytes())?;
        }
    }
    archive.finish()?;
    Ok(report)
}

// reports leave out memory dumps so they can be shared publicly
pub fn create_titanfall(game: &Path, output_directory: Option<&Path>) -> Result<PathBuf> {
    let profile = game.join("TF2VR");
    let mut files = Files::new();
    let sessions = sessions(&profile.join("crashes"));
    let session = newest_incident(&sessions);
    let mut captured_hash = None;
    if let Some(session) = session {
        add_session_files(&mut files, session, "Capture");
        if let Ok(text) = fs::read_to_string(session.join("session.json")) {
            captured_hash = serde_json::from_str::<TitanfallCaptureIdentity>(&text)?.files.remove("Titanfall2VR.dll");
        }
    }
    add_newest(&mut files, &profile.join("logs"), "nslog", ".txt", "Northstar");
    let data = profile.join("plugins").join("Titanfall2VR-data");
    for name in ["engine.txt", "events.txt", "runtime.txt", "frames.csv"] {
        let path = data.join(name);
        if path.is_file() {
            files.insert(format!("Titanfall2VR/{name}"), path);
        }
    }
    let latest = sessions.first();
    if let Some(latest) = latest {
        add_session_files(&mut files, latest, "LatestSession");
    }
    let launcher_log = profile.join("launcher.txt");
    if launcher_log.is_file() {
        files.insert("Launcher/launcher.txt".into(), launcher_log);
    }
    // the Steam Frame launcher's output, with its EA app and Proton errors
    for name in ["launch.log", "game_run.log", "ea_run.log"] {
        let path = profile.join("frame").join(name);
        if path.is_file() {
            files.insert(format!("Frame/{name}"), path);
        }
    }
    if files.is_empty() {
        bail!("No Titanfall 2 VR crash files were found.");
    }
    add_installer_logs(&mut files);

    let record = owned_files::read(game, "Titanfall2VR");
    let plugin = profile.join("plugins").join("Titanfall2VR.dll");
    let metadata = TitanfallCrashMetadata {
        generated_utc: crate::log::utc_now_round_trip(),
        installer_version: crate::VERSION.into(),
        mod_version: record.as_ref().map(|record| record.version.clone()),
        northstar_version: record.as_ref().and_then(|record| record.northstar_version.clone()),
        mod_sha256: plugin.is_file().then(|| repo::sha256_file(&plugin)).transpose()?,
        os_version: platform::os_version(),
        is64_bit_operating_system: true,
        capture_session: session.map(|session| file_name(session)),
        captured_mod_sha256: captured_hash,
        latest_session: latest.map(|latest| file_name(latest)),
    };

    let report = report_path(&output_directory.map_or_else(platform::crash_report_directory, Path::to_path_buf), "Titanfall2VR");
    let mut archive = zip::ZipWriter::new(File::create(&report)?);
    for (name, path) in &files {
        add_file(&mut archive, path, name)?;
    }
    archive.start_file("report.json", options())?;
    archive.write_all(serde_json::to_string(&metadata)?.as_bytes())?;
    archive.finish()?;
    Ok(report)
}

fn options() -> SimpleFileOptions {
    use chrono::{Datelike, Timelike};
    let now = chrono::Local::now();
    let modified = zip::DateTime::from_date_and_time(now.year() as u16, now.month() as u8, now.day() as u8, now.hour() as u8, now.minute() as u8, now.second() as u8).unwrap();
    SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).last_modified_time(modified)
}

fn add_installer_logs(files: &mut Files) {
    for path in [&*log::FILE_PATH, &*log::OLD_FILE_PATH] {
        if path.is_file() {
            files.insert(format!("Installer/{}", file_name(path)), path.clone());
        }
    }
}

fn report_path(directory: &Path, name: &str) -> PathBuf {
    directory.join(format!("{name}-CrashReport-{}.zip", chrono::Local::now().format("%Y%m%d-%H%M%S")))
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap().to_string_lossy().into_owned()
}

fn modified(path: &Path) -> std::time::SystemTime {
    fs::metadata(path).and_then(|metadata| metadata.modified()).unwrap_or(std::time::UNIX_EPOCH)
}

fn subdirectories(directory: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(directory) else { return Vec::new() };
    entries.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).collect()
}

// crash monitor sessions, newest first by their timestamp names
fn sessions(directory: &Path) -> Vec<PathBuf> {
    let mut sessions = subdirectories(directory);
    sessions.sort_by_key(|session| std::cmp::Reverse(file_name(session)));
    sessions
}

fn has_incident(session: &Path) -> bool {
    session.join("incident.txt").is_file()
}

fn newest_incident(sessions: &[PathBuf]) -> Option<&PathBuf> {
    sessions.iter().find(|session| has_incident(session))
}

fn add_session_files(files: &mut Files, session: &Path, entry_directory: &str) {
    for file in walk(session) {
        if SESSION_FILES.contains(&file_name(&file).as_str()) {
            let relative = file.strip_prefix(session).unwrap().to_string_lossy().replace('\\', "/");
            files.insert(format!("{entry_directory}/{relative}"), file);
        }
    }
}

fn walk(directory: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(directory) else { return Vec::new() };
    let mut files = Vec::new();
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.is_dir() { files.extend(walk(&path)) } else { files.push(path) }
    }
    files
}

fn add_newest(files: &mut Files, directory: &Path, prefix: &str, extension: &str, entry_directory: &str) {
    let Ok(entries) = fs::read_dir(directory) else { return };
    let newest = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && file_name(path).to_lowercase().starts_with(prefix) && file_name(path).to_lowercase().ends_with(extension))
        .max_by_key(|path| modified(path));
    if let Some(file) = newest {
        files.insert(format!("{entry_directory}/{}", file_name(&file)), file);
    }
}

fn add_file<W: Write + io::Seek>(archive: &mut zip::ZipWriter<W>, path: &Path, name: &str) -> Result<()> {
    archive.start_file(name, options())?;
    // std opens files shared for read, write and delete, so a running game's logs open too
    io::copy(&mut File::open(path)?, archive)?;
    Ok(())
}
