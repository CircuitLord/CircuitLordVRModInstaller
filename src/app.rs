use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use futures_channel::oneshot;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::launch_watcher::{GameStartupWatcher, LaunchPhase};
use crate::i18n;

/// 双语 format!：两个模板都是字面量，编译期各自校验。
macro_rules! tfmt {
    ($en:literal, $zh:literal $(, $arg:expr)*) => {
        if crate::i18n::is_chinese() { format!($zh $(, $arg)*) } else { format!($en $(, $arg)*) }
    };
}
use crate::manifest::{ManifestMod, ModChannel, NewsItem, ReleaseInfo, version_label};
use crate::packages::{bepinex_packages, owned_files};
use crate::repo::{self, Package};
use crate::settings::{MANIFEST_URL, Settings};
use crate::texture_streaming::TextureStreamingResult;
use crate::titanfall::CampaignSaveStatus;
use crate::version::is_newer;
use crate::{
    ChangelogRow, GameCard, LogRow, MainWindow, MenuRow, ModRow, NewsRow, NoteLine, StepCard, Theme, Tip, VERSION, bepinex, bigwalk, crash_report, log, platform, titanfall,
};

const REPO_URL: &str = "https://github.com/CircuitLord/CircuitLordVRModInstaller";
const DISCORD_URL: &str = "https://discord.gg/MTKwud2cCP";
const SUPPORT_URL: &str = "https://ko-fi.com/circuitlord";
// 随语言切换，不能做成 const
fn verify_game_files() -> &'static str {
    i18n::pick("Verify Big Walk's game files in Steam before playing.", "游玩前请先在 Steam 中验证 Big Walk 的游戏文件。")
}
// downloads fill the first half of the bar by size, installing the rest
const TITANFALL_DOWNLOAD_SHARE: f64 = 0.5;
const TAB_SETUP: i32 = 0;
const TAB_NEWS: i32 = 1;
const TAB_ADDONS: i32 = 2;
const TAB_LOGS: i32 = 3;

