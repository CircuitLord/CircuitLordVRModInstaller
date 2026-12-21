use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use futures_channel::oneshot;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::custom_mods::{self, CustomMod};
use crate::fs_util::{canonical, normalize};
use crate::launch_watcher::{GameStartupWatcher, LaunchPhase};
use crate::manifest::{ManifestMod, ModChannel, NewsItem, ReleaseInfo, version_label};
use crate::packages::{bepinex_packages, owned_files};
use crate::repo::{self, Package};
use crate::settings::{MANIFEST_URL, Settings};
use crate::texture_streaming::TextureStreamingResult;
use crate::titanfall::CampaignSaveStatus;
use crate::version::is_newer;
use crate::{
    ChangelogRow, CustomCard, GameCard, LogRow, MainWindow, MenuRow, ModRow, NewsRow, NoteLine, StepCard, Theme, Tip, VERSION, bepinex, bigwalk, crash_report, log, platform, titanfall,
};

const REPO_URL: &str = "https://github.com/CircuitLord/CircuitLordVRModInstaller";
const DISCORD_URL: &str = "https://discord.gg/MTKwud2cCP";
const SUPPORT_URL: &str = "https://ko-fi.com/circuitlord";
const VERIFY_GAME_FILES: &str = "Verify Big Walk's game files in Steam before playing.";
// downloads fill the first half of the bar by size, installing the rest
const TITANFALL_DOWNLOAD_SHARE: f64 = 0.5;
// Steam may start or update first
const CUSTOM_LAUNCH_TIMEOUT: Duration = Duration::from_secs(60);
const TAB_SETUP: i32 = 0;
const TAB_NEWS: i32 = 1;
const TAB_ADDONS: i32 = 2;
const TAB_LOGS: i32 = 3;

#[derive(Clone, Copy, PartialEq)]
enum Game {
    None,
    BigWalk,
    Titanfall,
    // the mod in custom_id
    Custom,
}

// a mod from a ZIP by its id, installed, released or both
struct CustomEntry {
    id: String,
    installed: Option<CustomMod>,
    release: Option<ManifestMod>,
}

impl CustomEntry {
    fn name(&self) -> String {
        match (&self.installed, &self.release) {
            (Some(installed), _) => installed.info.name.clone(),
            (None, release) => release.as_ref().unwrap().display_name().to_string(),
        }
    }

    fn is_custom(&self) -> bool {
        self.installed.as_ref().is_some_and(|installed| installed.custom)
    }

    // test builds also move to the release of their own version
    fn update(&self) -> Option<&ManifestMod> {
        let installed = self.installed.as_ref()?;
        self.release.as_ref().filter(|release| is_newer(&release.version, &installed.info.version) || (installed.custom && release.version == installed.info.version))
    }

    fn card(&self) -> CustomCard {
        let version = self.installed.as_ref().map(|installed| installed.info.version.clone());
        let has_game = self.installed.as_ref().is_none_or(CustomMod::has_game);
        CustomCard { id: self.id.clone().into(), name: self.name().into(), custom: self.is_custom(), card: game_card(has_game, version, self.update().map(|release| format!("v{} released", release.version))) }
    }
}

// a manifest mod with its install state, remote is the selected channel's release
#[derive(Clone)]
struct ModEntry {
    available: ManifestMod,
    remote: ManifestMod,
    // None is stable
    channel: Option<ModChannel>,
    installed_version: Option<String>,
    installed_channel: Option<String>,
    busy: bool,
    progress: f64,
    busy_text: String,
}

impl ModEntry {
    fn new(available: &ManifestMod, channel: Option<ModChannel>) -> ModEntry {
        ModEntry {
            remote: available.select_release(channel.as_ref()),
            available: available.clone(),
            channel,
            installed_version: None,
            installed_channel: None,
            busy: false,
            progress: 0.0,
            busy_text: String::new(),
        }
    }

    fn id(&self) -> &str {
        &self.remote.id
    }

    fn name(&self) -> String {
        self.remote.display_name().to_string()
    }

    fn channel_id(&self) -> Option<&str> {
        self.channel.as_ref().map(|channel| channel.id.as_str())
    }

    fn is_installed(&self) -> bool {
        self.installed_version.is_some()
    }

    fn channel_mismatch(&self) -> bool {
        self.is_installed() && self.installed_channel.as_deref() != self.channel_id()
    }

    fn can_update(&self) -> bool {
        self.is_installed() && (self.channel_mismatch() || is_newer(&self.remote.version, self.installed_version.as_deref().unwrap()))
    }

    fn is_current(&self) -> bool {
        self.is_installed() && !self.can_update()
    }

    fn state(&self) -> i32 {
        if !self.is_installed() { 0 } else if self.can_update() { 1 } else { 2 }
    }

    fn subtitle(&self) -> String {
        let author = if self.remote.author.is_empty() { "unknown" } else { &self.remote.author };
        let version = match &self.installed_version {
            None => "Not installed".to_string(),
            Some(installed) if self.can_update() => format!("v{installed} → v{}", self.remote.version),
            Some(installed) => format!("v{installed}"),
        };
        let size = if self.remote.size > 0 { format!("  •  {}", format_size(self.remote.size)) } else { String::new() };
        format!("{author}  •  {version}{size}")
    }

    fn detail(&self) -> String {
        match &self.installed_version {
            Some(installed) => format!("Installed {}", version_label(installed, self.installed_channel.as_deref())),
            None => version_label(&self.remote.version, self.channel_id()),
        }
    }

    fn update_label(&self) -> String {
        if self.channel_mismatch() { format!("Switch to {} v{}", self.channel_id().unwrap_or("stable"), self.remote.version) } else { format!("Update to v{}", self.remote.version) }
    }

    fn action_label(&self) -> String {
        if self.can_update() {
            self.update_label()
        } else if let Some(channel) = &self.channel {
            format!("Install {} v{}", channel.id, self.remote.version)
        } else {
            format!("Install v{}", self.remote.version)
        }
    }

    fn row(&self) -> ModRow {
        ModRow {
            id: self.id().into(),
            name: self.name().into(),
            channel_tag: self.channel_id().map(str::to_uppercase).unwrap_or_default().into(),
            subtitle: self.subtitle().into(),
            description: self.remote.description.clone().into(),
            detail: self.detail().into(),
            has_changes: self.available.has_changes(),
            has_repository: !self.remote.repository.is_empty(),
            show_uninstall: self.is_installed(),
            state: self.state(),
            action_label: self.action_label().into(),
            show_channels: !self.available.available_channels().is_empty(),
            busy: self.busy,
            busy_text: self.busy_text.clone().into(),
            progress: self.progress as f32,
            show_update: !self.busy && self.can_update(),
            update_label: self.update_label().into(),
            done: false,
        }
    }
}

fn format_size(bytes: i64) -> String {
    if bytes >= 1024 * 1024 {
        let megabytes = format!("{:.1}", bytes as f64 / 1024.0 / 1024.0);
        format!("{} MB", megabytes.trim_end_matches(".0"))
    } else {
        format!("{} KB", (bytes / 1024).max(1))
    }
}

#[derive(Clone)]
enum MenuAction {
    // None is stable
    Channel(Option<ModChannel>),
    InstallZip,
}

#[derive(Clone, Copy)]
enum MenuOwner {
    BigWalk,
    Titanfall { custom: bool },
    Custom,
}

struct State {
    settings: Settings,
    game: Game,
    self_update: Option<ReleaseInfo>,
    bepinex_source: Option<ReleaseInfo>,
    mods: Vec<ModEntry>,
    addons: Vec<ModEntry>,
    titanfall_available: Option<ManifestMod>,
    titanfall_channel: Option<ModChannel>,
    titanfall_release: Option<ManifestMod>,
    custom_id: String,
    custom_releases: Vec<ManifestMod>,
    big_walk_news: Vec<NewsItem>,
    titanfall_news: Vec<NewsItem>,
    // a refresh in flight is shared, two at once would both fill the mod lists
    fetching: bool,
    fetch_waiters: Vec<oneshot::Sender<()>>,
    bepinex_busy: bool,
    titanfall_busy: bool,
    // a launch changes no files, so the app may close during it and leave the launch running
    titanfall_launching: bool,
    self_updating: bool,
    watcher: Option<GameStartupWatcher>,
    tab: i32,
    confirm: Option<oneshot::Sender<bool>>,
    menu: Vec<(MenuAction, bool)>,
    menu_owner: MenuOwner,
    // mod id the changelog's update action installs, None for Titanfall 2 VR
    changelog_update: Option<String>,
    titanfall_progress: Option<(f64, String)>,
}

pub struct App {
    ui: slint::Weak<MainWindow>,
    state: RefCell<State>,
    logs: Rc<VecModel<LogRow>>,
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

fn app() -> Rc<App> {
    APP.with(|cell| cell.borrow().clone().unwrap())
}

// installs, launches and the installer's own update keep the dashboard overlay running off the dashboard
#[cfg(target_os = "linux")]
pub fn is_busy() -> bool {
    let app = app();
    let state = app.state.borrow();
    (state.titanfall_busy && !state.titanfall_launching) || state.bepinex_busy || state.self_updating || state.mods.iter().chain(&state.addons).any(|entry| entry.busy)
}

fn spawn(future: impl Future<Output = ()> + 'static) {
    slint::spawn_local(future).unwrap();
}

// runs work on its own thread and resumes on the ui thread with the result
async fn background<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = sender.send(work());
    });
    receiver.await.unwrap()
}

async fn sleep(duration: Duration) {
    let (sender, receiver) = oneshot::channel();
    slint::Timer::single_shot(duration, move || {
        let _ = sender.send(());
    });
    receiver.await.unwrap();
}

// runs an update on the ui thread from any thread
fn post(update: impl FnOnce(&App) + Send + 'static) {
    slint::invoke_from_event_loop(move || update(&app())).unwrap();
}

fn percent(value: f64) -> String {
    format!("{:.0}", value * 100.0)
}

// a notes line as markdown with its http links clickable
fn line_markdown(line: &str) -> String {
    fn escape(text: &str) -> String {
        text.chars().flat_map(|c| if c.is_ascii_punctuation() { vec!['\\', c] } else { vec![c] }).collect()
    }
    let mut markdown = String::new();
    let mut rest = line;
    while let Some((start, end)) = find_url(rest) {
        markdown.push_str(&escape(&rest[..start]));
        let url = &rest[start..end];
        markdown.push_str(&format!("[{}](<{}>)", escape(url), url));
        rest = &rest[end..];
    }
    markdown.push_str(&escape(rest));
    markdown
}

