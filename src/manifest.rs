use crate::i18n;
use anyhow::{Context, Result, bail};
use chrono::NaiveDate;
use serde::Deserialize;

use crate::version::is_newer;

// manifest-v4.json, v4 adds the Steam Frame installer, Titanfall 2 VR packages since v3 ship game derived files as patches
#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Manifest {
    pub schema_version: i32,
    // Windows exe, Steam Frame linux-arm64 binary, installerWindows stays on the 2.1.0 zip for 2.0.10 and 2.0.11
    pub installer: Option<ReleaseInfo>,
    pub installer_linux: Option<ReleaseInfo>,
    pub bepinex: Option<ReleaseInfo>,
    pub titanfall2vr: Option<ManifestMod>,
    // the Steam Frame's own Titanfall 2 VR releases, PCVR stays on titanfall2vr
    pub titanfall2vr_frame: Option<ManifestMod>,
    // third party packages unpacked into the TF2VR profile, each release reviewed before listing
    pub titanfall2addons: Option<Vec<ManifestMod>>,
    pub mods: Option<Vec<ManifestMod>>,
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct ReleaseInfo {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: i64,
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct ManifestMod {
    pub id: String,
    pub name: String,
    pub author: String,
    pub version: String,
    pub description: String,
    pub url: String,
    pub sha256: String,
    pub size: i64,
    // the game's main mod, shown as its own setup step
    pub core: bool,
    // optional source page linked from the mod card
    pub repository: String,
    // optional release channels, a channel shows only while newer than stable
    pub channels: Option<Vec<ModChannel>>,
    // files kept if they already exist, user calibration and configs
    pub preserve: Vec<String>,
    // files with {{GAMEDIR}} / {{GAMEDIR_JSON}} placeholders filled in on install
    pub tokenize: Vec<String>,
    // newest first, covers every channel, missing for mods published without notes
    pub changes: Option<Vec<ChangelogEntry>>,
    // optional announcements, shown with changes in the news tab
    pub news: Option<Vec<NewsPost>>,
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct ModChannel {
    pub id: String,
    pub description: String,
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: i64,
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct ChangelogEntry {
    pub version: String,
    pub date: String,
    pub notes: String,
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct NewsPost {
    pub date: String,
    pub title: String,
    pub notes: String,
}

pub struct ChangelogItem {
    pub version: String,
    pub date: String,
    pub notes: String,
    pub is_installed: bool,
    // newer than the installed version
    pub is_new: bool,
}

#[derive(Clone)]
pub struct NewsItem {
    pub title: String,
    pub notes: String,
    pub published: NaiveDate,
    // from changes, announcements are false
    pub is_update: bool,
    pub is_installed: bool,
    // unread when the feed was fetched, stays highlighted while the tab is open
    pub is_unread: bool,
}

impl NewsItem {
    pub fn date(&self) -> String {
        format_date(self.published)
    }

    // read state is stored by key
    pub fn key(&self) -> String {
        format!("{} {}", self.published.format("%Y-%m-%d"), self.title)
    }
}

pub fn format_date(date: NaiveDate) -> String {
    if i18n::is_chinese() {
        date.format("%Y年%m月%d日").to_string()
    } else {
        date.format("%b %-d, %Y").to_string()
    }
}

fn parse_date(date: &str) -> NaiveDate {
    NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap()
}

impl Manifest {
    // unknown fields are ignored, the required lists must be there and every date must parse
    pub fn parse(json: &str) -> Result<Manifest> {
        let manifest: Manifest = serde_json::from_str(json).context("invalid manifest json")?;
        if manifest.schema_version != 4 || manifest.bepinex.is_none() || manifest.mods.is_none() || manifest.titanfall2addons.is_none() {
            bail!("invalid manifest schema");
        }
        let packages = manifest.mods().iter().chain(manifest.titanfall2addons()).chain(&manifest.titanfall2vr).chain(&manifest.titanfall2vr_frame);
        for package in packages {
            let dates = package.changes.iter().flatten().map(|change| &change.date).chain(package.news.iter().flatten().map(|post| &post.date));
            for date in dates {
                NaiveDate::parse_from_str(date, "%Y-%m-%d").with_context(|| format!("invalid date {date} in {}", package.id))?;
            }
        }
        if manifest.mods().iter().filter(|package| package.core).count() != 1 {
            bail!("invalid manifest schema");
        }
        Ok(manifest)
    }

    pub fn mods(&self) -> &[ManifestMod] {
        self.mods.as_deref().unwrap()
    }

    pub fn titanfall2addons(&self) -> &[ManifestMod] {
        self.titanfall2addons.as_deref().unwrap()
    }

    pub fn titanfall2_package(&self, frame: bool) -> Option<&ManifestMod> {
        if frame { self.titanfall2vr_frame.as_ref() } else { self.titanfall2vr.as_ref() }
    }
}

impl ModChannel {
    pub fn title(&self) -> String {
        let mut chars = self.id.chars();
        chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
    }
}

impl ManifestMod {
    pub fn display_name(&self) -> &str {
        if self.name.is_empty() { &self.id } else { &self.name }
    }

    pub fn has_changes(&self) -> bool {
        self.changes.is_some()
    }

    pub fn changelog(&self, installed: Option<&str>) -> Vec<ChangelogItem> {
        self.changes
            .iter()
            .flatten()
            .map(|change| ChangelogItem {
                version: change.version.clone(),
                date: format_date(parse_date(&change.date)),
                notes: i18n::change_notes(&change.version, &change.notes).to_string(),
                is_installed: installed == Some(change.version.as_str()),
                is_new: installed.is_some_and(|installed| is_newer(&change.version, installed)),
            })
            .collect()
    }

    // announcements before changes on the same day, newest first
    pub fn news(&self, installed: Option<&str>) -> Vec<NewsItem> {
        let posts = self.news.iter().flatten().map(|post| NewsItem {
            title: i18n::news_title(&post.title).to_string(),
            notes: i18n::news_notes(&post.title, &post.notes).to_string(),
            published: parse_date(&post.date),
            is_update: false,
            is_installed: false,
            is_unread: false,
        });
        let changes = self.changes.iter().flatten().map(|change| NewsItem {
            title: format!("{}{}", i18n::pick("Update v", "更新 v"), change.version),
            notes: i18n::change_notes(&change.version, &change.notes).to_string(),
            published: parse_date(&change.date),
            is_update: true,
            is_installed: installed == Some(change.version.as_str()),
            is_unread: false,
        });
        let mut items: Vec<NewsItem> = posts.chain(changes).collect();
        items.sort_by(|a, b| b.published.cmp(&a.published));
        items
    }

    pub fn available_channels(&self) -> Vec<ModChannel> {
        self.channels.iter().flatten().filter(|channel| is_newer(&channel.version, &self.version)).cloned().collect()
    }

    pub fn find_channel(&self, id: Option<&str>) -> Option<ModChannel> {
        let id = id?;
        self.available_channels().into_iter().find(|channel| channel.id == id)
    }

    // None is stable
    pub fn select_release(&self, channel: Option<&ModChannel>) -> ManifestMod {
        let Some(channel) = channel else { return self.clone() };
        ManifestMod {
            version: channel.version.clone(),
            url: channel.url.clone(),
            sha256: channel.sha256.clone(),
            size: channel.size,
            core: false,
            channels: None,
            changes: None,
            news: None,
            ..self.clone()
        }
    }
}

// null channel is stable
pub fn version_label(version: &str, channel: Option<&str>) -> String {
    match channel {
        Some(channel) => format!("v{version} {channel}"),
        None => format!("v{version}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"{
        "schemaVersion": 4,
        "installer": { "version": "9.0.0", "url": "setup.exe", "sha256": "a" },
        "installerLinux": { "version": "9.0.0", "url": "linux", "sha256": "c" },
        "bepinex": { "version": "6", "url": "b.zip", "sha256": "d" },
        "mods": [{
            "id": "BigWalkVR", "version": "1.1.0", "core": true,
            "channels": [
                { "id": "beta", "description": "unstable", "version": "1.2.0", "url": "beta.zip", "sha256": "abc", "size": 11 },
                { "id": "stale", "version": "1.0.0" },
                { "id": "multiplayer", "version": "1.2.0-mp.1", "url": "mp.zip" }
            ],
            "changes": [
                { "version": "1.2.0", "date": "2026-10-09", "notes": "- snap turn\n- fixed drift" },
                { "version": "1.1.0", "date": "2026-10-01", "notes": "first" }
            ],
            "news": [{ "date": "2026-10-09", "title": "Beta testers", "notes": "try it" }]
        }],
        "titanfall2vr": { "id": "Titanfall2VR", "version": "1.0.0" },
        "titanfall2vrFrame": { "id": "Titanfall2VR", "version": "1.0.39" },
        "titanfall2addons": [{ "id": "Addon", "version": "1.0.0", "repository": "https://example.com/addon" }],
        "unknown": 1
    }"#;

    #[test]
    fn reads_channels_and_packages() {
        let manifest = Manifest::parse(MANIFEST).unwrap();
        let package = &manifest.mods()[0];
        let channels: Vec<String> = package.available_channels().into_iter().map(|channel| channel.id).collect();
        assert_eq!(channels, ["beta", "multiplayer"]);
        let beta = package.find_channel(Some("beta")).unwrap();
        assert_eq!((beta.description.as_str(), beta.sha256.as_str(), beta.size, beta.title().as_str()), ("unstable", "abc", 11, "Beta"));
        let release = package.select_release(package.find_channel(Some("multiplayer")).as_ref());
        assert_eq!((release.version.as_str(), release.url.as_str(), release.id.as_str()), ("1.2.0-mp.1", "mp.zip", "BigWalkVR"));
        assert!(package.find_channel(None).is_none() && package.find_channel(Some("stale")).is_none());
        assert!(manifest.titanfall2vr.as_ref().unwrap().available_channels().is_empty());
        assert_eq!(manifest.titanfall2_package(false).unwrap().version, "1.0.0");
        assert_eq!(manifest.titanfall2_package(true).unwrap().version, "1.0.39");
        assert_eq!(manifest.titanfall2addons()[0].repository, "https://example.com/addon");
    }

    #[test]
    fn reads_changelog_and_news() {
        let manifest = Manifest::parse(MANIFEST).unwrap();
        let package = &manifest.mods()[0];
        let items = package.changelog(Some("1.1.0"));
        assert_eq!((items[0].notes.as_str(), items[0].date.as_str()), ("- snap turn\n- fixed drift", "Oct 9, 2026"));
        assert!(items[0].is_new && !items[0].is_installed && !items[1].is_new && items[1].is_installed);
        assert!(package.changelog(None).iter().all(|item| !item.is_new && !item.is_installed));
        let news = package.news(Some("1.1.0"));
        let titles: Vec<&str> = news.iter().map(|item| item.title.as_str()).collect();
        assert_eq!(titles, ["Beta testers", "Update v1.2.0", "Update v1.1.0"]);
        assert_eq!(news[0].key(), "2026-10-09 Beta testers");
        assert!(news[2].is_installed && news[1].is_update && !news[0].is_update);
    }

    #[test]
    fn rejects_bad_manifests() {
        assert!(Manifest::parse(r#"{"schemaVersion": 3}"#).is_err());
        assert!(Manifest::parse(&MANIFEST.replace("2026-10-01", "Oct 1")).is_err());
    }
}
