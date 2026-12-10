use crate::i18n;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use anyhow::{Context, Result, anyhow, bail};

use crate::fs_util::{self, canonical, has_file, normalize, resolve_inside};
use crate::log;
use crate::manifest::{ManifestMod, ReleaseInfo};
use crate::packages::{InstallRecord, extract_entry, is_directory_entry, owned_files};
use crate::platform;
use crate::repo::Package;
use crate::settings::Settings;

pub const INSTALLER_ID: &str = "Titanfall2VR";
pub const NORTHSTAR_VERSION: &str = "1.31.13";
pub const NORTHSTAR_URL: &str = "https://github.com/R2Northstar/Northstar/releases/download/v1.31.13/Northstar.release.v1.31.13.zip";
pub const NORTHSTAR_SHA256: &str = "e622b96e7609912060a61ba3eed382eeafd6cc7b62c105ea609a36bc36e75322";
pub const NORTHSTAR_SIZE: i64 = 107146100;
pub const LAUNCHER_NAME: &str = "Titanfall2VRLauncher.exe";
pub const PROFILE_NAME: &str = "TF2VR";
pub const STEAM_APP_ID: &str = "1237970";
pub const EXE_NAME: &str = "Titanfall2.exe";

const CAMPAIGN_FILES: [&str; 2] = ["profile.cfg", "savegames/savegame.sav"];
// building game assets takes most of the install, extracting files the rest
const ASSET_SHARE: f64 = 0.8;
// mods drop these beside the game to replace DirectX, which takes Present away from VR rendering
const DIRECTX_REPLACEMENTS: [&str; 2] = ["dxgi.dll", "d3d11.dll"];

#[cfg(windows)]
#[derive(serde::Deserialize)]
struct LaunchSettings {
    arguments: Vec<String>,
    #[serde(rename = "vrArguments")]
    vr_arguments: Vec<String>,
}

#[derive(PartialEq, Debug)]
pub enum CampaignSaveStatus {
    Missing,
    Incomplete,
    Available,
}

pub fn game_path(settings: &Settings) -> Option<PathBuf> {
    let path = settings.titanfall2_path.as_deref()?;
    has_file(Some(path), EXE_NAME).then(|| PathBuf::from(path))
}

pub fn record(game: Option<&Path>) -> Option<InstallRecord> {
    owned_files::read(game?, INSTALLER_ID)
}

pub fn is_installed(game: Option<&Path>) -> bool {
    let Some(game) = game else { return false };
    let profile = game.join(PROFILE_NAME);
    record(Some(game)).is_some()
        && game.join(LAUNCHER_NAME).is_file()
        && profile.join("Northstar.dll").is_file()
        && profile.join("plugins").join("Titanfall2VR.dll").is_file()
        && ["xr_probe.exe", "crash_monitor.exe", "launch.json"].iter().all(|name| profile.join("tools").join(name).is_file())
}

pub fn installed_version(game: Option<&Path>) -> Option<String> {
    is_installed(game).then(|| record(game).unwrap().version)
}

pub fn detect_game_path(settings: &mut Settings) {
    if let Some(path) = platform::find_titanfall2() {
        set_game_path(settings, &path).unwrap();
    }
}

pub fn set_game_path(settings: &mut Settings, path: &str) -> Result<()> {
    if !has_file(Some(path), EXE_NAME) {
        bail!("{}", i18n::pick("That folder doesn't contain {EXE_NAME}", "该文件夹中没有 {EXE_NAME}").replace("{EXE_NAME}", EXE_NAME));
    }
    settings.titanfall2_path = Some(canonical(path));
    settings.save();
    Ok(())
}

// any other version updates, which also moves PCVR installs of Steam Frame builds back to the PCVR release
pub fn can_update(game: Option<&Path>, release: &ManifestMod, channel: Option<&str>) -> bool {
    if !is_installed(game) {
        return false;
    }
    let record = record(game).unwrap();
    !record.custom && (record.channel.as_deref() != channel || release.version != record.version || !record.northstar_version.as_deref().unwrap_or("").eq_ignore_ascii_case(NORTHSTAR_VERSION))
}