// trailing punctuation stays outside the link
fn find_url(text: &str) -> Option<(usize, usize)> {
    let start = text.find("https://").into_iter().chain(text.find("http://")).min()?;
    let tail = &text[start..];
    let mut end = tail.find(char::is_whitespace).unwrap_or(tail.len());
    while end > 0 && tail[..end].ends_with(['.', ',', '!', '?', ':', ';', ')', ']', '\'', '"']) {
        end -= 1;
    }
    let scheme = if tail.starts_with("https://") { 8 } else { 7 };
    if end <= scheme || tail[scheme..end].contains(['<', '>']) {
        return find_url(&text[start + scheme..]).map(|(a, b)| (a + start + scheme, b + start + scheme));
    }
    Some((start, start + end))
}

// one row per line, StyledText has no line height so only lines with links use it
fn note_lines(notes: &str) -> ModelRc<NoteLine> {
    model(
        notes
            .split('\n')
            .map(|line| {
                let line = line.trim_end_matches('\r');
                let has_link = find_url(line).is_some();
                let link = if has_link { slint::StyledText::from_markdown(&line_markdown(line)).unwrap() } else { slint::StyledText::default() };
                NoteLine { text: line.into(), link, has_link }
            })
            .collect(),
    )
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

pub fn run() {
    #[cfg(target_os = "linux")]
    crate::dashboard::install_platform();
    // skia's software surface renders ClearType text without holding a gpu context
    #[cfg(windows)]
    slint::BackendSelector::new().backend_name("winit".into()).renderer_name("skia-software".into()).select().unwrap();
    let ui = MainWindow::new().unwrap();
    let (settings, load_error) = Settings::load();
    let logs = Rc::new(VecModel::default());
    let instance = Rc::new(App {
        ui: ui.as_weak(),
        logs: logs.clone(),
        state: RefCell::new(State {
            settings,
            game: Game::None,
            self_update: None,
            bepinex_source: None,
            mods: Vec::new(),
            addons: Vec::new(),
            titanfall_available: None,
            titanfall_channel: None,
            titanfall_release: None,
            custom_id: String::new(),
            custom_releases: Vec::new(),
            big_walk_news: Vec::new(),
            titanfall_news: Vec::new(),
            fetching: false,
            fetch_waiters: Vec::new(),
            bepinex_busy: false,
            titanfall_busy: false,
            titanfall_launching: false,
            self_updating: false,
            watcher: None,
            tab: TAB_SETUP,
            confirm: None,
            menu: Vec::new(),
            menu_owner: MenuOwner::BigWalk,
            changelog_update: None,
            titanfall_progress: None,
        }),
    });
    APP.with(|cell| *cell.borrow_mut() = Some(instance.clone()));

    ui.global::<Theme>().set_font(if cfg!(windows) { "Segoe UI".into() } else { "Inter".into() });
    ui.global::<Theme>().set_mono_font(if cfg!(windows) { "Consolas".into() } else { "Inter".into() });
    // Inter's natural line height is shorter than Segoe UI's
    ui.global::<Theme>().set_notes_line_height(if cfg!(windows) { 1.14 } else { 1.26 });
    // the dashboard has no tooltips, window controls or file pickers
    ui.global::<Tip>().set_enabled(!platform::IN_DASHBOARD);
    ui.set_dashboard(platform::IN_DASHBOARD);
    ui.set_app_title(platform::APP_TITLE.into());
    ui.set_version_text(format!("v{VERSION}").into());
    ui.set_has_big_walk(platform::HAS_BIG_WALK);
    ui.set_titanfall_title(platform::TITANFALL2_TITLE.into());
    ui.set_tf_ea_visible(platform::EA_SIGN_IN_STEP);
    ui.set_logs(ModelRc::from(logs));
    connect(&ui);

    if let Some(error) = load_error {
        instance.status(&format!("Settings load failed, using defaults: {error}"), true);
    }
    spawn(async {
        let app = app();
        {
            let mut state = app.state.borrow_mut();
            if platform::HAS_BIG_WALK && bigwalk::game_path(&state.settings).is_none() {
                bigwalk::detect_game_path(&mut state.settings);
            }
            if titanfall::game_path(&state.settings).is_none() {
                titanfall::detect_game_path(&mut state.settings);
            }
        }
        app.update_game_cards();
        app.status("Choose a game to continue", false);
        // news hints on the game cards need the manifest
        app.refresh().await;
    });
    ui.run().unwrap();
    log::write("exit");
}

fn connect(ui: &MainWindow) {
    ui.on_minimize(|| app().ui().window().set_minimized(true));
    ui.on_close_window(|| slint::quit_event_loop().unwrap());
    ui.on_start_drag(start_drag);
    ui.on_escape(|| app().escape());
    ui.on_self_update(|| spawn(app().self_update()));
    ui.on_select_big_walk(|| spawn(app().open_game(Game::BigWalk)));
    ui.on_select_titanfall(|| spawn(app().open_game(Game::Titanfall)));
    ui.on_select_custom(|id| spawn(app().open_custom(id.to_string())));
    ui.on_import_zip(|| spawn(app().import_zip()));
    ui.on_support(|| {
        spawn(async {
            // let the confetti show before the browser takes focus
            sleep(Duration::from_millis(300)).await;
            app().open(|| platform::open_url(SUPPORT_URL));
        })
    });
    ui.on_uninstall_app(|| spawn(app().uninstall_app()));
    ui.on_back(|| app().show_game_selection());
    ui.on_refresh(|| {
        spawn(async {
            let app = app();
            app.status("Refreshing...", false);
            app.refresh().await;
        })
    });
    ui.on_launch(|| spawn(app().launch()));
    ui.on_launch_non_vr(|| spawn(app().launch_non_vr()));
    ui.on_tab_selected(|tab| app().select_tab(tab));
    ui.on_discord(|| app().open(|| platform::open_url(DISCORD_URL)));
    ui.on_github(|| app().open(|| platform::open_url(REPO_URL)));
    ui.on_mod_logs(|| app().open_mod_logs());
    ui.on_crash_report(|| spawn(app().create_crash_report()));
    ui.on_restore_vanilla(|| spawn(app().restore_vanilla()));
    ui.on_saves(|| app().show_titanfall_saves());
    ui.on_open_game_folder(|| app().open_game_folder());
    ui.on_change_game_folder(|| spawn(app().change_game_path()));
    ui.on_install_bepinex(|| {
        spawn(async {
            let app = app();
            if app.clone().install_bepinex().await {
                app.refresh().await;
            }
        })
    });
    ui.on_mod_install(|id| spawn(app().install_mod(id.to_string())));
    ui.on_mod_uninstall(|id| spawn(app().uninstall_mod(id.to_string())));
    ui.on_mod_channels(|id, x, y| app().big_walk_channels(&id, x, y));
    ui.on_mod_changelog(|id| app().mod_changelog(&id));
    ui.on_mod_repository(|id| app().mod_repository(&id));
    ui.on_tf_ea(|| spawn(app().titanfall_ea()));
    ui.on_tf_install(|| spawn(app().install_titanfall_package(None)));
    ui.on_tf_uninstall(|| spawn(app().titanfall_uninstall()));
    ui.on_tf_channels(|x, y| app().titanfall_channels(x, y));
    ui.on_custom_install(|| spawn(app().install_custom_action()));
    ui.on_custom_uninstall(|| spawn(app().uninstall_custom()));
    ui.on_custom_channels(|x, y| app().custom_channels(x, y));
    ui.on_link_clicked(|link| app().open(|| platform::open_url(&link)));
    ui.on_acknowledge_addons(|| {
        let app = app();
        {
            let mut state = app.state.borrow_mut();
            state.settings.addons_acknowledged = true;
            state.settings.save();
        }
        app.refresh_titanfall_state();
    });
    ui.on_launch_stop(|| app().launch_stop());
    ui.on_saves_close(|| app().ui().set_saves_visible(false));
    ui.on_saves_open_folder(|| app().open_titanfall_saves());
    ui.on_changelog_close(|| app().ui().set_changelog_visible(false));
    ui.on_changelog_update(|| app().changelog_update());
    ui.on_confirm_result(|result| app().close_confirm(result));
    ui.on_menu_selected(|index| app().menu_selected(index as usize));
    ui.on_menu_dismissed(|| app().ui().set_menu_visible(false));
}

#[cfg(windows)]
fn start_drag() {
    use slint::winit_030::WinitWindowAccessor;
    app().ui().window().with_winit_window(|window| {
        let _ = window.drag_window();
    });
}

#[cfg(not(windows))]
fn start_drag() {}

impl App {
    fn ui(&self) -> MainWindow {
        self.ui.upgrade().unwrap()
    }

    fn game_path(&self, game: Game) -> Option<PathBuf> {
        let state = self.state.borrow();
        match game {
            Game::BigWalk => bigwalk::game_path(&state.settings),
            Game::Titanfall => titanfall::game_path(&state.settings),
            Game::Custom => custom_mods::read(&custom_mods::store(), &state.custom_id).filter(CustomMod::has_game).map(|installed| installed.game),
            Game::None => None,
        }
    }

    fn big_walk_path(&self) -> Option<PathBuf> {
        self.game_path(Game::BigWalk)
    }

    fn titanfall_path(&self) -> Option<PathBuf> {
        self.game_path(Game::Titanfall)
    }

    fn selected(&self) -> Game {
        self.state.borrow().game
    }

    // errors open the logs tab so they're never hidden
    fn status(&self, text: &str, error: bool) {
        log::write(format!("{}{text}", if error { "error: " } else { "" }));
        if error {
            self.select_tab(TAB_LOGS);
        }
        self.logs.push(LogRow { time: chrono::Local::now().format("%H:%M:%S").to_string().into(), message: text.into(), error });
    }

    fn status_error(&self, text: &str, error: &anyhow::Error) {
        log::error(text, error);
        self.status(&format!("{text}: {error:#}"), true);
    }

    fn open(&self, action: impl FnOnce() -> Result<()>) {
        if let Err(error) = action() {
            self.status_error("Couldn't open that", &error);
        }
    }

    fn news(&self, game: Game) -> Vec<NewsItem> {
        let state = self.state.borrow();
        match game {
            Game::BigWalk => state.big_walk_news.clone(),
            Game::Titanfall => state.titanfall_news.clone(),
            Game::Custom | Game::None => Vec::new(),
        }
    }

    fn seen_news(&self, game: Game) -> Vec<String> {
        let state = self.state.borrow();
        let seen = if game == Game::BigWalk { &state.settings.big_walk_seen_news } else { &state.settings.titanfall2_seen_news };
        seen.clone().unwrap_or_default()
    }

    fn unread_news(&self, game: Game) -> Vec<NewsItem> {
        let seen = self.seen_news(game);
        self.news(game).into_iter().filter(|item| !seen.contains(&item.key())).collect()
    }

    fn update_game_cards(&self) {
        let ui = self.ui();
        if platform::HAS_BIG_WALK {
            let game = self.big_walk_path();
            let installed = bigwalk::installed_version(&self.state.borrow().settings);
            ui.set_big_walk_card(game_card(game.is_some(), installed, self.unread_news(Game::BigWalk).first().map(|item| item.title.clone())));
        } else {
            ui.set_big_walk_card(GameCard { status: "Not supported on Standalone".into(), ..Default::default() });
        }
        let game = self.titanfall_path();
        let installed = titanfall::installed_version(game.as_deref());
        ui.set_titanfall_card(game_card(game.is_some(), installed, self.unread_news(Game::Titanfall).first().map(|item| item.title.clone())));
        ui.set_custom_cards(model(self.custom_entries().iter().map(CustomEntry::card).collect()));
    }

    async fn open_game(self: Rc<Self>, game: Game) {
        let ui = self.ui();
        self.state.borrow_mut().game = game;
        ui.set_view(1);
        ui.set_game(match game {
            Game::BigWalk => 1,
            Game::Titanfall => 2,
            Game::Custom => 3,
            Game::None => unreachable!(),
        });
        self.select_tab(TAB_SETUP);
        ui.set_news_tab_visible(false);
        ui.set_addons_tab_visible(false);
        self.pulse_launch(false);
        let name = match game {
            Game::BigWalk => "Big Walk VR".to_string(),
            Game::Titanfall => platform::TITANFALL2_TITLE.to_string(),
            Game::Custom => self.custom_entry().name(),
            Game::None => unreachable!(),
        };
        ui.set_game_name(name.clone().into());
        ui.set_game_status("".into());
        // the page still holds the custom mod opened before
        if game == Game::Custom {
            self.refresh_custom_state();
        }
        self.status(&format!("Loading {name}..."), false);
        self.refresh().await;

        if game != Game::BigWalk {
            return;
        }
        if self.big_walk_path().is_some_and(|path| bepinex::is_melon_loader_installed(&path)) {
            self.status("Remove MelonLoader in step 2 to continue.", false);
            return;
        }
        let core = self.state.borrow().mods.iter().find(|entry| entry.available.core).cloned();
        if let Some(core) = core {
            if core.can_update() {
                self.status(&format!("An update to v{} is available", core.remote.version), false);
            } else if core.is_installed() {
                self.status("Everything is up to date", false);
            }
        }
    }

    fn show_game_selection(&self) {
        self.stop_watcher();
        let ui = self.ui();
        ui.set_launch_visible(false);
        self.state.borrow_mut().game = Game::None;
        ui.set_view(0);
        self.update_game_cards();
        self.status("Choose a game to continue", false);
    }

    async fn refresh(self: &Rc<Self>) {
        let waiter = {
            let mut state = self.state.borrow_mut();
            if state.fetching {
                let (sender, receiver) = oneshot::channel();
                state.fetch_waiters.push(sender);
                Some(receiver)
            } else {
                state.fetching = true;
                None
            }
        };
        match waiter {
            Some(receiver) => {
                let _ = receiver.await;
            }
            None => {
                let manifest = background(|| repo::fetch_manifest(MANIFEST_URL)).await;
                self.apply_manifest(manifest);
                let waiters = {
                    let mut state = self.state.borrow_mut();
                    state.fetching = false;
                    std::mem::take(&mut state.fetch_waiters)
                };
                for waiter in waiters {
                    let _ = waiter.send(());
                }
            }
        }
        self.refresh_selected_state();
    }

    fn refresh_selected_state(&self) {
        match self.selected() {
            Game::BigWalk => self.refresh_big_walk_state(),
            Game::Titanfall => self.refresh_titanfall_state(),
            Game::Custom => self.refresh_custom_state(),
            Game::None => {}
        }
        if self.selected() != Game::None {
            self.refresh_news_state();
        }
        self.update_game_cards();
    }

    fn refresh_news_state(&self) {
        let game = self.selected();
        let news = self.news(game);
        let unread = self.unread_news(game);
        let ui = self.ui();
        ui.set_news(model(news.iter().map(|item| NewsRow { title: item.title.clone().into(), notes: note_lines(&item.notes), date: item.date().into(), unread: item.is_unread, installed: item.is_installed }).collect()));
        ui.set_news_unread(unread.len() as i32);
        ui.set_news_teaser_visible(!unread.is_empty());
        ui.set_news_teaser_title(unread.first().map(|item| item.title.clone()).unwrap_or_default().into());
        ui.set_news_tab_visible(!news.is_empty());
        // a failed manifest refresh hides the tab while it may be open
        if news.is_empty() && self.state.borrow().tab == TAB_NEWS {
            self.select_tab(TAB_SETUP);
        }
    }

    fn apply_manifest(&self, manifest: Result<crate::manifest::Manifest>) {
        let mut state = self.state.borrow_mut();
        let mut previous = std::mem::take(&mut state.mods);
        previous.append(&mut state.addons);
        previous.retain(|entry| entry.busy);
        state.self_update = None;
        state.bepinex_source = None;
        state.titanfall_available = None;
        state.titanfall_channel = None;
        state.titanfall_release = None;
        state.big_walk_news = Vec::new();
        state.titanfall_news = Vec::new();
        let mut error = None;
        match manifest {
            Ok(manifest) => {
                let titanfall_package = manifest.titanfall2_package(platform::INSTALLS_FRAME_LAUNCHER).cloned();
                // channels removed from the manifest fall back to stable
                let mut settings_changed = false;
                if state.settings.big_walk_channel.is_some() && manifest.mods().iter().all(|package| package.find_channel(state.settings.big_walk_channel.as_deref()).is_none()) {
                    state.settings.big_walk_channel = None;
                    settings_changed = true;
                }
                if state.settings.titanfall2_channel.is_some() && titanfall_package.as_ref().and_then(|package| package.find_channel(state.settings.titanfall2_channel.as_deref())).is_none() {
                    state.settings.titanfall2_channel = None;
                    settings_changed = true;
                }
                let core = manifest.mods().iter().find(|package| package.core).unwrap();
                let big_walk_installed = bigwalk::installed_version(&state.settings);
                let titanfall_installed = titanfall::installed_version(titanfall::game_path(&state.settings).as_deref());
                let big_walk_news = load_news(core, big_walk_installed.as_deref(), &mut state.settings.big_walk_seen_news, &mut settings_changed);
                let titanfall_news = titanfall_package.as_ref().map(|package| load_news(package, titanfall_installed.as_deref(), &mut state.settings.titanfall2_seen_news, &mut settings_changed)).unwrap_or_default();
                state.big_walk_news = big_walk_news;
                state.titanfall_news = titanfall_news;
                if settings_changed {
                    state.settings.save();
                }

                let entry = |available: &ManifestMod, channel: Option<ModChannel>| previous.iter().find(|live| live.id() == available.id).cloned().unwrap_or_else(|| ModEntry::new(available, channel));
                let big_walk_channel = state.settings.big_walk_channel.clone();
                state.mods = manifest.mods().iter().map(|available| entry(available, available.find_channel(big_walk_channel.as_deref()))).collect();
                state.addons = manifest.titanfall2addons().iter().map(|available| entry(available, None)).collect();
                state.custom_releases = if platform::IN_DASHBOARD { Vec::new() } else { manifest.custom_mods.clone() };
                state.bepinex_source = manifest.bepinex.clone();
                state.titanfall_channel = titanfall_package.as_ref().and_then(|package| package.find_channel(state.settings.titanfall2_channel.as_deref()));
                state.titanfall_release = titanfall_package.as_ref().map(|package| package.select_release(state.titanfall_channel.as_ref()));
                state.titanfall_available = titanfall_package;
                state.self_update = platform::installer_release(&manifest).filter(|release| !release.url.is_empty() && is_newer(&release.version, VERSION)).cloned();
            }
            Err(failure) => error = Some(failure),
        }
        let ui = self.ui();
        ui.set_offline_notice(state.mods.is_empty());
        ui.set_self_update_visible(state.self_update.is_some());
        if let Some(update) = &state.self_update {
            ui.set_self_update_title(format!("Installer update available: v{}", update.version).into());
        }
        drop(state);
        self.update_mod_rows();
        if let Some(error) = error {
            log::error("manifest", &error);
            self.status(&format!("Couldn't load the download list from {MANIFEST_URL}:\n{}", repo::describe_error(&error)), true);
        }
    }

    // pushes the mod lists into the ui
    fn update_mod_rows(&self) {
        let state = self.state.borrow();
        let ui = self.ui();
        ui.set_mods(model(state.mods.iter().filter(|entry| !entry.available.core).map(ModEntry::row).collect()));
        ui.set_addons(model(state.addons.iter().map(ModEntry::row).collect()));
        drop(state);
        self.update_big_walk_mod_card();
    }

    fn update_big_walk_mod_card(&self) {
        let state = self.state.borrow();
        let ui = self.ui();
        let core = state.mods.iter().find(|entry| entry.available.core);
        ui.set_big_walk_mod_visible(core.is_some());
        if let Some(core) = core {
            let game = bigwalk::game_path(&state.settings);
            let loader_ready = game.as_deref().is_some_and(|game| bepinex::is_installed(game) && !bepinex::is_melon_loader_installed(game) && !bepinex::has_unknown_bootstrap(game));
            ui.set_big_walk_mod(ModRow { done: loader_ready && core.is_current(), ..core.row() });
        }
    }

    fn entry_mut<'a>(state: &'a mut State, id: &str) -> Option<&'a mut ModEntry> {
        state.mods.iter_mut().chain(state.addons.iter_mut()).find(|entry| entry.id() == id)
    }

    fn set_mod_progress(&self, id: &str, progress: f64, text: String) {
        if let Some(entry) = Self::entry_mut(&mut self.state.borrow_mut(), id) {
            entry.progress = progress;
            entry.busy_text = text;
        }
        self.update_mod_rows();
    }

    fn refresh_big_walk_state(&self) {
        {
            let mut state = self.state.borrow_mut();
            let game = bigwalk::game_path(&state.settings);
            for entry in &mut state.mods {
                let record = game.as_deref().and_then(|game| bepinex_packages::read_record(game, entry.id()));
                entry.installed_channel = record.as_ref().and_then(|record| record.channel.clone());
                entry.installed_version = record.map(|record| record.version);
            }
        }
        self.update_mod_rows();
        self.update_big_walk_setup_state();
    }

    fn update_big_walk_setup_state(&self) {
        let state = self.state.borrow();
        let ui = self.ui();
        let game = bigwalk::game_path(&state.settings);
        let has_game = game.is_some();
        let check = |test: fn(&Path) -> bool| game.as_deref().is_some_and(test);
        let bepinex = check(bepinex::is_installed);
        let melon_loader = check(bepinex::is_melon_loader_installed);
        let unknown_bootstrap = check(bepinex::has_unknown_bootstrap);
        let loader_ready = bepinex && !melon_loader && !unknown_bootstrap;

        ui.set_game_path_text(game.as_ref().map_or("Not found. Press Change and pick your Big Walk folder.".into(), |game| game.display().to_string()).into());
        ui.set_open_folder_enabled(has_game);
        ui.set_game_done(has_game);

        let bepinex_version = if bepinex { bepinex::installed_version(game.as_deref().unwrap()) } else { None };
        let text = if unknown_bootstrap {
            "version.dll is active but is not part of a complete MelonLoader install. Restore vanilla or remove it manually.".to_string()
        } else if melon_loader {
            "MelonLoader must be removed before Big Walk can launch.".to_string()
        } else if bepinex {
            format!("Ready{}", bepinex_version.map(|version| format!("  •  v{version}")).unwrap_or_default())
        } else {
            "The mod loader Big Walk VR depends on.".to_string()
        };
        ui.set_bepinex_text(text.into());
        ui.set_bepinex_label((if melon_loader { "Remove MelonLoader" } else if bepinex { "Reinstall" } else { "Install" }).into());
        ui.set_bepinex_enabled(has_game && state.bepinex_source.is_some() && !state.bepinex_busy && !unknown_bootstrap);
        ui.set_bepinex_done(loader_ready);

        let core = state.mods.iter().find(|entry| entry.available.core);
        let can_launch = has_game && loader_ready && core.is_some_and(ModEntry::is_installed);
        ui.set_launch_non_vr_enabled(can_launch);
        ui.set_launch_enabled(can_launch);
        ui.set_launch_non_vr_tooltip((if can_launch { "Play normally while seeing VR players' tracked movement" } else { "Finish steps 1-3 first" }).into());
        ui.set_launch_tooltip((if can_launch { "Launch Big Walk in VR, start your VR runtime first" } else { "Finish steps 1-3 first" }).into());
        ui.set_restore_enabled(has_game);
        ui.set_crash_report_enabled(has_game);
        ui.set_mods_ready(has_game && loader_ready);
        ui.set_back_enabled(true);
        ui.set_refresh_enabled(true);
        ui.set_game_status((if can_launch { "Ready to play" } else if has_game { "Setup required" } else { "Game not found" }).into());
        drop(state);
        self.update_big_walk_mod_card();
    }

    fn titanfall_can_update(&self) -> bool {
        let state = self.state.borrow();
        let game = titanfall::game_path(&state.settings);
        state.titanfall_release.as_ref().is_some_and(|release| titanfall::can_update(game.as_deref(), release, state.titanfall_channel.as_ref().map(|channel| channel.id.as_str())))
    }

    fn refresh_titanfall_state(&self) {
        let update = self.titanfall_can_update();
        let mut state = self.state.borrow_mut();
        let ui = self.ui();
        let game = titanfall::game_path(&state.settings);
        let has_game = game.is_some();
        let installed = titanfall::is_installed(game.as_deref());
        let record = titanfall::record(game.as_deref());
        let busy = state.titanfall_busy;

        ui.set_tf_path_text(
            match &game {
                Some(game) => game.display().to_string(),
                None if platform::IN_DASHBOARD => "Not found. Install Titanfall 2 from Steam, then press Refresh.".into(),
                None => "Not found. Press Change and pick your Titanfall 2 folder.".into(),
            }
            .into(),
        );
        ui.set_tf_open_enabled(has_game);
        ui.set_tf_game_done(has_game);
        let ea_app = game.as_deref().is_some_and(platform::has_ea_app);
        ui.set_tf_ea_done(ea_app && state.settings.titanfall2_ea_signed_in);
        ui.set_tf_ea_text((if ea_app { "Titanfall 2 requires you to be signed into the EA app to play." } else { "EA app not found. Launch Titanfall 2 once from Steam to install it and sign in, then press Refresh." }).into());
        ui.set_tf_ea_label((if ea_app { "Open EA app" } else { "Launch from Steam" }).into());
        ui.set_tf_ea_enabled(ea_app || has_game);

        let release = state.titanfall_release.clone();
        let channel = state.titanfall_channel.as_ref().map(|channel| channel.id.clone());
        let detail = match (&record, &release) {
            (Some(record), _) if installed => format!("Installed {}  •  Northstar v{}", version_label(&record.version, if record.custom { Some("custom") } else { record.channel.as_deref() }), record.northstar_version.as_deref().unwrap_or("")),
            (_, Some(release)) => format!("{}  •  Northstar v{}", version_label(&release.version, channel.as_deref()), titanfall::NORTHSTAR_VERSION),
            _ => "Download list unavailable".into(),
        };
        let channel_mismatch = installed && release.is_some() && record.as_ref().unwrap().channel != channel;
        let older = update && is_newer(&record.as_ref().unwrap().version, &release.as_ref().unwrap().version);
        let label = if channel_mismatch {
            format!("Switch to {} v{}", channel.as_deref().unwrap_or("stable"), release.as_ref().unwrap().version)
        } else if older {
            format!("Switch to v{}", release.as_ref().unwrap().version)
        } else if update {
            format!("Update to v{}", release.as_ref().unwrap().version)
        } else {
            format!("Install{}", release.as_ref().map(|release| format!(" v{}", release.version)).unwrap_or_default())
        };
        let progress = state.titanfall_progress.clone();
        ui.set_tf_card(StepCard {
            detail: detail.into(),
            channel_tag: if installed && record.as_ref().unwrap().custom { String::new() } else { channel.as_deref().map(str::to_uppercase).unwrap_or_default() }.into(),
            done: installed,
            state: if !installed { 0 } else if update { 1 } else { 2 },
            label: label.into(),
            action_enabled: has_game && release.is_some(),
            show_uninstall: installed,
            busy,
            show_progress: progress.is_some(),
            busy_text: progress.as_ref().map(|(_, text)| text.clone()).unwrap_or_default().into(),
            progress: progress.map_or(0.0, |(value, _)| value as f32),
        });

        for addon in &mut state.addons {
            addon.installed_version = game.as_deref().and_then(|game| owned_files::read(game, addon.id())).map(|record| record.version);
        }
        let has_addons = !state.addons.is_empty();
        ui.set_addons_tab_visible(has_addons);
        ui.set_addons_intro_visible(!state.settings.addons_acknowledged);
        ui.set_addons_ready(installed && !busy);
        ui.set_back_enabled(!busy);
        ui.set_refresh_enabled(!busy);
        ui.set_launch_enabled(installed && !busy);
        ui.set_crash_report_enabled(has_game);
        ui.set_saves_enabled(has_game && !busy);
        ui.set_launch_tooltip((if installed { "Launch Titanfall 2 VR" } else { "Install Titanfall 2 VR first" }).into());
        ui.set_game_status((if installed { if update { "Update available" } else { "Ready to play" } } else if has_game { "Setup required" } else { "Game not found" }).into());
        let tab = state.tab;
        drop(state);
        self.update_mod_rows();
        // a failed manifest refresh hides the tab while it may be open
        if !has_addons && tab == TAB_ADDONS {
            self.select_tab(TAB_SETUP);
        }
    }

    fn ready(&self) -> bool {
        if self.selected() == Game::Titanfall {
            if self.titanfall_path().is_none() {
                self.status("Pick your Titanfall 2 folder first", true);
                return false;
            }
            if platform::is_titanfall2_running() {
                self.status("Close Titanfall 2 before changing the installation", true);
                return false;
            }
            return true;
        }
        if self.big_walk_path().is_none() {
            self.status("Pick your Big Walk folder first", true);
            return false;
        }
        if bigwalk::is_running() {
            self.status("Close Big Walk before changing mods", true);
            return false;
        }
        true
    }

    async fn install_mod(self: Rc<Self>, id: String) {
        if !self.ready() {
            return;
        }
        // the selected game can change during the download
        let titanfall = self.selected() == Game::Titanfall;
        let game = self.game_path(self.selected()).unwrap();
        let Some(entry) = self.state.borrow().mods.iter().chain(&self.state.borrow().addons).find(|entry| entry.id() == id).cloned() else { return };
        {
            let mut state = self.state.borrow_mut();
            let live = Self::entry_mut(&mut state, &id).unwrap();
            live.busy = true;
            live.progress = 0.0;
            live.busy_text = "Downloading...".into();
        }
        self.update_mod_rows();

        let name = entry.name();
        let result: Result<()> = async {
            let (url, sha256) = (entry.remote.url.clone(), entry.remote.sha256.clone());
            let progress_id = id.clone();
            let package = background(move || {
                repo::download(&url, &sha256, &move |value| {
                    let id = progress_id.clone();
                    post(move |app| app.set_mod_progress(&id, value, format!("Downloading  {}%", percent(value))));
                })
            })
            .await?;
            self.set_mod_progress(&id, 1.0, "Installing...".into());
            let (remote, channel, install_game) = (entry.remote.clone(), entry.channel_id().map(String::from), game.clone());
            if titanfall {
                background(move || titanfall::install_addon(&install_game, &remote, &package)).await?;
            } else {
                background(move || bigwalk::install_mod(&install_game, &remote, &package, channel.as_deref())).await?;
            }
            if !titanfall && bigwalk::needs_texture_patch(Some(&game)) {
                self.set_mod_progress(&id, 1.0, "Optimizing textures...".into());
                let patch_game = game.clone();
                if self.report_texture_patch(background(move || bigwalk::patch_textures(&patch_game)).await?) {
                    return Ok(());
                }
            }
            self.status(&format!("{name} v{} installed", entry.remote.version), false);
            if !titanfall {
                self.pulse_launch(true);
            }
            Ok(())
        }
        .await;
        if let Err(error) = result {
            self.status_error(&format!("{name} install failed"), &error);
        }
        if let Some(live) = Self::entry_mut(&mut self.state.borrow_mut(), &id) {
            live.busy = false;
        }
        self.refresh_selected_state();
    }

    async fn uninstall_mod(self: Rc<Self>, id: String) {
        if !self.ready() {
            return;
        }
        let titanfall = self.selected() == Game::Titanfall;
        let game = self.game_path(self.selected()).unwrap();
        let Some(name) = self.state.borrow().mods.iter().chain(&self.state.borrow().addons).find(|entry| entry.id() == id).map(ModEntry::name) else { return };
        let removes = if titanfall { "Removes the addon's files." } else { "All mod files and configuration will be removed." };
        if !self.confirm(&format!("Uninstall {name}"), removes, "Uninstall", true, Some("Cancel")).await {
            return;
        }
        let result = if titanfall { titanfall::uninstall_addon(&game, &id).map(|_| false) } else { bigwalk::uninstall_mod(&game, &id) };
        match result {
            Ok(true) => {
                self.status(&format!("{name} removed. {VERIFY_GAME_FILES}"), false);
                self.refresh().await;
                self.show_verify_game_files().await;
                return;
            }
            Ok(false) => self.status(&format!("{name} removed"), false),
            Err(error) => self.status_error(&format!("{name} uninstall failed"), &error),
        }
        self.refresh().await;
    }

    async fn restore_vanilla(self: Rc<Self>) {
        if !self.ready() {
            return;
        }
        if !self.confirm("Restore vanilla Big Walk", "Permanently removes every installed mod, BepInEx, and MelonLoader.", "Restore vanilla", true, Some("Cancel")).await {
            return;
        }
        let game = self.big_walk_path().unwrap();
        let verify = match bigwalk::restore_vanilla(&game) {
            Ok(verify) => {
                self.status(&if verify { format!("Mods removed. {VERIFY_GAME_FILES}") } else { "Big Walk is back to vanilla".into() }, false);
                verify
            }
            Err(error) => {
                self.status_error("Restore failed", &error);
                false
            }
        };
        self.refresh().await;
        if verify {
            self.show_verify_game_files().await;
        }
    }

    async fn install_bepinex(self: Rc<Self>) -> bool {
        if !self.ready() {
            return false;
        }
        let game = self.big_walk_path().unwrap();
        if bepinex::is_melon_loader_installed(&game)
            && !self.confirm("Remove MelonLoader", "Installing BepInEx will permanently remove MelonLoader and everything in its Mods, Plugins, and UserLibs folders. BigWalkVR settings will be migrated. No backup will be created.", "Remove and install", true, Some("Cancel")).await
        {
            return false;
        }
        let source = self.state.borrow().bepinex_source.clone().unwrap();
        self.state.borrow_mut().bepinex_busy = true;
        let ui = self.ui();
        ui.set_bepinex_enabled(false);
        ui.set_bepinex_progress_visible(true);
        ui.set_bepinex_progress(0.0);
        ui.set_bepinex_progress_text("Downloading BepInEx...".into());
        self.status("Downloading BepInEx...", false);
        let result: Result<()> = async {
            let (url, sha256) = (source.url.clone(), source.sha256.clone());
            let package = background(move || {
                repo::download(&url, &sha256, &|value| {
                    post(move |app| {
                        let ui = app.ui();
                        ui.set_bepinex_progress(value as f32);
                        ui.set_bepinex_progress_text(format!("Downloading BepInEx  {}%", percent(value)).into());
                    })
                })
            })
            .await?;
            ui.set_bepinex_progress_text("Installing BepInEx...".into());
            ui.set_bepinex_progress(1.0);
            let install_game = game.clone();
            let migration = background(move || bigwalk::install_loader(&install_game, &package)).await?;
            self.status(&if migration.migrated { migration.details } else { format!("BepInEx v{} installed", source.version) }, false);
            Ok(())
        }
        .await;
        if let Err(error) = &result {
            self.status_error("BepInEx install failed", error);
        }
        self.state.borrow_mut().bepinex_busy = false;
        ui.set_bepinex_progress_visible(false);
        self.update_big_walk_setup_state();
        result.is_ok()
    }

    async fn install_titanfall_package(self: Rc<Self>, package_path: Option<PathBuf>) {
        if !self.ready() || (package_path.is_none() && self.state.borrow().titanfall_release.is_none()) {
            return;
        }
        self.set_titanfall_busy(true);
        if let Err(error) = self.clone().install_titanfall(package_path).await {
            self.status_error("Titanfall 2 VR install failed", &error);
        }
        self.set_titanfall_busy(false);
    }

    fn set_titanfall_busy(&self, busy: bool) {
        self.state.borrow_mut().titanfall_busy = busy;
        self.refresh_titanfall_state();
        self.update_game_cards();
    }

    fn set_titanfall_progress(&self, progress: Option<(f64, String)>) {
        self.state.borrow_mut().titanfall_progress = progress;
        self.refresh_titanfall_state();
    }

    async fn install_titanfall(self: Rc<Self>, package_path: Option<PathBuf>) -> Result<()> {
        self.set_titanfall_progress(Some((0.0, String::new())));
        let result = self.clone().install_titanfall_steps(package_path).await;
        self.set_titanfall_progress(None);
        result
    }

    async fn install_titanfall_steps(self: Rc<Self>, package_path: Option<PathBuf>) -> Result<()> {
        let game = self.titanfall_path().unwrap();
        self.ensure_folder_access(&game, "Titanfall 2 VR").await?;
        let (release, channel) = {
            let state = self.state.borrow();
            (state.titanfall_release.clone(), state.titanfall_channel.as_ref().map(|channel| channel.id.clone()))
        };
        let northstar_share = match (&package_path, &release) {
            (None, Some(release)) => TITANFALL_DOWNLOAD_SHARE * titanfall::NORTHSTAR_SIZE as f64 / (titanfall::NORTHSTAR_SIZE + release.size) as f64,
            _ => TITANFALL_DOWNLOAD_SHARE,
        };
        self.status("Downloading Northstar...", false);
        let cache = titanfall::northstar_cache(&platform::local_app_data());
        let northstar = background(move || {
            repo::cached_download(titanfall::NORTHSTAR_URL, titanfall::NORTHSTAR_SHA256, &cache, &move |value| post(move |app| app.set_titanfall_progress(Some((northstar_share * value, format!("Downloading Northstar  {}%", percent(value)))))))
        })
        .await?;

        let custom = package_path.is_some();
        let package = match package_path {
            Some(path) => {
                self.status("Reading ZIP...", false);
                Package::local(path)
            }
            None => {
                self.status("Downloading Titanfall 2 VR...", false);
                let release = release.clone().unwrap();
                background(move || {
                    repo::download(&release.url, &release.sha256, &move |value| post(move |app| app.set_titanfall_progress(Some((northstar_share + (TITANFALL_DOWNLOAD_SHARE - northstar_share) * value, format!("Downloading Titanfall 2 VR  {}%", percent(value)))))))
                })
                .await?
            }
        };

        self.status("Installing Titanfall 2 VR...", false);
        self.set_titanfall_progress(Some((TITANFALL_DOWNLOAD_SHARE, "Installing  0%".into())));
        let install_channel = if custom { None } else { channel };
        let version = background(move || {
            titanfall::install(&game, &northstar, &package, install_channel.as_deref(), &|value| post(move |app| app.set_titanfall_progress(Some((TITANFALL_DOWNLOAD_SHARE + (1.0 - TITANFALL_DOWNLOAD_SHARE) * value, format!("Installing  {}%", percent(value)))))), custom)
        })
        .await?;
        self.status(&format!("Titanfall 2 VR v{version} installed"), false);
        self.pulse_launch(true);
        Ok(())
    }

    // asks for admin once when the game is in a protected folder
    async fn ensure_folder_access(self: &Rc<Self>, game: &Path, name: &str) -> Result<()> {
        if platform::can_write_folder(game)? {
            return Ok(());
        }
        if !self.confirm("Allow access to the game folder", &format!("{name} needs to write to {}. Windows will ask for permission once.", game.display()), "Continue", false, Some("Cancel")).await {
            return Err(anyhow!("the game folder needs write access."));
        }
        self.status("Approve the Windows prompt to allow access to the game folder.", false);
        let game = game.to_path_buf();
        background(move || platform::unlock_folder(&game)).await
    }

    async fn titanfall_uninstall(self: Rc<Self>) {
        if !self.ready() {
            return;
        }
        if !self.confirm("Uninstall Titanfall 2 VR", "Removes the TF2VR profile, renamed launcher, and files owned by this installer.", "Uninstall", true, Some("Cancel")).await {
            return;
        }
        let result: Result<()> = async {
            let game = self.titanfall_path().unwrap();
            self.ensure_folder_access(&game, "Titanfall 2 VR").await?;
            titanfall::uninstall(&game)
        }
        .await;
        match result {
            Ok(()) => self.status("Titanfall 2 VR removed", false),
            Err(error) => self.status_error("Titanfall 2 VR uninstall failed", &error),
        }
        self.refresh_titanfall_state();
        self.update_game_cards();
    }

    async fn titanfall_ea(self: Rc<Self>) {
        let game = self.titanfall_path().unwrap();
        if !platform::has_ea_app(&game) {
            self.open(|| {
                titanfall::launch_from_steam()?;
                app().status("Launching Titanfall 2 from Steam. Sign in to EA when asked, close the game, then press Refresh.", false);
                Ok(())
            });
            return;
        }
        if let Err(error) = platform::open_ea_app(&game) {
            self.status_error("Couldn't open the EA app", &error);
            return;
        }
        if !self.confirm("Sign in to EA app", "Sign in and stay signed in so Titanfall 2 VR can start without asking in VR.", "I'm signed in", false, Some("Cancel")).await {
            return;
        }
        {
            let mut state = self.state.borrow_mut();
            state.settings.titanfall2_ea_signed_in = true;
            state.settings.save();
        }
        self.status("EA app sign in confirmed", false);
        self.refresh_titanfall_state();
    }

    // the Launch button glows while pulse is set and it is enabled
    fn pulse_launch(&self, pulse: bool) {
        self.ui().set_launch_pulse(pulse);
    }

    async fn launch_non_vr(self: Rc<Self>) {
        self.pulse_launch(false);
        if !self.patch_textures_before_launch().await {
            return;
        }
        let game = self.big_walk_path().unwrap();
        self.start_big_walk(bigwalk::launch_non_vr(&game), "Launching Big Walk in Non-VR mode", "");
    }

    async fn show_verify_game_files(self: &Rc<Self>) {
        self.confirm("Verify game files", "Big Walk VR unpacked the game's data. In Steam, right click Big Walk, then Properties > Installed Files > Verify integrity of game files before playing.", "OK", false, None).await;
    }

    // game updates and verification restore data.unity3d
    async fn patch_textures_before_launch(self: &Rc<Self>) -> bool {
        let game = self.big_walk_path().unwrap();
        if !bigwalk::needs_texture_patch(Some(&game)) {
            return true;
        }
        self.open_launch_modal("Optimizing textures...", "One time after a game update. This can take a minute.", false);
        let result = background(move || bigwalk::patch_textures(&game)).await;
        self.ui().set_launch_visible(false);
        match result {
            Ok(result) => {
                self.report_texture_patch(result);
                true
            }
            Err(error) => {
                self.status_error("Texture optimization failed", &error);
                false
            }
        }
    }

    // returns true when it reported a reason texture streaming is off
    fn report_texture_patch(&self, result: TextureStreamingResult) -> bool {
        match result {
            TextureStreamingResult::NotEnoughDisk => self.status("Texture streaming needs about 6 GB free on the Big Walk drive. It turns on at the next launch with enough space.", true),
            TextureStreamingResult::UnsupportedGameVersion => self.status("Texture streaming is off until Big Walk VR supports this game update.", false),
            _ => return false,
        }
        true
    }

    async fn launch(self: Rc<Self>) {
        self.pulse_launch(false);
        if self.selected() == Game::Custom {
            if let Err(error) = self.launch_custom().await {
                self.status_error("Launch failed", &error);
            }
            self.ui().set_launch_visible(false);
            return;
        }
        if self.selected() == Game::Titanfall {
            self.state.borrow_mut().titanfall_launching = true;
            self.set_titanfall_busy(true);
            if let Err(error) = self.clone().launch_titanfall().await {
                self.status_error("Launch failed", &error);
            }
            self.ui().set_launch_visible(false);
            self.state.borrow_mut().titanfall_launching = false;
            self.set_titanfall_busy(false);
            return;
        }
        if !self.patch_textures_before_launch().await {
            return;
        }
        let game = self.big_walk_path().unwrap();
        self.start_big_walk(bigwalk::launch_vr(&game), "Launching Big Walk in VR", "Make sure your VR runtime is running and your headset is connected.");
    }

    async fn launch_titanfall(self: Rc<Self>) -> Result<()> {
        let game = self.titanfall_path().unwrap();
        if !platform::EA_SIGN_IN_STEP && !platform::has_ea_app(&game) {
            titanfall::launch_from_steam()?;
            self.status("Titanfall 2 starts normally once to install the EA app. Sign in to EA, close the game, then press Launch in VR again.", false);
            return Ok(());
        }
        if !self.confirm_launch_permissions(platform::elevated_apps()?).await {
            return Ok(());
        }
        self.ensure_folder_access(&game, "Titanfall 2 VR").await?;
        self.open_launch_modal("Launching Titanfall 2 VR...", platform::TITANFALL2_LAUNCH_HINT, false);
        self.status(if platform::EA_SIGN_IN_STEP { "Checking headset resolution..." } else { "Starting the EA app. Sign in if it asks, then Titanfall 2 starts." }, false);
        let play_game = game.clone();
        let mut monitor = background(move || titanfall::play(&play_game)).await?;
        self.status("Starting Titanfall 2 VR...", false);
        while !background(platform::has_titanfall2_window).await {
            if monitor.try_wait()?.is_some() {
                return Err(anyhow!("Titanfall 2 didn't start. Create a crash report and share it on Discord."));
            }
            sleep(Duration::from_millis(500)).await;
        }
        self.status("Titanfall 2 VR is running", false);
        Ok(())
    }

    async fn confirm_launch_permissions(self: &Rc<Self>, elevated_apps: Vec<String>) -> bool {
        if elevated_apps.is_empty() {
            return true;
        }
        let list: Vec<String> = elevated_apps.iter().map(|app| format!("• {app}")).collect();
        let text = format!("{}\n\nVR may not start. Turn off \"Run this program as an administrator\" in Properties > Compatibility, then restart these apps.", list.join("\n"));
        self.confirm("Detected apps running as admin", &text, "Launch anyway", false, Some("Cancel")).await
    }

    fn start_big_walk(&self, launched: Result<()>, title: &str, description: &str) {
        match launched {
            Ok(()) => {
                self.status(title, false);
                self.show_launch_modal(&format!("{title}..."), description);
            }
            Err(error) => self.status_error("Launch failed", &error),
        }
    }

    fn open_launch_modal(&self, title: &str, description: &str, stoppable: bool) {
        let ui = self.ui();
        ui.set_launch_title(title.into());
        ui.set_launch_description(description.into());
        ui.set_gen_visible(false);
        ui.set_launch_stoppable(stoppable);
        ui.set_launch_visible(true);
    }

    fn show_launch_modal(&self, title: &str, description: &str) {
        self.stop_watcher();
        self.open_launch_modal(title, description, true);
        let game = self.big_walk_path().unwrap();
        let watcher = GameStartupWatcher::start(&game, |phase| post(move |_| spawn(app_launch_phase(phase))));
        self.state.borrow_mut().watcher = Some(watcher);
    }

    async fn on_launch_phase(self: Rc<Self>, phase: LaunchPhase) {
        // reports from a stopped watcher can still be queued
        if self.state.borrow().watcher.is_none() {
            return;
        }
        let ui = self.ui();
        match phase {
            LaunchPhase::Generating => {
                ui.set_gen_visible(true);
                ui.set_gen_done(false);
                ui.set_gen_title("Doing one-time setup for this game version".into());
                ui.set_gen_text("This can take a minute, please wait.".into());
                self.status("BepInEx is doing one-time setup for this game version", false);
            }
            LaunchPhase::GenerationDone => {
                ui.set_gen_done(true);
                ui.set_gen_title("Setup complete".into());
                ui.set_gen_text("".into());
                self.status("One-time setup finished", false);
            }
            LaunchPhase::Ready => {
                ui.set_launch_title("Big Walk is running".into());
                ui.set_launch_description("".into());
                self.status("Big Walk is running", false);
            }
            LaunchPhase::Exited => {
                self.close_launch_modal();
                self.status("Big Walk closed", false);
            }
            LaunchPhase::Crashed => {
                self.close_launch_modal();
                self.status("Big Walk may have crashed", true);
                self.prompt_crash_report("Big Walk may have crashed", None).await;
            }
        }
    }

    fn close_launch_modal(&self) {
        self.stop_watcher();
        self.ui().set_launch_visible(false);
    }

    fn stop_watcher(&self) {
        if let Some(watcher) = self.state.borrow_mut().watcher.take() {
            watcher.stop();
        }
    }

    fn launch_stop(&self) {
        if let Some(watcher) = &self.state.borrow().watcher {
            watcher.stop_game();
        }
        self.close_launch_modal();
        self.status("Stopping Big Walk", false);
    }

    fn big_walk_channels(&self, id: &str, right: f32, top: f32) {
        let state = self.state.borrow();
        let Some(entry) = state.mods.iter().find(|entry| entry.id() == id) else { return };
        let (available, current) = (entry.available.clone(), entry.channel_id().map(String::from));
        drop(state);
        self.show_channels(right, top, Some(&available), current.as_deref(), false, false, MenuOwner::BigWalk);
    }

    fn titanfall_channels(&self, right: f32, top: f32) {
        let custom = titanfall::record(self.titanfall_path().as_deref()).is_some_and(|record| record.custom);
        let state = self.state.borrow();
        let (available, current) = (state.titanfall_available.clone(), state.titanfall_channel.as_ref().map(|channel| channel.id.clone()));
        drop(state);
        self.show_channels(right, top, available.as_ref(), current.as_deref(), custom, !platform::IN_DASHBOARD, MenuOwner::Titanfall { custom });
    }

    // custom installs check no channel, the ZIP action needs a file picker
    #[allow(clippy::too_many_arguments)]
    fn show_channels(&self, right: f32, top: f32, available: Option<&ManifestMod>, current: Option<&str>, custom: bool, install_zip: bool, owner: MenuOwner) {
        let mut rows = Vec::new();
        let mut actions = Vec::new();
        if let Some(available) = available {
            let selected = !custom && current.is_none();
            rows.push(MenuRow { title: format!("Stable v{}", available.version).into(), detail: "Recommended".into(), checked: selected });
            actions.push((MenuAction::Channel(None), selected));
            for channel in available.available_channels() {
                let selected = !custom && current == Some(channel.id.as_str());
                rows.push(MenuRow { title: format!("{} v{}", channel.title(), channel.version).into(), detail: channel.description.clone().into(), checked: selected });
                actions.push((MenuAction::Channel(Some(channel)), selected));
            }
        }
        if install_zip {
            rows.push(MenuRow { title: "Install from ZIP…".into(), detail: "Choose a custom build".into(), checked: false });
            actions.push((MenuAction::InstallZip, false));
        }
        {
            let mut state = self.state.borrow_mut();
            state.menu = actions;
            state.menu_owner = owner;
        }
        let ui = self.ui();
        ui.set_menu_items(model(rows));
        ui.set_menu_right(right);
        ui.set_menu_top(top);
        ui.set_menu_visible(true);
    }

    fn menu_selected(&self, index: usize) {
        self.ui().set_menu_visible(false);
        let (action, selected, owner) = {
            let state = self.state.borrow();
            let (action, selected) = state.menu[index].clone();
            (action, selected, state.menu_owner)
        };
        match action {
            MenuAction::InstallZip if matches!(owner, MenuOwner::Custom) => spawn(app().import_zip()),
            MenuAction::InstallZip => spawn(app().install_titanfall_zip()),
            MenuAction::Channel(_) if selected => {}
            MenuAction::Channel(channel) if matches!(owner, MenuOwner::Custom) => {
                let release = self.custom_entry().release.unwrap().select_release(channel.as_ref());
                spawn(app().install_custom_release(release));
            }
            MenuAction::Channel(channel) => spawn(async move {
                let app = app();
                app.select_channel(channel, owner).await;
                if let MenuOwner::Titanfall { custom: true } = owner {
                    app.install_titanfall_package(None).await;
                }
            }),
        }
    }

    async fn select_channel(self: &Rc<Self>, channel: Option<ModChannel>, owner: MenuOwner) {
        {
            let mut state = self.state.borrow_mut();
            let id = channel.as_ref().map(|channel| channel.id.clone());
            match owner {
                MenuOwner::BigWalk => state.settings.big_walk_channel = id,
                MenuOwner::Titanfall { .. } => state.settings.titanfall2_channel = id,
                MenuOwner::Custom => unreachable!("custom mods install the picked release directly"),
            }
            state.settings.save();
        }
        self.status(&channel.map_or("Stable selected".into(), |channel| format!("{} selected", channel.title())), false);
        self.refresh().await;
    }

    async fn install_titanfall_zip(self: Rc<Self>) {
        if !self.ready() {
            return;
        }
        let Some(path) = self.pick_zip().await else { return };
        if !self.confirm("Install custom build", "Only install from sources you trust.\n\nSelect a release to replace this custom build.", "Install", false, Some("Cancel")).await {
            return;
        }
        self.install_titanfall_package(Some(path)).await;
    }

    fn custom_entries(&self) -> Vec<CustomEntry> {
        let mut installed = custom_mods::read_all(&custom_mods::store());
        let mut entries = Vec::new();
        for release in &self.state.borrow().custom_releases {
            let index = installed.iter().position(|installed| installed.info.id == release.id);
            entries.push(CustomEntry { id: release.id.clone(), installed: index.map(|index| installed.remove(index)), release: Some(release.clone()) });
        }
        entries.extend(installed.into_iter().map(|installed| CustomEntry { id: installed.info.id.clone(), installed: Some(installed), release: None }));
        entries
    }

    // the open custom mod
    fn custom_entry(&self) -> CustomEntry {
        let id = self.state.borrow().custom_id.clone();
        self.custom_entries().into_iter().find(|entry| entry.id == id).unwrap()
    }

    async fn open_custom(self: Rc<Self>, id: String) {
        self.state.borrow_mut().custom_id = id;
        self.open_game(Game::Custom).await;
    }

    fn refresh_custom_state(&self) {
        let id = self.state.borrow().custom_id.clone();
        let ui = self.ui();
        // an uninstalled mod without a release has no page
        let Some(entry) = self.custom_entries().into_iter().find(|entry| entry.id == id) else {
            self.show_game_selection();
            return;
        };
        let installed = entry.installed.as_ref();
        let has_game = installed.is_some_and(CustomMod::has_game);
        let intact = has_game && installed.unwrap().is_intact();
        let update = entry.update();
        ui.set_game_name(entry.name().into());
        let notes = installed.map(|installed| installed.notes.as_str()).unwrap_or_default();
        ui.set_custom_notes(if notes.is_empty() { ModelRc::default() } else { note_lines(notes) });
        ui.set_custom_installed(installed.is_some());
        ui.set_custom_has_game(has_game);
        let label = match (installed, update) {
            (None, _) => format!("Install v{}", entry.release.as_ref().unwrap().version),
            (Some(_), _) if !intact => "Reinstall".into(),
            (Some(_), Some(release)) if entry.is_custom() => format!("Switch to stable v{}", release.version),
            (Some(_), Some(release)) => format!("Update to v{}", release.version),
            (Some(_), None) => String::new(),
        };
        let detail = match installed {
            None => version_label(&entry.release.as_ref().unwrap().version, None),
            Some(installed) if !has_game => format!("Game not found. Use Change game folder and pick the one with {}.", installed.info.game_exe),
            Some(installed) if !intact => format!("v{} is missing files. A game update or antivirus may have removed them.", installed.info.version),
            Some(installed) => format!("Installed v{}", installed.info.version),
        };
        ui.set_custom_step(StepCard {
            detail: detail.into(),
            channel_tag: if entry.is_custom() { "CUSTOM".into() } else { Default::default() },
            done: intact,
            state: if !intact { 0 } else if update.is_some() { 1 } else { 2 },
            label: label.into(),
            action_enabled: installed.is_none() || has_game,
            show_uninstall: installed.is_some(),
            ..Default::default()
        });
        ui.set_back_enabled(true);
        ui.set_refresh_enabled(true);
        ui.set_launch_enabled(intact);
        ui.set_launch_tooltip(if intact { format!("Launch {}", entry.name()) } else { "Install the mod first".into() }.into());
        ui.set_game_status((if !intact { "Setup required" } else if update.is_some() { "Update available" } else { "Ready to play" }).into());
    }

    async fn import_zip(self: Rc<Self>) {
        let Some(path) = self.pick_zip().await else { return };
        self.install_custom(Package::local(path), true).await;
    }

    async fn install_custom_action(self: Rc<Self>) {
        let entry = self.custom_entry();
        match entry.installed {
            Some(ref installed) if !installed.is_intact() => {
                let package = Package::local(custom_mods::stored_package(&custom_mods::store(), &entry.id));
                let (game, custom) = (installed.game.clone(), installed.custom);
                let result = self.run_custom_install(package, game, custom).await;
                self.finish_custom_install(result).await;
            }
            _ => self.install_custom_release(entry.release.unwrap()).await,
        }
    }

    async fn install_custom_release(self: Rc<Self>, release: ManifestMod) {
        let name = release.display_name().to_string();
        self.status(&format!("Downloading {name}..."), false);
        self.open_launch_modal(&format!("Downloading {name}..."), "", false);
        let (url, sha256) = (release.url.clone(), release.sha256.clone());
        let package = background(move || repo::download(&url, &sha256, &|value| post(move |app| app.ui().set_launch_description(format!("{}%", percent(value)).into())))).await;
        self.ui().set_launch_visible(false);
        match package {
            Ok(package) => self.install_custom(package, false).await,
            Err(error) => self.custom_error(&error).await,
        }
    }

    // finds the game and asks before anything changes
    async fn install_custom(self: &Rc<Self>, package: Package, custom: bool) {
        let info = match custom_mods::read_info(&package) {
            Ok(info) => info,
            Err(error) => return self.custom_error(&error).await,
        };
        let installed = custom_mods::read(&custom_mods::store(), &info.id);
        let game = match installed.as_ref().filter(|installed| installed.has_game()) {
            Some(installed) => Some(installed.game.clone()),
            None => {
                let exe = info.game_exe.clone();
                background(move || platform::find_game(&exe)).await
            }
        };
        let game = match game {
            Some(game) => game,
            None => {
                if !self.confirm("Couldn't find the game", &format!("Pick the folder with {}.", info.game_exe), "Choose folder", false, Some("Cancel")).await {
                    return;
                }
                let Some(game) = self.pick_custom_folder(&info.game_exe, None).await else { return };
                game
            }
        };
        let (title, action) = match &installed {
            None => (format!("Install {} v{}", info.name, info.version), "Install"),
            Some(installed) if installed.info.version == info.version => (format!("Reinstall {} v{}", info.name, info.version), "Reinstall"),
            Some(installed) => (format!("Replace {} v{} with v{}", installed.info.name, installed.info.version, info.version), "Replace"),
        };
        let trust = if custom { "Only install from sources you trust.\n\n" } else { "" };
        if !self.confirm(&title, &format!("{trust}Installs to:\n{}", game.display()), action, false, Some("Cancel")).await {
            return;
        }
        let result = self.run_custom_install(package, game, custom).await;
        self.finish_custom_install(result).await;
    }

    async fn run_custom_install(self: &Rc<Self>, package: Package, game: PathBuf, custom: bool) -> Result<CustomMod> {
        let info = custom_mods::read_info(&package)?;
        // an install elsewhere is removed first, any copy of the game would hold its files
        if platform::find_process(&info.process_name()).is_some() {
            return Err(anyhow!("Close the game first."));
        }
        self.ensure_folder_access(&game, &info.name).await?;
        self.status(&format!("Installing {} v{}...", info.name, info.version), false);
        self.open_launch_modal(&format!("Installing {}...", info.name), "", false);
        let result = background(move || custom_mods::install(&custom_mods::store(), &package, &game, custom)).await;
        self.ui().set_launch_visible(false);
        result
    }

    // opens the installed mod, its next step is launching
    async fn finish_custom_install(self: &Rc<Self>, result: Result<CustomMod>) {
        match result {
            Ok(installed) => {
                self.status(&format!("{} v{} installed", installed.info.name, installed.info.version), false);
                self.clone().open_custom(installed.info.id).await;
                self.pulse_launch(true);
            }
            Err(error) => {
                self.refresh_selected_state();
                self.custom_error(&error).await;
            }
        }
    }

    // the game selection has no logs to show errors in
    async fn custom_error(self: &Rc<Self>, error: &anyhow::Error) {
        log::error("custom mod", error);
        self.status(&format!("Install failed: {error:#}"), false);
        self.confirm("Install failed", &format!("{error:#}"), "OK", false, None).await;
    }

    async fn pick_custom_folder(self: &Rc<Self>, exe: &str, current: Option<PathBuf>) -> Option<PathBuf> {
        let folder = self.pick_folder("Select the game folder", current).await?;
        if !folder.join(normalize(exe)).is_file() {
            self.custom_error(&anyhow!("That folder doesn't contain {exe}")).await;
            return None;
        }
        Some(canonical(&folder.to_string_lossy()).into())
    }

    // reinstalls into another copy of the game
    async fn move_custom(self: &Rc<Self>) {
        let entry = self.custom_entry();
        let installed = entry.installed.unwrap();
        let Some(game) = self.pick_custom_folder(&installed.info.game_exe, installed.has_game().then(|| installed.game.clone())).await else { return };
        if game == installed.game {
            return;
        }
        let package = Package::local(custom_mods::stored_package(&custom_mods::store(), &entry.id));
        let result = self.run_custom_install(package, game, installed.custom).await;
        self.finish_custom_install(result).await;
    }

    async fn uninstall_custom(self: Rc<Self>) {
        let installed = self.custom_entry().installed.unwrap();
        let name = installed.info.name.clone();
        if platform::find_process(&installed.info.process_name()).is_some() {
            self.status("Close the game before uninstalling", true);
            return;
        }
        if !self.confirm(&format!("Uninstall {name}"), "Removes the mod's files and restores the game's own.", "Uninstall", true, Some("Cancel")).await {
            return;
        }
        if let Err(error) = custom_mods::uninstall(&custom_mods::store(), &installed.info.id) {
            self.status_error(&format!("{name} uninstall failed"), &error);
            return;
        }
        self.status(&format!("{name} removed"), false);
        self.refresh_selected_state();
    }

    async fn launch_custom(self: &Rc<Self>) -> Result<()> {
        let installed = self.custom_entry().installed.unwrap();
        let (name, process) = (installed.info.name.clone(), installed.info.process_name());
        if platform::find_process(&process).is_some() {
            return Err(anyhow!("The game is already running. Close it first."));
        }
        self.open_launch_modal(&format!("Launching {name}..."), "Make sure your VR runtime is running and your headset is connected.", false);
        self.status(&format!("Launching {name}"), false);
        custom_mods::launch(&installed)?;
        let started = std::time::Instant::now();
        while platform::find_process(&process).is_none() {
            if started.elapsed() > CUSTOM_LAUNCH_TIMEOUT {
                return Err(anyhow!("the game didn't start."));
            }
            sleep(Duration::from_millis(500)).await;
        }
        self.status(&format!("{name} is running"), false);
        Ok(())
    }

    fn custom_channels(&self, right: f32, top: f32) {
        let entry = self.custom_entry();
        let custom = entry.installed.as_ref().is_none_or(|installed| installed.custom);
        self.show_channels(right, top, entry.release.as_ref(), None, custom, true, MenuOwner::Custom);
    }

    #[cfg(windows)]
    async fn pick_zip(&self) -> Option<PathBuf> {
        let dialog = rfd::AsyncFileDialog::new().set_title("Install from ZIP").add_filter("Mod package", &["zip"]).set_parent(&self.ui().window().window_handle());
        dialog.pick_file().await.map(|file| file.path().to_path_buf())
    }

    #[cfg(not(windows))]
    async fn pick_zip(&self) -> Option<PathBuf> {
        unreachable!("the dashboard has no file picker")
    }

    #[cfg(windows)]
    async fn pick_folder(&self, title: &str, current: Option<PathBuf>) -> Option<PathBuf> {
        let mut dialog = rfd::AsyncFileDialog::new().set_title(title).set_parent(&self.ui().window().window_handle());
        if let Some(current) = current {
            dialog = dialog.set_directory(current);
        }
        dialog.pick_folder().await.map(|folder| folder.path().to_path_buf())
    }

    #[cfg(not(windows))]
    async fn pick_folder(&self, _title: &str, _current: Option<PathBuf>) -> Option<PathBuf> {
        unreachable!("the dashboard has no file picker")
    }

    async fn change_game_path(self: Rc<Self>) {
        if self.selected() == Game::Custom {
            self.move_custom().await;
            return;
        }
        let titanfall = self.selected() == Game::Titanfall;
        let current = self.game_path(self.selected());
        let title = if titanfall { "Select the Titanfall 2 game folder" } else { "Select the Big Walk game folder" };
        let Some(folder) = self.pick_folder(title, current).await else { return };
        let result = {
            let mut state = self.state.borrow_mut();
            let path = folder.to_string_lossy();
            if titanfall { titanfall::set_game_path(&mut state.settings, &path) } else { bigwalk::set_game_path(&mut state.settings, &path) }
        };
        match result {
            Ok(()) => {
                let path = self.game_path(self.selected()).unwrap();
                self.status(&format!("Game folder set to {}", path.display()), false);
                self.refresh().await;
            }
            Err(error) => self.status(&error.to_string(), true),
        }
    }

    fn open_game_folder(&self) {
        let path = self.game_path(self.selected());
        self.open(|| platform::open_folder(&path.ok_or_else(|| anyhow!("game folder not found"))?));
    }

    fn show_titanfall_saves(&self) {
        let game = self.titanfall_path().unwrap();
        let status = titanfall::campaign_save_status(&titanfall::save_directory(&platform::titanfall2_app_data(&game)));
        let ui = self.ui();
        ui.set_saves_status(
            match status {
                CampaignSaveStatus::Available => "Save found",
                CampaignSaveStatus::Missing => "No save",
                CampaignSaveStatus::Incomplete => "Incomplete save",
            }
            .into(),
        );
        ui.set_saves_visible(true);
    }

    fn open_titanfall_saves(&self) {
        let game = self.titanfall_path().unwrap();
        self.open(|| {
            let path = titanfall::save_directory(&platform::titanfall2_app_data(&game));
            std::fs::create_dir_all(&path)?;
            platform::open_folder(&path)
        });
    }

    fn mod_changelog(&self, id: &str) {
        let state = self.state.borrow();
        let Some(entry) = state.mods.iter().chain(&state.addons).find(|entry| entry.id() == id).cloned() else { return };
        drop(state);
        let update_label = (entry.can_update() && !entry.busy).then(|| entry.update_label());
        self.show_changelog(&entry.available, &entry.name(), entry.installed_version.as_deref(), &entry.remote.version, update_label);
        self.state.borrow_mut().changelog_update = Some(id.to_string());
    }

    fn mod_repository(&self, id: &str) {
        let repository = self.state.borrow().addons.iter().chain(&self.state.borrow().mods).find(|entry| entry.id() == id).map(|entry| entry.remote.repository.clone());
        if let Some(repository) = repository {
            self.open(|| platform::open_url(&repository));
        }
    }

    // None hides the update action
    fn show_changelog(&self, available: &ManifestMod, name: &str, installed: Option<&str>, latest: &str, update_label: Option<String>) {
        let ui = self.ui();
        ui.set_changelog_title(format!("{name} changelog").into());
        ui.set_changelog_subtitle(
            match (installed, &update_label) {
                (None, _) => format!("Latest v{latest}"),
                (Some(installed), Some(_)) => format!("v{installed} → v{latest}"),
                (Some(installed), None) => format!("Installed v{installed}"),
            }
            .into(),
        );
        ui.set_changelog(model(available.changelog(installed).into_iter().map(|item| ChangelogRow { version: item.version.into(), date: item.date.into(), notes: note_lines(&item.notes), installed: item.is_installed, is_new: item.is_new }).collect()));
        ui.set_changelog_update_label(update_label.unwrap_or_default().into());
        ui.set_changelog_visible(true);
    }

    fn changelog_update(&self) {
        self.ui().set_changelog_visible(false);
        if let Some(id) = self.state.borrow_mut().changelog_update.take() {
            spawn(app().install_mod(id));
        }
    }

    fn open_mod_logs(&self) {
        let game = self.big_walk_path();
        self.open(|| {
            let game = game.ok_or_else(|| anyhow!("Big Walk not found"))?;
            let log = game.join("BepInEx").join("LogOutput.log");
            if log.is_file() { platform::open_file(&log) } else { platform::open_folder(&game.join("BepInEx")) }
        });
    }

    async fn uninstall_app(self: Rc<Self>) {
        if !self.confirm("Uninstall CircuitLord's VR Mod Installer?", "Installed mods stay in your games. Afterwards, remove it from your Steam library with Manage > Remove non-Steam game.", "Uninstall", true, Some("Cancel")).await {
            return;
        }
        #[cfg(target_os = "linux")]
        if let Err(error) = crate::dashboard::uninstall_app() {
            self.status_error("Uninstall failed", &error);
        }
    }

    async fn create_crash_report(self: Rc<Self>) {
        let game = self.selected();
        self.prompt_crash_report("Create crash report", Some(game)).await;
    }

    // None is the Big Walk crash prompt after a launch
    async fn prompt_crash_report(self: &Rc<Self>, title: &str, game: Option<Game>) {
        let titanfall = game == Some(Game::Titanfall);
        let contents = if titanfall { "latest session logs and saved crash diagnostics" } else { "the BepInEx and Unity logs and saved crash diagnostics" };
        if !self.confirm(title, &format!("Create a ZIP containing {contents}. Logs may contain personal or device details, so review them before sharing."), "Create report", false, Some("Cancel")).await {
            return;
        }
        let path = self.game_path(if titanfall { Game::Titanfall } else { Game::BigWalk }).unwrap();
        let report = background(move || if titanfall { crash_report::create_titanfall(&path, None) } else { crash_report::create(&path, None) }).await;
        let result = report.and_then(|report| platform::reveal_file(&report));
        match result {
            Ok(()) => {
                self.status("Crash report created on the Desktop.", false);
                if self.confirm("Crash report ready", "The ZIP is selected in Explorer. You can send it in the #support channel on the Discord.", "Open Discord", false, Some("Cancel")).await {
                    self.open(|| platform::open_url(DISCORD_URL));
                }
            }
            Err(error) => self.status_error("Couldn't create the crash report", &error),
        }
    }

    async fn self_update(self: Rc<Self>) {
        let Some(release) = self.state.borrow().self_update.clone() else { return };
        self.state.borrow_mut().self_updating = true;
        let ui = self.ui();
        ui.set_self_update_enabled(false);
        ui.set_self_update_label("Updating...".into());
        self.status("Downloading installer update...", false);
        let result = background(move || repo::download(&release.url, &release.sha256, &|_| {}).and_then(platform::apply_update)).await;
        match result {
            Ok(()) => slint::quit_event_loop().unwrap(),
            Err(error) => {
                self.state.borrow_mut().self_updating = false;
                ui.set_self_update_enabled(true);
                ui.set_self_update_label("Update now".into());
                self.status_error("Installer update failed", &error);
            }
        }
    }

    fn select_tab(&self, tab: i32) {
        self.state.borrow_mut().tab = tab;
        self.ui().set_tab(tab);
        if tab == TAB_NEWS {
            self.mark_news_seen();
        }
    }

    fn mark_news_seen(&self) {
        let game = self.selected();
        let seen: Vec<String> = self.news(game).iter().map(NewsItem::key).collect();
        {
            let mut state = self.state.borrow_mut();
            if game == Game::BigWalk {
                state.settings.big_walk_seen_news = Some(seen);
            } else {
                state.settings.titanfall2_seen_news = Some(seen);
            }
            state.settings.save();
        }
        self.refresh_news_state();
    }

    async fn confirm(self: &Rc<Self>, title: &str, text: &str, ok: &str, danger: bool, cancel: Option<&str>) -> bool {
        let receiver = {
            let mut state = self.state.borrow_mut();
            if state.confirm.is_some() {
                return false;
            }
            let (sender, receiver) = oneshot::channel();
            state.confirm = Some(sender);
            receiver
        };
        let ui = self.ui();
        ui.set_confirm_title(title.into());
        ui.set_confirm_text(text.into());
        ui.set_confirm_ok(ok.into());
        ui.set_confirm_cancel(cancel.unwrap_or("").into());
        ui.set_confirm_danger(danger);
        ui.set_confirm_visible(true);
        receiver.await.unwrap_or(false)
    }

    fn close_confirm(&self, result: bool) {
        self.ui().set_confirm_visible(false);
        if let Some(sender) = self.state.borrow_mut().confirm.take() {
            let _ = sender.send(result);
        }
    }

    fn escape(&self) {
        let ui = self.ui();
        if self.state.borrow().confirm.is_some() {
            self.close_confirm(false);
        } else if ui.get_menu_visible() {
            ui.set_menu_visible(false);
        } else if ui.get_saves_visible() {
            ui.set_saves_visible(false);
        } else if ui.get_changelog_visible() {
            ui.set_changelog_visible(false);
        } else if self.selected() != Game::None && !ui.get_launch_visible() && ui.get_back_enabled() {
            self.show_game_selection();
        }
    }
}