#[derive(Clone, Copy, PartialEq)]
enum Game {
    None,
    BigWalk,
    Titanfall,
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
            None => i18n::t("Not installed").to_string(),
            Some(installed) if self.can_update() => format!("v{installed} → v{}", self.remote.version),
            Some(installed) => format!("v{installed}"),
        };
        let size = if self.remote.size > 0 { format!("  •  {}", format_size(self.remote.size)) } else { String::new() };
        format!("{author}  •  {version}{size}")
    }

    fn detail(&self) -> String {
        match &self.installed_version {
            Some(installed) => tfmt!("Installed {}", "已安装 {}", version_label(installed, self.installed_channel.as_deref())),
            None => version_label(&self.remote.version, self.channel_id()),
        }
    }

    fn update_label(&self) -> String {
        if self.channel_mismatch() { tfmt!("Switch to {} v{}", "切换到 {} v{}", self.channel_id().unwrap_or("stable"), self.remote.version) } else { tfmt!("Update to v{}", "更新到 v{}", self.remote.version) }
    }

    fn action_label(&self) -> String {
        if self.can_update() {
            self.update_label()
        } else if let Some(channel) = &self.channel {
            tfmt!("Install {} v{}", "安装 {} v{}", channel.id, self.remote.version)
        } else {
            tfmt!("Install v{}", "安装 v{}", self.remote.version)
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
    let language = if i18n::is_chinese() { "zh_CN" } else { "en" };
    // 组件建好后 Slint 上下文才就绪，此时选区才生效
    let _ = slint::select_bundled_translation(language);
    ui.set_language(language.into());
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
    ui.set_app_title(if i18n::is_chinese() { "CircuitLord 的 VR Mod 安装器" } else { platform::APP_TITLE }.into());
    // 窗口在 ui.run() 里才真正创建，延迟一点再补大图标
    {
        let weak = ui.as_weak();
        slint::Timer::single_shot(std::time::Duration::from_millis(400), move || {
            if let Some(ui) = weak.upgrade() {
                crate::winicon::apply();
            }
        });
    }
    ui.set_version_text(format!("v{VERSION}").into());
    ui.set_has_big_walk(platform::HAS_BIG_WALK);
    ui.set_titanfall_title(platform::TITANFALL2_TITLE.into());
    ui.set_tf_ea_visible(platform::EA_SIGN_IN_STEP);
    ui.set_logs(ModelRc::from(logs));
    connect(&ui);

    if let Some(error) = load_error {
        instance.status(&tfmt!("Settings load failed, using defaults: {error}", "设置加载失败，已使用默认值：{error}"), true);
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
        app.status(i18n::t("Choose a game to continue"), false);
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
            app.status(i18n::t("Refreshing..."), false);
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
    ui.on_language_changed(|language| {
        let app = app();
        let ui = app.ui();
        let next = language.as_str();
        // 点当前语言不做事
        if ui.get_language() == next {
            return;
        }
        let next = if next == "en" { "en" } else { "zh_CN" };
        crate::log::write(format!("language changed -> {next}"));
        i18n::set_language(next == "zh_CN");
        match slint::select_bundled_translation(next) {
            Ok(()) => crate::log::write(format!("translation selected: {next}")),
            Err(e) => crate::log::write(format!("translation select failed: {e:?}")),
        }
        ui.set_language(next.into());
        {
            let mut state = app.state.borrow_mut();
            state.settings.language = Some(next.to_string());
            state.settings.save();
        }
        // 代码里拼好的文案不会随翻译自动重算，重设一遍
        ui.set_app_title(if i18n::is_chinese() { "CircuitLord 的 VR Mod 安装器" } else { platform::APP_TITLE }.into());
        app.refresh_big_walk_state();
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
            self.status_error(i18n::t("Couldn't open that"), &error);
        }
    }

    fn news(&self, game: Game) -> Vec<NewsItem> {
        let state = self.state.borrow();
        if game == Game::BigWalk { state.big_walk_news.clone() } else { state.titanfall_news.clone() }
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
            ui.set_big_walk_card(GameCard { status: i18n::t("Not supported on Standalone").into(), ..Default::default() });
        }
        let game = self.titanfall_path();
        let installed = titanfall::installed_version(game.as_deref());
        ui.set_titanfall_card(game_card(game.is_some(), installed, self.unread_news(Game::Titanfall).first().map(|item| item.title.clone())));
    }

    async fn open_game(self: Rc<Self>, game: Game) {
        let ui = self.ui();
        self.state.borrow_mut().game = game;
        ui.set_view(1);
        ui.set_game(if game == Game::BigWalk { 1 } else { 2 });
        self.select_tab(TAB_SETUP);
        ui.set_news_tab_visible(false);
        ui.set_addons_tab_visible(false);
        self.pulse_launch(false);
        let name = if game == Game::BigWalk { i18n::t("Big Walk VR") } else { platform::TITANFALL2_TITLE };
        ui.set_game_name(name.into());
        ui.set_game_status("".into());
        self.status(&tfmt!("Loading {name}...", "正在加载 {name}…"), false);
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
                self.status(&tfmt!("An update to v{} is available", "有可用更新 v{}", core.remote.version), false);
            } else if core.is_installed() {
                self.status(i18n::t("Everything is up to date"), false);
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
        self.status(i18n::t("Choose a game to continue"), false);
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
            ui.set_self_update_title(tfmt!("Installer update available: v{}", "安装器有可用更新：v{}", update.version).into());
        }
        drop(state);
        self.update_mod_rows();
        if let Some(error) = error {
            log::error("manifest", &error);
            self.status(&tfmt!("Couldn't load the download list from {MANIFEST_URL}:\n{}", "无法从 {MANIFEST_URL} 获取下载列表：\n{}", repo::describe_error(&error)), true);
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

        ui.set_game_path_text(game.as_ref().map_or(i18n::t("Not found. Press Change and pick your Big Walk folder.").into(), |game| game.display().to_string()).into());
        ui.set_open_folder_enabled(has_game);
        ui.set_game_done(has_game);

        let bepinex_version = if bepinex { bepinex::installed_version(game.as_deref().unwrap()) } else { None };
        let text = if unknown_bootstrap {
            "version.dll is active but is not part of a complete MelonLoader install. Restore vanilla or remove it manually.".to_string()
        } else if melon_loader {
            i18n::t("MelonLoader must be removed before Big Walk can launch.").to_string()
        } else if bepinex {
            tfmt!("Ready{}", "就绪{}", bepinex_version.map(|version| format!("  •  v{version}")).unwrap_or_default())
        } else {
            i18n::t("The mod loader Big Walk VR depends on.").to_string()
        };
        ui.set_bepinex_text(text.into());
        ui.set_bepinex_label((if melon_loader { i18n::t("Remove MelonLoader") } else if bepinex { i18n::t("Reinstall") } else { i18n::t("Install") }).into());
        ui.set_bepinex_enabled(has_game && state.bepinex_source.is_some() && !state.bepinex_busy && !unknown_bootstrap);
        ui.set_bepinex_done(loader_ready);

        let core = state.mods.iter().find(|entry| entry.available.core);
        let can_launch = has_game && loader_ready && core.is_some_and(ModEntry::is_installed);
        ui.set_launch_non_vr_enabled(can_launch);
        ui.set_launch_enabled(can_launch);
        ui.set_launch_non_vr_tooltip((if can_launch { i18n::t("Play normally while seeing VR players' tracked movement") } else { i18n::t("Finish steps 1-3 first") }).into());
        ui.set_launch_tooltip((if can_launch { i18n::t("Launch Big Walk in VR, start your VR runtime first") } else { i18n::t("Finish steps 1-3 first") }).into());
        ui.set_restore_enabled(has_game);
        ui.set_crash_report_enabled(has_game);
        ui.set_mods_ready(has_game && loader_ready);
        ui.set_back_enabled(true);
        ui.set_refresh_enabled(true);
        ui.set_game_status((if can_launch { i18n::t("Ready to play") } else if has_game { i18n::t("Setup required") } else { i18n::t("Game not found") }).into());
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
                None if platform::IN_DASHBOARD => i18n::t("Not found. Install Titanfall 2 from Steam, then press Refresh.").into(),
                None => i18n::t("Not found. Press Change and pick your Titanfall 2 folder.").into(),
            }
            .into(),
        );
        ui.set_tf_open_enabled(has_game);
        ui.set_tf_game_done(has_game);
        let ea_app = game.as_deref().is_some_and(platform::has_ea_app);
        ui.set_tf_ea_done(ea_app && state.settings.titanfall2_ea_signed_in);
        ui.set_tf_ea_text((if ea_app { i18n::t("Titanfall 2 requires you to be signed into the EA app to play.") } else { i18n::t("EA app not found. Launch Titanfall 2 once from Steam to install it and sign in, then press Refresh.") }).into());
        ui.set_tf_ea_label((if ea_app { i18n::t("Open EA app") } else { i18n::t("Launch from Steam") }).into());
        ui.set_tf_ea_enabled(ea_app || has_game);

        let release = state.titanfall_release.clone();
        let channel = state.titanfall_channel.as_ref().map(|channel| channel.id.clone());
        let detail = match (&record, &release) {
            (Some(record), _) if installed => tfmt!("Installed {}  •  Northstar v{}", "已安装 {}  •  Northstar v{}", version_label(&record.version, if record.custom { Some((i18n::pick("custom", "自定义"))) } else { record.channel.as_deref() }), record.northstar_version.as_deref().unwrap_or("")),
            (_, Some(release)) => format!("{}  •  Northstar v{}", version_label(&release.version, channel.as_deref()), titanfall::NORTHSTAR_VERSION),
            _ => "Download list unavailable".into(),
        };
        let channel_mismatch = installed && release.is_some() && record.as_ref().unwrap().channel != channel;
        let older = update && is_newer(&record.as_ref().unwrap().version, &release.as_ref().unwrap().version);
        let label = if channel_mismatch {
            tfmt!("Switch to {} v{}", "切换到 {} v{}", channel.as_deref().unwrap_or("stable"), release.as_ref().unwrap().version)
        } else if older {
            format!("切换到 v{}", release.as_ref().unwrap().version)
        } else if update {
            tfmt!("Update to v{}", "更新到 v{}", release.as_ref().unwrap().version)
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
        ui.set_launch_tooltip((if installed { i18n::t("Launch Titanfall 2 VR") } else { i18n::t("Install Titanfall 2 VR first") }).into());
        ui.set_game_status((if installed { if update { i18n::t("Update available") } else { i18n::t("Ready to play") } } else if has_game { i18n::t("Setup required") } else { i18n::t("Game not found") }).into());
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
            live.busy_text = i18n::t("Downloading...").into();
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
            self.set_mod_progress(&id, 1.0, i18n::t("Installing...").into());
            let (remote, channel, install_game) = (entry.remote.clone(), entry.channel_id().map(String::from), game.clone());
            if titanfall {
                background(move || titanfall::install_addon(&install_game, &remote, &package)).await?;
            } else {
                background(move || bigwalk::install_mod(&install_game, &remote, &package, channel.as_deref())).await?;
            }
            if !titanfall && bigwalk::needs_texture_patch(Some(&game)) {
                self.set_mod_progress(&id, 1.0, i18n::t("Optimizing textures...").into());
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
        let removes = if titanfall { i18n::t("Removes the addon's files.") } else { i18n::t("All mod files and configuration will be removed.") };
        if !self.confirm(&format!("Uninstall {name}"), removes, (i18n::pick("Uninstall", "卸载")), true, Some((i18n::pick("Cancel", "取消")))).await {
            return;
        }
        let result = if titanfall { titanfall::uninstall_addon(&game, &id).map(|_| false) } else { bigwalk::uninstall_mod(&game, &id) };
        match result {
            Ok(true) => {
                self.status(&tfmt!("{} removed. {}", "{} 已移除。{}", name, verify_game_files()), false);
                self.refresh().await;
                self.show_verify_game_files().await;
                return;
            }
            Ok(false) => self.status(&tfmt!("{} removed", "{} 已移除", name), false),
            Err(error) => self.status_error(&tfmt!("{} uninstall failed", "{} 卸载失败", name), &error),
        }
        self.refresh().await;
    }

    async fn restore_vanilla(self: Rc<Self>) {
        if !self.ready() {
            return;
        }
        if !self.confirm(i18n::t("Restore vanilla Big Walk"), i18n::t("Permanently removes every installed mod, BepInEx, and MelonLoader."), i18n::t("Restore vanilla"), true, Some(i18n::t("Cancel"))).await {
            return;
        }
        let game = self.big_walk_path().unwrap();
        let verify = match bigwalk::restore_vanilla(&game) {
            Ok(verify) => {
                self.status(&if verify { tfmt!("Mods removed. {}", "Mod 已移除。{}", verify_game_files()) } else { tfmt!("Big Walk is back to vanilla", "Big Walk 已恢复原版").to_string() }, false);
                verify
            }
            Err(error) => {
                self.status_error(i18n::t("Restore failed"), &error);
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
            && !self.confirm(i18n::t("Remove MelonLoader"), "Installing BepInEx will permanently remove MelonLoader and everything in its Mods, Plugins, and UserLibs folders. BigWalkVR settings will be migrated. No backup will be created.", i18n::t("Remove and install"), true, Some(i18n::t("Cancel"))).await
        {
            return false;
        }
        let source = self.state.borrow().bepinex_source.clone().unwrap();
        self.state.borrow_mut().bepinex_busy = true;
        let ui = self.ui();
        ui.set_bepinex_enabled(false);
        ui.set_bepinex_progress_visible(true);
        ui.set_bepinex_progress(0.0);
        ui.set_bepinex_progress_text(i18n::t("Downloading BepInEx...").into());
        self.status(i18n::t("Downloading BepInEx..."), false);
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
            ui.set_bepinex_progress_text(i18n::t("Installing BepInEx...").into());
            ui.set_bepinex_progress(1.0);
            let install_game = game.clone();
            let migration = background(move || bigwalk::install_loader(&install_game, &package)).await?;
            self.status(&if migration.migrated { migration.details } else { format!("BepInEx v{} installed", source.version) }, false);
            Ok(())
        }
        .await;
        if let Err(error) = &result {
            self.status_error(i18n::t("BepInEx install failed"), error);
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
            self.status_error(i18n::t("Titanfall 2 VR install failed"), &error);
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
        self.ensure_titanfall_folder_access().await?;
        let game = self.titanfall_path().unwrap();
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
    async fn ensure_titanfall_folder_access(self: &Rc<Self>) -> Result<()> {
        let game = self.titanfall_path().unwrap();
        if titanfall::can_write_game_folder(&game)? {
            return Ok(());
        }
        if !self.confirm((i18n::pick("Allow access to the game folder", "允许访问游戏文件夹")), &tfmt!("Titanfall 2 VR needs to write to {}. Windows will ask for permission once.", "Titanfall 2 VR 需要写入 {}。Windows 只会询问一次权限。", game.display()), "Continue", false, Some((i18n::pick("Cancel", "取消")))).await {
            return Err(anyhow!(i18n::t("the game folder needs write access.")));
        }
        self.status("Approve the Windows prompt to allow access to the game folder.", false);
        background(move || titanfall::grant_game_folder_access(&game)).await
    }

    async fn titanfall_uninstall(self: Rc<Self>) {
        if !self.ready() {
            return;
        }
        if !self.confirm(i18n::t("Uninstall Titanfall 2 VR"), i18n::t("Removes the TF2VR profile, renamed launcher, and files owned by this installer."), i18n::t("Uninstall"), true, Some(i18n::t("Cancel"))).await {
            return;
        }
        let result: Result<()> = async {
            self.ensure_titanfall_folder_access().await?;
            titanfall::uninstall(&self.titanfall_path().unwrap())
        }
        .await;
        match result {
            Ok(()) => self.status(i18n::t("Titanfall 2 VR removed"), false),
            Err(error) => self.status_error(i18n::t("Titanfall 2 VR uninstall failed"), &error),
        }
        self.refresh_titanfall_state();
        self.update_game_cards();
    }

    async fn titanfall_ea(self: Rc<Self>) {
        let game = self.titanfall_path().unwrap();
        if !platform::has_ea_app(&game) {
            self.open(|| {
                titanfall::launch_from_steam()?;
                app().status(i18n::t("Launching Titanfall 2 from Steam. Sign in to EA when asked, close the game, then press Refresh."), false);
                Ok(())
            });
            return;
        }
        if let Err(error) = platform::open_ea_app(&game) {
            self.status_error(i18n::t("Couldn't open the EA app"), &error);
            return;
        }
        if !self.confirm(i18n::t("Sign in to EA app"), i18n::t("Sign in and stay signed in so Titanfall 2 VR can start without asking in VR."), i18n::t("I'm signed in"), false, Some(i18n::t("Cancel"))).await {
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
        self.start_big_walk(bigwalk::launch_non_vr(&game), i18n::t("Launching Big Walk in Non-VR mode"), "");
    }

    async fn show_verify_game_files(self: &Rc<Self>) {
        self.confirm(i18n::t("Verify game files"), i18n::t("Big Walk VR unpacked the game's data. In Steam, right click Big Walk, then Properties > Installed Files > Verify integrity of game files before playing."), "OK", false, None).await;
    }

    // game updates and verification restore data.unity3d
    async fn patch_textures_before_launch(self: &Rc<Self>) -> bool {
        let game = self.big_walk_path().unwrap();
        if !bigwalk::needs_texture_patch(Some(&game)) {
            return true;
        }
        self.open_launch_modal(i18n::t("Optimizing textures..."), i18n::t("One time after a game update. This can take a minute."), false);
        let result = background(move || bigwalk::patch_textures(&game)).await;
        self.ui().set_launch_visible(false);
        match result {
            Ok(result) => {
                self.report_texture_patch(result);
                true
            }
            Err(error) => {
                self.status_error(i18n::t("Texture optimization failed"), &error);
                false
            }
        }
    }

    // returns true when it reported a reason texture streaming is off
    fn report_texture_patch(&self, result: TextureStreamingResult) -> bool {
        match result {
            TextureStreamingResult::NotEnoughDisk => self.status(i18n::t("Texture streaming needs about 6 GB free on the Big Walk drive. It turns on at the next launch with enough space."), true),
            TextureStreamingResult::UnsupportedGameVersion => self.status(i18n::t("Texture streaming is off until Big Walk VR supports this game update."), false),
            _ => return false,
        }
        true
    }

    async fn launch(self: Rc<Self>) {
        self.pulse_launch(false);
        if self.selected() == Game::Titanfall {
            self.state.borrow_mut().titanfall_launching = true;
            self.set_titanfall_busy(true);
            if let Err(error) = self.clone().launch_titanfall().await {
                self.status_error(i18n::t("Launch failed"), &error);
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
        self.start_big_walk(bigwalk::launch_vr(&game), i18n::t("Launching Big Walk in VR"), i18n::t("Make sure your VR runtime is running and your headset is connected."));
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
        self.ensure_titanfall_folder_access().await?;
        self.open_launch_modal(i18n::t("Launching Titanfall 2 VR..."), i18n::pick(platform::TITANFALL2_LAUNCH_HINT, "请确认 OpenXR 运行环境（SteamVR、Virtual Desktop、Meta Link）已连接并运行。"), false);
        self.status(if platform::EA_SIGN_IN_STEP { "Checking headset resolution..." } else { i18n::t("Starting the EA app. Sign in if it asks, then Titanfall 2 starts.") }, false);
        let play_game = game.clone();
        let mut monitor = background(move || titanfall::play(&play_game)).await?;
        self.status(i18n::t("Starting Titanfall 2 VR..."), false);
        while !background(platform::has_titanfall2_window).await {
            if monitor.try_wait()?.is_some() {
                return Err(anyhow!(i18n::t("Titanfall 2 didn't start. Create a crash report and share it on Discord.")));
            }
            sleep(Duration::from_millis(500)).await;
        }
        self.status(i18n::t("Titanfall 2 VR is running"), false);
        Ok(())
    }

    async fn confirm_launch_permissions(self: &Rc<Self>, elevated_apps: Vec<String>) -> bool {
        if elevated_apps.is_empty() {
            return true;
        }
        let list: Vec<String> = elevated_apps.iter().map(|app| format!("• {app}")).collect();
        let text = format!(
            "{}\n\n{}",
            list.join("\n"),
            i18n::pick(
                "VR may not start. Turn off \"Run this program as an administrator\" in Properties > Compatibility, then restart these apps.",
                "VR 可能无法启动。请在「属性 > 兼容性」中取消勾选「以管理员身份运行此程序」，然后重启这些程序。"
            )
        );
        self.confirm(i18n::t("Detected apps running as admin"), &text, i18n::t("Launch anyway"), false, Some(i18n::t("Cancel"))).await
    }

    fn start_big_walk(&self, launched: Result<()>, title: &str, description: &str) {
        match launched {
            Ok(()) => {
                self.status(title, false);
                self.show_launch_modal(&format!("{title}..."), description);
            }
            Err(error) => self.status_error(i18n::t("Launch failed"), &error),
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
                ui.set_gen_title(i18n::t("Doing one-time setup for this game version").into());
                ui.set_gen_text(i18n::t("This can take a minute, please wait.").into());
                self.status("BepInEx is doing one-time setup for this game version", false);
            }
            LaunchPhase::GenerationDone => {
                ui.set_gen_done(true);
                ui.set_gen_title(i18n::t("Setup complete").into());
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
            rows.push(MenuRow { title: tfmt!("Stable v{}", "稳定版 v{}", available.version).into(), detail: i18n::pick("Recommended", "推荐").into(), checked: selected });
            actions.push((MenuAction::Channel(None), selected));
            for channel in available.available_channels() {
                let selected = !custom && current == Some(channel.id.as_str());
                // 渠道名与说明来自 manifest，按已知文案查表
                let raw_title = channel.title();
                let channel_title = match raw_title.as_str() {
                    "Beta" => i18n::pick("Beta", "测试版"),
                    other => other,
                };
                let channel_detail = match channel.description.as_str() {
                    "New features, may be unstable" => i18n::pick("New features, may be unstable", "新功能，可能不稳定"),
                    other => other,
                };
                rows.push(MenuRow { title: format!("{} v{}", channel_title, channel.version).into(), detail: channel_detail.into(), checked: selected });
                actions.push((MenuAction::Channel(Some(channel)), selected));
            }
        }
        if install_zip {
            rows.push(MenuRow { title: i18n::pick("Install from ZIP…", "从 ZIP 安装…").into(), detail: i18n::pick("Choose a custom build", "选择自定义构建").into(), checked: false });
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
            MenuAction::InstallZip => spawn(app().install_titanfall_zip()),
            MenuAction::Channel(_) if selected => {}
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
        if !self.confirm("Install custom build", "Only install from sources you trust.\n\nSelect a release to replace this custom build.", i18n::t("Install"), false, Some(i18n::t("Cancel"))).await {
            return;
        }
        self.install_titanfall_package(Some(path)).await;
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
                CampaignSaveStatus::Available => i18n::t("Save found"),
                CampaignSaveStatus::Missing => "No save",
                CampaignSaveStatus::Incomplete => i18n::t("Incomplete save"),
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
                (Some(installed), None) => tfmt!("Installed v{installed}", "已安装 v{installed}"),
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
            let game = game.ok_or_else(|| anyhow!(i18n::t("Big Walk not found")))?;
            let log = game.join("BepInEx").join("LogOutput.log");
            if log.is_file() { platform::open_file(&log) } else { platform::open_folder(&game.join("BepInEx")) }
        });
    }

    async fn uninstall_app(self: Rc<Self>) {
        if !self.confirm("Uninstall CircuitLord's VR Mod Installer?", i18n::t("Installed mods stay in your games. Afterwards, remove it from your Steam library with Manage > Remove non-Steam game."), i18n::t("Uninstall"), true, Some(i18n::t("Cancel"))).await {
            return;
        }
        #[cfg(target_os = "linux")]
        if let Err(error) = crate::dashboard::uninstall_app() {
            self.status_error(i18n::t("Uninstall failed"), &error);
        }
    }

    async fn create_crash_report(self: Rc<Self>) {
        let game = self.selected();
        self.prompt_crash_report(i18n::t("Create crash report"), Some(game)).await;
    }

    // None is the Big Walk crash prompt after a launch
    async fn prompt_crash_report(self: &Rc<Self>, title: &str, game: Option<Game>) {
        let titanfall = game == Some(Game::Titanfall);
        let contents = if titanfall { "latest session logs and saved crash diagnostics" } else { "the BepInEx and Unity logs and saved crash diagnostics" };
        if !self.confirm(title, &tfmt!("Create a ZIP containing {contents}. Logs may contain personal or device details, so review them before sharing.", "创建一个包含 {contents} 的 ZIP。日志可能含个人或设备信息，分享前请先检查。"), (i18n::pick("Create report", "创建报告")), false, Some((i18n::pick("Cancel", "取消")))).await {
            return;
        }
        let path = self.game_path(if titanfall { Game::Titanfall } else { Game::BigWalk }).unwrap();
        let report = background(move || if titanfall { crash_report::create_titanfall(&path, None) } else { crash_report::create(&path, None) }).await;
        let result = report.and_then(|report| platform::reveal_file(&report));
        match result {
            Ok(()) => {
                self.status("Crash report created on the Desktop.", false);
                if self.confirm(i18n::t("Crash report ready"), i18n::t("The ZIP is selected in Explorer. You can send it in the #support channel on the Discord."), "Open Discord", false, Some(i18n::t("Cancel"))).await {
                    self.open(|| platform::open_url(DISCORD_URL));
                }
            }
            Err(error) => self.status_error(i18n::t("Couldn't create the crash report"), &error),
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
                ui.set_self_update_label(i18n::t("Update now").into());
                self.status_error(i18n::t("Installer update failed"), &error);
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
        i18n::t("Game not found").to_string()
    } else if let Some(news) = &news {
        news.clone()
    } else if installed.is_some() {
        i18n::t("Ready to play").into()
    } else {
        i18n::t("Ready to install").into()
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