pub fn install(game: &Path, northstar: &Package, package: &Package, channel: Option<&str>, progress: &dyn Fn(f64), custom: bool) -> Result<String> {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let work = std::env::temp_dir().join(format!("Titanfall2VR-install-{nanos}"));
    log::write(format!("titanfall install into {} channel={} custom={custom} previous={} work={}", game.display(), channel.unwrap_or("stable"), record(Some(game)).map_or("none".into(), |record| record.version), work.display()));
    let result = install_into(game, northstar, package, channel, &work, progress, custom);
    if work.exists() {
        fs::remove_dir_all(&work)?;
    }
    let version = result?;
    log::write(format!("titanfall install done, version {version}"));
    Ok(version)
}

enum Source {
    Northstar(usize),
    Mod(usize),
    Asset(PathBuf),
}

fn entry_index<R: Read + std::io::Seek>(archive: &mut zip::ZipArchive<R>, name: &str) -> Option<usize> {
    archive.index_for_name(name)
}

fn install_into(game: &Path, northstar_package: &Package, mod_package: &Package, channel: Option<&str>, work: &Path, progress: &dyn Fn(f64), custom: bool) -> Result<String> {
    let previous = record(Some(game));
    let mut northstar = northstar_package.open_zip()?;
    let mut package = mod_package.open_zip()?;

    let launcher = entry_index(&mut northstar, "NorthstarLauncher.exe").ok_or_else(|| anyhow!("Northstar package is missing NorthstarLauncher.exe"))?;
    const SOURCE_PREFIX: &str = "R2Northstar/";
    let mut profile_entries = Vec::new();
    for index in 0..northstar.len() {
        let name = northstar.by_index_raw(index)?.name().to_string();
        if !is_directory_entry(&name) && name.starts_with(SOURCE_PREFIX) {
            profile_entries.push((index, name));
        }
    }
    if !profile_entries.iter().any(|(_, name)| name == "R2Northstar/Northstar.dll") {
        bail!("Northstar package is missing R2Northstar/Northstar.dll");
    }

    let required = |archive: &mut zip::ZipArchive<_>, name: &str, label: &str| entry_index(archive, name).ok_or_else(|| anyhow!("{label} package is missing {name}"));
    let plugin = required(&mut package, "Titanfall2VR.dll", "Titanfall 2 VR")?;
    let probe = required(&mut package, "xr_probe.exe", "Titanfall 2 VR")?;
    let monitor = required(&mut package, "crash_monitor.exe", "VR")?;
    // packages before steam playtime support lack it
    let steam_api = entry_index(&mut package, "steam_api64.dll");
    let launch = required(&mut package, "launch.json", "Titanfall 2 VR")?;
    let release_entry = required(&mut package, "release.json", "Titanfall 2 VR")?;
    let patcher = required(&mut package, platform::ASSET_PATCHER_NAME, "Titanfall 2 VR")?;
    let mut release_json = String::new();
    package.by_index(release_entry)?.read_to_string(&mut release_json)?;
    let release: ReleaseInfo = serde_json::from_str(&release_json).context("invalid release.json")?;
    log::write(format!("package release {}", release.version));

    // before anything in the game folder changes
    let assets = build_game_assets(game, &mut package, patcher, work, &|built| progress(ASSET_SHARE * built))?;

    let size = |archive: &mut zip::ZipArchive<_>, index: usize| -> Result<u64> { Ok(archive.by_index_raw(index)?.size()) };
    let mut files: Vec<(u64, Source, String)> = vec![(size(&mut northstar, launcher)?, Source::Northstar(launcher), LAUNCHER_NAME.into())];
    for (index, name) in &profile_entries {
        files.push((size(&mut northstar, *index)?, Source::Northstar(*index), format!("{PROFILE_NAME}/{}", &name[SOURCE_PREFIX.len()..])));
    }
    files.push((size(&mut package, plugin)?, Source::Mod(plugin), format!("{PROFILE_NAME}/plugins/Titanfall2VR.dll")));
    files.push((size(&mut package, probe)?, Source::Mod(probe), format!("{PROFILE_NAME}/tools/xr_probe.exe")));
    files.push((size(&mut package, monitor)?, Source::Mod(monitor), format!("{PROFILE_NAME}/tools/crash_monitor.exe")));
    if let Some(steam_api) = steam_api {
        files.push((size(&mut package, steam_api)?, Source::Mod(steam_api), format!("{PROFILE_NAME}/tools/steam_api64.dll")));
    }
    files.push((size(&mut package, launch)?, Source::Mod(launch), format!("{PROFILE_NAME}/tools/launch.json")));
    for index in 0..package.len() {
        let name = package.by_index_raw(index)?.name().to_string();
        if !is_directory_entry(&name) && is_profile_entry(&name) {
            files.push((size(&mut package, index)?, Source::Mod(index), format!("{PROFILE_NAME}/{name}")));
        }
    }
    for file in walk_files(&assets)? {
        let relative = file.strip_prefix(&assets).unwrap().to_string_lossy().replace('\\', "/");
        files.push((fs::metadata(&file)?.len(), Source::Asset(file), format!("{PROFILE_NAME}/{relative}")));
    }

    log::write(format!("writing {} files", files.len()));
    let total: u64 = files.iter().map(|(size, _, _)| size).sum::<u64>().max(1);
    let mut done = 0u64;
    let mut written = Vec::new();
    for (size, source, relative) in files {
        let destination = destination(game, &relative, &mut written)?;
        match source {
            Source::Northstar(index) => extract_entry(&mut northstar, index, &destination)?,
            Source::Mod(index) => extract_entry(&mut package, index, &destination)?,
            Source::Asset(file) => {
                fs::create_dir_all(destination.parent().unwrap())?;
                // patched assets can be read only, so the old file goes first
                if destination.exists() {
                    fs::remove_file(&destination)?;
                }
                fs::copy(file, &destination)?;
            }
        }
        // the frame launcher's scripts run each other
        if relative.ends_with(".sh") {
            platform::mark_executable(&destination)?;
        }
        done += size;
        progress(ASSET_SHARE + (1.0 - ASSET_SHARE) * done as f64 / total as f64);
    }

    log::write("removing stale files");
    if let Some(previous) = previous {
        fs_util::remove_stale_files(game, &previous.files, &written)?;
    }
    log::write("writing install record");
    owned_files::write(
        game,
        &InstallRecord {
            id: INSTALLER_ID.into(),
            version: release.version.clone(),
            northstar_version: Some(NORTHSTAR_VERSION.into()),
            runtime: Some("Northstar".into()),
            channel: channel.map(Into::into),
            custom,
            files: fs_util::distinct_ignore_case(written),
        },
    )?;
    Ok(release.version)
}

