use crate::i18n;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Result, bail};

use crate::bepinex::{self, LoaderMigration};
use crate::fs_util::{canonical, has_file};
use crate::manifest::ManifestMod;
use crate::packages::{InstallRecord, bepinex_packages};
use crate::platform;
use crate::repo::Package;
use crate::settings::Settings;
use crate::texture_streaming::{self, TextureStreamingResult};

pub const APP_ID: &str = "1478500";
pub const EXE_NAME: &str = "Big Walk.exe";
pub const DATA_DIR: &str = "Big Walk_Data";
pub const PROCESS_NAME: &str = "Big Walk";
pub const CORE_MOD_ID: &str = "BigWalkVR";
const VR_MARKER_FILE_NAME: &str = "bigwalkvr-launch-vr";

pub fn game_path(settings: &Settings) -> Option<PathBuf> {
    let path = settings.big_walk_path.as_deref()?;
    has_file(Some(path), EXE_NAME).then(|| PathBuf::from(path))
}

pub fn installed_version(settings: &Settings) -> Option<String> {
    bepinex_packages::read_record(&game_path(settings)?, CORE_MOD_ID).map(|record| record.version)
}

pub fn detect_game_path(settings: &mut Settings) {
    if let Some(path) = platform::find_steam_game("Big Walk", EXE_NAME) {
        set_game_path(settings, &path).unwrap();
    }
}

pub fn set_game_path(settings: &mut Settings, path: &str) -> Result<()> {
    if !has_file(Some(path), EXE_NAME) {
        bail!("{}", i18n::pick("That folder doesn't contain {EXE_NAME}", "该文件夹中没有 {EXE_NAME}").replace("{EXE_NAME}", EXE_NAME));
    }
    settings.big_walk_path = Some(canonical(path));
    settings.save();
    Ok(())
}

pub fn install_mod(game: &Path, package_info: &ManifestMod, package: &Package, channel: Option<&str>) -> Result<()> {
    bepinex_packages::install(game, package_info, package, channel)
}

pub fn needs_texture_patch(game: Option<&Path>) -> bool {
    game.is_some_and(texture_streaming::needs_patch)
}

pub fn patch_textures(game: &Path) -> Result<TextureStreamingResult> {
    texture_streaming::apply(game)
}

// returns true when Steam needs to verify the game files
pub fn uninstall_mod(game: &Path, id: &str) -> Result<bool> {
    bepinex_packages::uninstall(game, id)?;
    Ok(id == CORE_MOD_ID && texture_streaming::remove(game)?)
}

pub fn install_loader(game: &Path, package: &Package) -> Result<LoaderMigration> {
    bepinex::extract(game, package)
}

// returns true when Steam needs to verify the game files
pub fn restore_vanilla(game: &Path) -> Result<bool> {
    let records: Vec<InstallRecord> = bepinex_packages::read_records(game);
    for record in records {
        bepinex_packages::uninstall(game, &record.id)?;
    }
    bepinex::remove(game)?;
    texture_streaming::remove(game)
}

pub fn is_running() -> bool {
    platform::find_process(PROCESS_NAME).is_some()
}

pub fn launch_non_vr(game: &Path) -> Result<()> {
    let _ = fs::remove_file(game.join(VR_MARKER_FILE_NAME));
    launch(game, &["-bigwalkvr-non-vr"])
}

pub fn launch_vr(game: &Path) -> Result<()> {
    fs::write(game.join(VR_MARKER_FILE_NAME), "")?;
    launch(game, &["-bigwalkvr-vr", "-force-d3d11"])
}

// steam has to own the launch so the game gets its app context
fn launch(game: &Path, arguments: &[&str]) -> Result<()> {
    match platform::steam_exe_path() {
        Some(steam) => Command::new(steam).arg("-applaunch").arg(APP_ID).args(arguments).spawn()?,
        None => Command::new(game.join(EXE_NAME)).args(arguments).current_dir(game).spawn()?,
    };
    Ok(())
}
