use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const MANIFEST_URL: &str = "https://raw.githubusercontent.com/CircuitLord/CircuitLordVRModInstaller/main/manifest-v4.json";

// field names match the settings.json earlier installers wrote
#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(rename_all = "PascalCase", default)]
pub struct Settings {
    pub game_path: Option<String>,
    pub big_walk_path: Option<String>,
    pub titanfall2_path: Option<String>,
    // selected channel ids, None is stable
    pub big_walk_channel: Option<String>,
    pub titanfall2_channel: Option<String>,
    pub titanfall2_ea_signed_in: bool,
    pub addons_acknowledged: bool,
    // news keys already shown, None until the first feed loads
    pub big_walk_seen_news: Option<Vec<String>>,
    pub titanfall2_seen_news: Option<Vec<String>>,
    // 界面语言 zh_CN / en，None 跟随系统
    pub language: Option<String>,
}

fn file_path() -> PathBuf {
    crate::platform::app_data().join("BigWalkVRInstaller").join("settings.json")
}

impl Settings {
    // a broken file starts from defaults, the error is shown in the logs
    pub fn load() -> (Settings, Option<String>) {
        let path = file_path();
        let Ok(text) = fs::read_to_string(&path) else { return (Settings::default(), None) };
        match serde_json::from_str::<Settings>(&text) {
            Ok(mut settings) => {
                if settings.big_walk_path.as_deref().unwrap_or("").is_empty() {
                    settings.big_walk_path = settings.game_path.clone();
                }
                (settings, None)
            }
            Err(error) => (Settings::default(), Some(error.to_string())),
        }
    }

    pub fn save(&self) {
        let path = file_path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, serde_json::to_string(self).unwrap()).unwrap();
    }
}