fn walk_files(directory: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    if !directory.exists() {
        return Ok(files);
    }
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.is_dir() { files.extend(walk_files(&path)?) } else { files.push(path) }
    }
    Ok(files)
}

// game derived files ship as patches, the patcher builds them from the installed game and writes them only once every file verifies
fn build_game_assets(game: &Path, package: &mut zip::ZipArchive<BufReader<File>>, patcher: usize, work: &Path, built: &dyn Fn(f64)) -> Result<PathBuf> {
    let mut extract = vec![patcher];
    for index in 0..package.len() {
        let name = package.by_index_raw(index)?.name().to_string();
        if !is_directory_entry(&name) && name.starts_with("patches/") {
            extract.push(index);
        }
    }
    for index in extract {
        let name = package.by_index_raw(index)?.name().to_string();
        extract_entry(package, index, &resolve_inside(work, &name)?)?;
    }
    let assets = work.join("assets");
    let patcher_path = work.join(platform::ASSET_PATCHER_NAME);
    platform::mark_executable(&patcher_path)?;
    let mut command = Command::new(&patcher_path);
    command.arg("apply").arg(game).arg(work.join("patches")).arg(&assets).stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null());
    platform::hide_console(&mut command);
    log::write(format!("asset patcher: {:?}", command));
    let mut process = command.spawn()?;
    let mut stderr = process.stderr.take().unwrap();
    let error_reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    // "progress <read bytes> <total bytes>" lines
    for line in BufReader::new(process.stdout.take().unwrap()).lines() {
        let line = line?;
        let parts: Vec<&str> = line.split(' ').collect();
        if parts[0] == "progress" && parts.len() == 3 {
            built(parts[1].parse::<f64>()? / parts[2].parse::<f64>()?);
        } else {
            log::write(format!("asset patcher: {line}"));
        }
    }
    let status = process.wait()?;
    let error = error_reader.join().unwrap();
    log::write(format!("asset patcher exit {}: {}", status.code().unwrap_or(-1), error.trim()));
    if !status.success() {
        bail!("Couldn't build the mod's game assets: {}", error.trim());
    }
    Ok(assets)
}