async fn app_launch_phase(phase: LaunchPhase) {
    app().on_launch_phase(phase).await;
}

fn game_card(has_game: bool, installed: Option<String>, news: Option<String>) -> GameCard {
    let status = if !has_game {
        "Game not found".to_string()
    } else if let Some(news) = &news {
        news.clone()
    } else if installed.is_some() {
        "Ready to play".into()
    } else {
        "Ready to install".into()
    };
    GameCard { status: status.into(), status_new: has_game && news.is_some(), installed_version: installed.map(|version| format!("v{version}")).unwrap_or_default().into(), dim: !has_game }
}

// the first nonempty feed starts with updates read, announcements stay new
fn load_news(package: &ManifestMod, installed: Option<&str>, seen: &mut Option<Vec<String>>, settings_changed: &mut bool) -> Vec<NewsItem> {
    let mut news = package.news(installed);
    if seen.is_none() && !news.is_empty() {
        *seen = Some(news.iter().filter(|item| item.is_update).map(NewsItem::key).collect());
        *settings_changed = true;
    }
    let seen = seen.clone().unwrap_or_default();
    for item in &mut news {
        item.is_unread = !seen.contains(&item.key());
    }
    news
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_links() {
        let text = "Join https://discord.gg/abc! or http://[bad and https://example.com/a.";
        let (start, end) = find_url(text).unwrap();
        assert_eq!(&text[start..end], "https://discord.gg/abc");
        let markdown = line_markdown(text);
        assert!(markdown.contains("[https\\:\\/\\/discord\\.gg\\/abc](<https://discord.gg/abc>)"));
        assert!(markdown.contains("(<https://example.com/a>)"));
    }

    #[test]
    fn notes_parse_as_markdown() {
        let notes = "Changes:\n- improved throwing\n- fixed #12 [beta] *stars* <b>\n\nSee https://example.com/x_y";
        for line in notes.split('\n') {
            assert!(slint::StyledText::from_markdown(&line_markdown(line)).is_ok());
        }
    }

    #[test]
    fn formats_sizes() {
        assert_eq!(format_size(20318339), "19.4 MB");
        assert_eq!(format_size(1024 * 1024), "1 MB");
        assert_eq!(format_size(100), "1 KB");
    }
}