fn is_profile_entry(path: &str) -> bool {
    path.starts_with("mods/") || path.starts_with("licenses/") || path == "LICENSE.txt" || path == "THIRD_PARTY_NOTICES.md" || (platform::INSTALLS_FRAME_LAUNCHER && path.starts_with("frame/"))
}

// the cleared path for a package file
fn destination(game: &Path, relative: &str, written: &mut Vec<String>) -> Result<PathBuf> {
    let normalized = normalize(relative);
    let destination = resolve_inside(game, &normalized)?;
    log::write(format!("write {normalized}"));
    written.push(normalized);
    Ok(destination)
}

// mod 1.0.4 and later, Controlled folder access blocks the launcher from Documents
pub fn save_directory(local_app_data: &Path) -> PathBuf {
    local_app_data.join("Respawn").join("Titanfall2_VR")
}

pub fn northstar_cache(local_app_data: &Path) -> PathBuf {
    local_app_data.join("BigWalkVRInstaller").join("Northstar")
}

pub fn campaign_save_status(directory: &Path) -> CampaignSaveStatus {
    let count = CAMPAIGN_FILES.iter().filter(|name| directory.join("profile").join(name).is_file()).count();
    match count {
        0 => CampaignSaveStatus::Missing,
        count if count == CAMPAIGN_FILES.len() => CampaignSaveStatus::Available,
        _ => CampaignSaveStatus::Incomplete,
    }
}

// addons load from the profile, so they go with it
pub fn uninstall(game: &Path) -> Result<()> {
    for id in owned_files::ids(game) {
        owned_files::remove(game, &id)?;
    }
    Ok(())
}

// addon packages mirror the TF2VR profile layout
pub fn install_addon(game: &Path, addon: &ManifestMod, package: &Package) -> Result<()> {
    let previous = owned_files::read(game, &addon.id);
    let mut written = Vec::new();
    let mut archive = package.open_zip()?;
    for index in 0..archive.len() {
        let name = archive.by_index_raw(index)?.name().to_string();
        if is_directory_entry(&name) {
            continue;
        }
        let relative = format!("{PROFILE_NAME}/{name}");
        let destination = destination(game, &relative, &mut written)?;
        extract_entry(&mut archive, index, &destination)?;
        if relative.ends_with(".sh") {
            platform::mark_executable(&destination)?;
        }
    }
    if let Some(previous) = previous {
        fs_util::remove_stale_files(game, &previous.files, &written)?;
    }
    owned_files::write(game, &InstallRecord { id: addon.id.clone(), version: addon.version.clone(), runtime: Some("Northstar".into()), files: fs_util::distinct_ignore_case(written), ..Default::default() })
}

pub fn uninstall_addon(game: &Path, id: &str) -> Result<()> {
    owned_files::remove(game, id)
}

// the EA app installs under Program Files, where only admins can write
pub fn can_write_game_folder(game: &Path) -> Result<bool> {
    let probe = game.join(".tf2vr-write-test");
    match fs::write(&probe, "") {
        Ok(()) => {
            fs::remove_file(probe)?;
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => Ok(false),
        Err(error) => Err(error.into()),
    }
}

// so installs, launches, and the game's own logs work without admin
pub fn grant_game_folder_access(game: &Path) -> Result<()> {
    platform::grant_folder_access(game)?;
    if !can_write_game_folder(game)? {
        bail!("{} is still read only after unlocking it.", game.display());
    }
    Ok(())
}

// environment for the game's VR processes, stale overrides from development stay out
#[cfg(windows)]
pub fn vr_command(game: &Path, executable: &Path) -> Command {
    let mut command = Command::new(executable);
    command.current_dir(game);
    for (key, _) in std::env::vars_os() {
        let key = key.to_string_lossy();
        if key.to_uppercase().starts_with("TF2VR_") || ["VR_PATHREG_OVERRIDE", "VR_CONFIG_PATH", "VR_LOG_PATH", "XR_RUNTIME_JSON"].contains(&key.as_ref()) {
            command.env_remove(key.as_ref());
        }
    }
    command.env("TF2VR_OPENXR", "1");
    command
}

// the crash monitor and the arguments the mod reads
#[cfg(windows)]
pub fn launch_arguments(game: &Path) -> Result<String> {
    let settings: LaunchSettings = serde_json::from_str(&fs::read_to_string(game.join(PROFILE_NAME).join("tools").join("launch.json"))?).context("invalid launch.json")?;
    // the mod replaces these dimensions before the engine initializes
    let arguments: Vec<String> = settings.arguments.iter().chain(&settings.vr_arguments).map(|argument| argument.replace("{profile}", PROFILE_NAME).replace("{width}", "1280").replace("{height}", "720").replace("{sound}", "1")).collect();
    Ok(format!("\"{}\" \"{}\" {}", game.join(PROFILE_NAME).display(), game.join(LAUNCHER_NAME).display(), arguments.join(" ")))
}

// returns the crash monitor, which exits early if the game fails to start
pub fn play(game: &Path) -> Result<Child> {
    let profile = game.join(PROFILE_NAME);
    let mut log = File::create(profile.join("launcher.txt"))?;
    writeln!(log, "utc={}", crate::log::utc_now_round_trip())?;
    writeln!(log, "installer_version={}", crate::VERSION)?;
    writeln!(log, "windows={} process_64bit=True", platform::os_version())?;
    for relative in [LAUNCHER_NAME.to_string(), format!("{PROFILE_NAME}/Northstar.dll"), format!("{PROFILE_NAME}/plugins/Titanfall2VR.dll"), format!("{PROFILE_NAME}/tools/crash_monitor.exe")] {
        let file = game.join(normalize(&relative));
        match fs::metadata(&file) {
            Ok(metadata) => writeln!(log, "binary={relative} exists=True bytes={}", metadata.len())?,
            Err(_) => writeln!(log, "binary={relative} exists=False")?,
        }
    }
    let result = (|| -> Result<Child> {
        let replacements: Vec<String> = DIRECTX_REPLACEMENTS
            .iter()
            .flat_map(|name| [game.join(name), game.join("bin").join("x64_retail").join(name)])
            .filter(|path| path.is_file())
            .map(|path| path.display().to_string())
            .collect();
        if !replacements.is_empty() {
            bail!("Another mod replaced DirectX files, which breaks VR rendering. Remove these files and launch again:\n{}", replacements.join("\n"));
        }
        platform::launch_titanfall2(game)
    })();
    match result {
        Ok(monitor) => {
            writeln!(log, "monitor_started pid={}", monitor.id())?;
            Ok(monitor)
        }
        Err(error) => {
            writeln!(log, "launch_error=Exception message={error}")?;
            if let Some(code) = error.downcast_ref::<std::io::Error>().and_then(|error| error.raw_os_error()) {
                writeln!(log, "win32_error={code}")?;
            }
            Err(error)
        }
    }
}

// steam installs the EA app and links the account on first launch
pub fn launch_from_steam() -> Result<()> {
    Command::new(platform::steam_exe_path().ok_or_else(|| anyhow!("Steam isn't installed"))?).arg("-applaunch").arg(STEAM_APP_ID).spawn()?;
    Ok(())
}
