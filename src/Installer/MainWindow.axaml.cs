using System;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Documents;
using Avalonia.Input;
using Avalonia.Interactivity;
using Avalonia.Media;
using Avalonia.Media.Imaging;
using Avalonia.Platform;
using Avalonia.Platform.Storage;
using Avalonia.Styling;
using BigWalkVRInstaller.Installers;
using BigWalkVRInstaller.Services;

namespace BigWalkVRInstaller
{
    public class LogEntry
    {
        public string Time { get; set; }
        public string Message { get; set; }
        public bool IsError { get; set; }
    }

    public partial class MainWindow : Window
    {
        enum SelectedGame { None, BigWalk, Titanfall2 }

        const string RepoUrl = "https://github.com/CircuitLord/CircuitLordVRModInstaller";
        const string DiscordUrl = "https://discord.gg/MTKwud2cCP";
        const string SupportUrl = "https://ko-fi.com/circuitlord";
        const double CaptionHeight = 46;

        readonly ObservableCollection<ModEntry> _mods = new ObservableCollection<ModEntry>();
        readonly ObservableCollection<ModEntry> _titanfallAddons = new ObservableCollection<ModEntry>();
        readonly ObservableCollection<LogEntry> _logs = new ObservableCollection<LogEntry>();
        AppSettings _settings;
        BigWalkInstaller _bigWalk;
        Titanfall2Installer _titanfall;
        SelectedGame _selectedGame;
        ReleaseInfo _selfUpdate;
        ReleaseInfo _bepInExSource;
        ManifestMod _titanfallAvailable;
        ManifestMod _titanfallRelease;
        ModChannel _titanfallChannel;
        List<NewsItem> _bigWalkNews = new List<NewsItem>();
        List<NewsItem> _titanfallNews = new List<NewsItem>();
        Task _manifestFetch;
        bool _bepInExBusy;
        bool _titanfallBusy;
        // a launch changes no files, so the app may close during it and leave the launch running
        bool _titanfallLaunching;
        GameStartupWatcher _watcher;
        Control _changelogLink;
        Func<Task> _changelogUpdate;

        public MainWindow()
        {
            InitializeComponent();
            TitanfallAddonsList.ItemsSource = _titanfallAddons;
            LogsList.ItemsSource = _logs;
            VersionText.Text = "v" + SelfUpdater.CurrentVersion;
            // the dashboard has no window to minimize and no file pickers, and the overlay keeps running so the library entry opens it at once
            MinimizeButton.IsVisible = CloseButton.IsVisible = TitanfallFolderButtons.IsVisible = !Platform.InDashboard;
            UninstallAppButton.IsVisible = Platform.InDashboard;
            // the Frame's launch opens the EA app's sign in itself
            TitanfallEaCard.IsVisible = Platform.EaSignInStep;
            TitanfallModCard.Step = Platform.EaSignInStep ? 3 : 2;
            AddHandler(KeyDownEvent, Window_PreviewKeyDown, RoutingStrategies.Tunnel);
            NewsList.AddHandler(LinkText.ClickEvent, TextLink_Click);
            ChangelogList.AddHandler(LinkText.ClickEvent, TextLink_Click);
        }

        bool HasGame => _bigWalk?.HasGame == true;
        ModEntry BigWalkMod => _mods.FirstOrDefault(mod => mod.Available.core);
        bool TitanfallCanUpdate => _titanfall.IsInstalled && _titanfallRelease != null && _titanfall.CanUpdate(_titanfallRelease, _titanfallChannel?.id);
        List<NewsItem> News(SelectedGame game) => game == SelectedGame.BigWalk ? _bigWalkNews : _titanfallNews;
        List<string> SeenNews(SelectedGame game) => game == SelectedGame.BigWalk ? _settings.BigWalkSeenNews : _settings.Titanfall2SeenNews;
        List<NewsItem> UnreadNews(SelectedGame game) => News(game).Where(item => !SeenNews(game).Contains(item.Key)).ToList();

        async void Window_Loaded(object sender, RoutedEventArgs e)
        {
            _settings = AppSettings.Load();
            _bigWalk = new BigWalkInstaller(_settings);
            _titanfall = new Titanfall2Installer(_settings);

            if (AppSettings.LoadError != null) Status($"Settings load failed, using defaults: {AppSettings.LoadError}", true);

            if (Platform.HasBigWalk && !HasGame) _bigWalk.DetectGamePath();
            if (!_titanfall.HasGame) _titanfall.DetectGamePath();
            UpdateGameCards();
            Status("Choose a game to continue");
            // news hints on the game cards need the manifest
            await Refresh();
        }

        void UpdateGameCards()
        {
            if (Platform.HasBigWalk) SetGameCard(_bigWalk, BigWalkCardStatus, BigWalkInstalledChip, BigWalkArt, UnreadNews(SelectedGame.BigWalk).FirstOrDefault()?.Title);
            else BigWalkCardStatus.Text = "Not supported on Standalone";
            SetGameCard(_titanfall, TitanfallCardStatus, TitanfallCardInstalledChip, TitanfallArt, UnreadNews(SelectedGame.Titanfall2).FirstOrDefault()?.Title);
        }

        void SetGameCard(IVrModInstaller installer, TextBlock status, ContentControl installedChip, Border art, string news)
        {
            var installedVersion = installer.InstalledVersion;
            var installed = installedVersion != null;
            var inlines = new InlineCollection();
            if (installer.HasGame && news != null) inlines.Add(new Run("New: ") { Foreground = Brush("Amber"), FontWeight = FontWeight.SemiBold });
            inlines.Add(new Run(!installer.HasGame ? "Game not found" : news ?? (installed ? "Ready to play" : "Ready to install")));
            status.Inlines = inlines;
            installedChip.IsVisible = installed;
            installedChip.Content = installed ? "v" + installedVersion : null;
            art.Opacity = installer.HasGame ? 1 : 0.45;
        }

        async void SelectBigWalk_Click(object sender, RoutedEventArgs e) => await OpenGame(SelectedGame.BigWalk);
        async void SelectTitanfall_Click(object sender, RoutedEventArgs e) => await OpenGame(SelectedGame.Titanfall2);

        async Task OpenGame(SelectedGame game)
        {
            _selectedGame = game;
            GameSelectionView.IsVisible = false;
            InstallerView.IsVisible = true;
            NavInstall.IsChecked = true;
            NavNews.IsVisible = false;
            NavAddons.IsVisible = false;
            NewsView.IsVisible = false;
            AddonsView.IsVisible = false;
            LogsView.IsVisible = false;
            InstallView.IsVisible = true;

            var bigWalk = game == SelectedGame.BigWalk;
            BigWalkContent.IsVisible = bigWalk;
            TitanfallContent.IsVisible = !bigWalk;
            LaunchNonVrButton.IsVisible = bigWalk;
            LaunchButton.Content = "Launch in VR";
            PulseLaunch(false);
            SelectedGameName.Text = bigWalk ? "Big Walk VR" : Platform.Titanfall2Title;
            var art = new Bitmap(AssetLoader.Open(new Uri(bigWalk ? "avares://CircuitLordVRModInstaller/Assets/big-walk.jpg" : "avares://CircuitLordVRModInstaller/Assets/titanfall-2.jpg")));
            SelectedGameArt.Background = new ImageBrush(art) { Stretch = Stretch.UniformToFill, AlignmentX = AlignmentX.Left };

            Status($"Loading {SelectedGameName.Text}...");
            await Refresh();

            if (bigWalk && HasGame && BepInExInstaller.IsMelonLoaderInstalled(_bigWalk.GamePath))
                Status("Remove MelonLoader in step 2 to continue.");
            else if (bigWalk)
            {
                var vr = BigWalkMod;
                if (vr?.CanUpdate == true) Status($"An update to v{vr.Remote.version} is available");
                else if (vr?.IsInstalled == true) Status("Everything is up to date");
            }
        }

        void BackToGames_Click(object sender, RoutedEventArgs e) => ShowGameSelection();

        void ShowGameSelection()
        {
            StopWatcher();
            LaunchOverlay.IsVisible = false;
            _selectedGame = SelectedGame.None;
            InstallerView.IsVisible = false;
            GameSelectionView.IsVisible = true;
            UpdateGameCards();
            Status("Choose a game to continue");
        }

        async Task Refresh()
        {
            // share an in flight fetch, two at once would both fill the mod lists
            if (_manifestFetch == null || _manifestFetch.IsCompleted) _manifestFetch = FetchManifest();
            await _manifestFetch;
            RefreshSelectedState();
        }

        void RefreshSelectedState()
        {
            if (_selectedGame == SelectedGame.BigWalk) RefreshBigWalkState();
            else if (_selectedGame == SelectedGame.Titanfall2) RefreshTitanfallState();
            if (_selectedGame != SelectedGame.None) RefreshNewsState();
            UpdateGameCards();
        }

        void RefreshNewsState()
        {
            var news = News(_selectedGame);
            var unread = UnreadNews(_selectedGame);
            NewsList.ItemsSource = news;
            NewsCountBadge.IsVisible = unread.Count > 0;
            NewsCount.Text = unread.Count.ToString();
            NewsTeaser.IsVisible = unread.Count > 0;
            NewsTeaserTitle.Text = unread.FirstOrDefault()?.Title;
            NavNews.IsVisible = news.Count > 0;
            // a failed manifest refresh hides the tab while it may be open
            if (news.Count == 0 && NavNews.IsChecked == true) NavInstall.IsChecked = true;
        }

        async Task FetchManifest()
        {
            var previous = _mods.Concat(_titanfallAddons).ToDictionary(mod => mod.Id, mod => mod);
            _mods.Clear();
            _titanfallAddons.Clear();
            _selfUpdate = null;
            _bepInExSource = null;
            _titanfallAvailable = null;
            _titanfallChannel = null;
            _titanfallRelease = null;
            _bigWalkNews = new List<NewsItem>();
            _titanfallNews = new List<NewsItem>();

            try
            {
                var manifest = await RepoClient.FetchManifest(AppSettings.ManifestUrl);
                var titanfall = manifest.Titanfall2Package(Platform.InstallsFrameLauncher);
                // channels removed from the manifest fall back to stable
                var settingsChanged = false;
                if (_settings.BigWalkChannel != null && manifest.mods.All(mod => mod.FindChannel(_settings.BigWalkChannel) == null))
                {
                    _settings.BigWalkChannel = null;
                    settingsChanged = true;
                }
                if (_settings.Titanfall2Channel != null && titanfall?.FindChannel(_settings.Titanfall2Channel) == null)
                {
                    _settings.Titanfall2Channel = null;
                    settingsChanged = true;
                }
                _bigWalkNews = LoadNews(manifest.mods.Single(mod => mod.core), _bigWalk.InstalledVersion, ref _settings.BigWalkSeenNews, ref settingsChanged);
                _titanfallNews = LoadNews(titanfall, _titanfall.InstalledVersion, ref _settings.Titanfall2SeenNews, ref settingsChanged);
                if (settingsChanged) _settings.Save();

                ModEntry Entry(ManifestMod available, ModChannel channel) => previous.TryGetValue(available.id, out var live) && live.Busy
                    ? live
                    : new ModEntry { Available = available, Remote = available.SelectRelease(channel), Channel = channel };
                foreach (var available in manifest.mods) _mods.Add(Entry(available, available.FindChannel(_settings.BigWalkChannel)));
                foreach (var available in manifest.titanfall2addons) _titanfallAddons.Add(Entry(available, null));
                _bepInExSource = manifest.bepinex;
                _titanfallAvailable = titanfall;
                _titanfallChannel = _titanfallAvailable?.FindChannel(_settings.Titanfall2Channel);
                _titanfallRelease = _titanfallAvailable?.SelectRelease(_titanfallChannel);
                _selfUpdate = SelfUpdater.AvailableUpdate(manifest);
            }
            catch (Exception ex)
            {
                Status($"Couldn't load the download list from {AppSettings.ManifestUrl}:\n{RepoClient.DescribeError(ex)}", true, ex);
            }

            ModsList.ItemsSource = _mods.Where(mod => !mod.Available.core).ToList();
            OfflineNotice.IsVisible = _mods.Count == 0;
            SelfUpdateBanner.IsVisible = _selfUpdate != null;
            if (_selfUpdate != null) SelfUpdateTitle.Text = $"Installer update available: v{_selfUpdate.version}";
        }

        // the first nonempty feed starts with updates read, announcements stay new
        static List<NewsItem> LoadNews(ManifestMod mod, string installedVersion, ref List<string> seen, ref bool settingsChanged)
        {
            var news = mod.News(installedVersion);
            if (seen == null && news.Count > 0)
            {
                seen = news.Where(item => item.IsUpdate).Select(item => item.Key).ToList();
                settingsChanged = true;
            }
            foreach (var item in news) item.IsUnread = !seen.Contains(item.Key);
            return news;
        }

        void RefreshBigWalkState()
        {
            foreach (var mod in _mods)
            {
                var record = HasGame ? PackageInstaller.ReadRecord(_bigWalk.GamePath, mod.Id) : null;
                mod.InstalledChannel = record?.channel;
                mod.InstalledVersion = record?.version;
            }
            UpdateBigWalkSetupState();
        }

        void UpdateBigWalkSetupState()
        {
            var bepinex = HasGame && BepInExInstaller.IsInstalled(_bigWalk.GamePath);
            var melonLoader = HasGame && BepInExInstaller.IsMelonLoaderInstalled(_bigWalk.GamePath);
            var unknownBootstrap = HasGame && BepInExInstaller.HasUnknownBootstrap(_bigWalk.GamePath);
            var loaderReady = bepinex && !melonLoader && !unknownBootstrap;

            GamePathText.Text = HasGame ? _bigWalk.GamePath : "Not found. Press Change and pick your Big Walk folder.";
            OpenFolderButton.IsEnabled = HasGame;
            StepBadge.Set(GameBadge, GameBadgeText, HasGame);

            var bepinexVersion = bepinex ? BepInExInstaller.InstalledVersion(_bigWalk.GamePath) : null;
            BepInExText.Text = unknownBootstrap
                ? "version.dll is active but is not part of a complete MelonLoader install. Restore vanilla or remove it manually."
                : melonLoader
                    ? "MelonLoader must be removed before Big Walk can launch."
                    : bepinex
                        ? $"Ready{(bepinexVersion != null ? $"  •  v{bepinexVersion}" : "")}"
                        : "The mod loader Big Walk VR depends on.";
            BepInExButton.Content = melonLoader ? "Remove MelonLoader" : bepinex ? "Reinstall" : "Install";
            BepInExButton.IsEnabled = HasGame && _bepInExSource != null && !_bepInExBusy && !unknownBootstrap;
            StepBadge.Set(BepInExBadge, BepInExBadgeText, loaderReady);

            var mod = BigWalkMod;
            var canLaunch = HasGame && loaderReady && mod?.IsInstalled == true;
            LaunchNonVrButton.IsEnabled = canLaunch;
            LaunchButton.IsEnabled = canLaunch;
            ToolTip.SetTip(LaunchNonVrButton, canLaunch ? "Play normally while seeing VR players' tracked movement" : "Finish steps 1-3 first");
            ToolTip.SetTip(LaunchButton, canLaunch ? "Launch Big Walk in VR, start your VR runtime first" : "Finish steps 1-3 first");
            RestoreVanillaButton.IsEnabled = HasGame;
            CrashReportButton.IsEnabled = HasGame;
            BigWalkModCard.DataContext = mod;
            BigWalkModCard.IsVisible = mod != null;
            BigWalkModCard.Done = loaderReady && mod?.IsCurrent == true;

            var ready = HasGame && loaderReady;
            foreach (var element in new Control[] { BigWalkModCard, ModsList })
            {
                element.IsEnabled = ready;
                element.Opacity = ready ? 1 : 0.4;
            }
            SelectedGameStatus.Text = canLaunch ? "Ready to play" : HasGame ? "Setup required" : "Game not found";
        }

        void RefreshTitanfallState()
        {
            var hasGame = _titanfall.HasGame;
            var installed = _titanfall.IsInstalled;
            var update = TitanfallCanUpdate;

            TitanfallGamePathText.Text = hasGame ? _titanfall.GamePath
                : Platform.InDashboard ? "Not found. Install Titanfall 2 from Steam, then press Refresh." : "Not found. Press Change and pick your Titanfall 2 folder.";
            TitanfallOpenFolderButton.IsEnabled = hasGame;
            StepBadge.Set(TitanfallGameBadge, TitanfallGameBadgeText, hasGame);
            TitanfallModCard.Done = installed;
            var eaApp = hasGame && Platform.HasEaApp(_titanfall.GamePath);
            var signedIn = eaApp && _settings.Titanfall2EaSignedIn;
            StepBadge.Set(TitanfallEaBadge, TitanfallEaBadgeText, signedIn);
            TitanfallEaText.Text = eaApp
                ? "Titanfall 2 requires you to be signed into the EA app to play."
                : "EA app not found. Launch Titanfall 2 once from Steam to install it and sign in, then press Refresh.";
            TitanfallEaButton.Content = eaApp ? "Open EA app" : "Launch from Steam";
            TitanfallEaButton.IsEnabled = eaApp || hasGame;

            TitanfallModCard.Detail = installed
                ? $"Installed {ModEntry.VersionLabel(_titanfall.Record.version, _titanfall.Record.custom ? "custom" : _titanfall.Record.channel)}  •  Northstar v{_titanfall.Record.northstarVersion}"
                : _titanfallRelease != null
                    ? $"{ModEntry.VersionLabel(_titanfallRelease.version, _titanfallChannel?.id)}  •  Northstar v{Titanfall2Installer.NorthstarVersion}"
                    : "Download list unavailable";
            TitanfallModCard.ShowUninstall = installed;
            TitanfallModCard.Busy = _titanfallBusy;
            TitanfallModCard.State = !installed ? InstallState.Install : update ? InstallState.Update : InstallState.Installed;
            TitanfallModCard.ChannelTag = installed && _titanfall.Record.custom ? null : _titanfallChannel?.id.ToUpperInvariant();
            var channelMismatch = installed && _titanfallRelease != null && _titanfall.Record.channel != _titanfallChannel?.id;
            var older = update && VersionUtil.IsNewer(_titanfall.Record.version, _titanfallRelease.version);
            TitanfallModCard.Label = channelMismatch
                ? $"Switch to {_titanfallChannel?.id ?? "stable"} v{_titanfallRelease.version}"
                : older
                    ? $"Switch to v{_titanfallRelease.version}"
                    : update
                        ? $"Update to v{_titanfallRelease.version}"
                        : $"Install{(_titanfallRelease == null ? "" : $" v{_titanfallRelease.version}")}";
            TitanfallModCard.ActionEnabled = hasGame && _titanfallRelease != null;
            foreach (var addon in _titanfallAddons)
                addon.InstalledVersion = hasGame ? OwnedFileStore.Read(_titanfall.GamePath, addon.Id)?.version : null;
            NavAddons.IsVisible = _titanfallAddons.Count > 0;
            // a failed manifest refresh hides the tab while it may be open
            if (_titanfallAddons.Count == 0 && NavAddons.IsChecked == true) NavInstall.IsChecked = true;
            AddonsIntro.IsVisible = !_settings.AddonsAcknowledged;
            AddonsContent.IsVisible = _settings.AddonsAcknowledged;
            var addonsReady = installed && !_titanfallBusy;
            TitanfallAddonsPanel.IsEnabled = addonsReady;
            TitanfallAddonsPanel.Opacity = addonsReady ? 1 : 0.4;
            BackButton.IsEnabled = !_titanfallBusy;
            RefreshButton.IsEnabled = !_titanfallBusy;
            LaunchButton.IsEnabled = installed && !_titanfallBusy;
            LaunchButton.Content = "Launch in VR";
            TitanfallCrashReportButton.IsEnabled = hasGame;
            TitanfallSavesButton.IsEnabled = hasGame && !_titanfallBusy;
            ToolTip.SetTip(LaunchButton, installed ? "Launch Titanfall 2 VR" : "Install Titanfall 2 VR first");
            SelectedGameStatus.Text = installed ? update ? "Update available" : "Ready to play" : hasGame ? "Setup required" : "Game not found";
        }

        static IBrush Brush(string key) => App.Resource<IBrush>(key);

        async void Install_Click(object sender, RoutedEventArgs e)
        {
            var mod = (ModEntry)((Control)sender).DataContext;
            await InstallMod(mod);
        }

        async Task InstallMod(ModEntry mod)
        {
            if (!Ready()) return;
            // the selected game can change during the download
            var titanfall = _selectedGame == SelectedGame.Titanfall2;

            mod.Busy = true;
            mod.Progress = 0;
            mod.BusyText = "Downloading...";
            try
            {
                var progress = new Progress<double>(value =>
                {
                    mod.Progress = value;
                    mod.BusyText = $"Downloading  {value * 100:0}%";
                });
                var bytes = await RepoClient.Download(mod.Remote.url, mod.Remote.sha256, progress);

                mod.BusyText = "Installing...";
                mod.Progress = 1;
                if (titanfall) await Task.Run(() => _titanfall.InstallAddon(mod.Remote, bytes));
                else await Task.Run(() => _bigWalk.InstallMod(mod.Remote, bytes, mod.Channel?.id));
                if (!titanfall && _bigWalk.NeedsTexturePatch)
                {
                    mod.BusyText = "Optimizing textures...";
                    if (ReportTexturePatch(await Task.Run(() => _bigWalk.PatchTextures()))) return;
                }
                Status($"{mod.Name} v{mod.Remote.version} installed");
                if (!titanfall) PulseLaunch(true);
            }
            catch (Exception ex)
            {
                Status($"{mod.Name} install failed: {ex.Message}", true, ex);
            }
            finally
            {
                mod.Busy = false;
                RefreshSelectedState();
            }
        }

        async void Uninstall_Click(object sender, RoutedEventArgs e)
        {
            var mod = (ModEntry)((Control)sender).DataContext;
            if (!Ready()) return;
            var titanfall = _selectedGame == SelectedGame.Titanfall2;
            var removes = titanfall ? "Removes the addon's files." : "All mod files and configuration will be removed.";
            if (!await Confirm("Uninstall " + mod.Name, removes, "Uninstall")) return;

            try
            {
                if (titanfall) _titanfall.UninstallAddon(mod.Id);
                else if (_bigWalk.UninstallMod(mod.Id))
                {
                    Status($"{mod.Name} removed. {VerifyGameFiles}");
                    await Refresh();
                    await ShowVerifyGameFiles();
                    return;
                }
                Status($"{mod.Name} removed");
            }
            catch (Exception ex)
            {
                Status($"{mod.Name} uninstall failed: {ex.Message}", true, ex);
            }
            await Refresh();
        }

        bool Ready()
        {
            if (_selectedGame == SelectedGame.Titanfall2)
            {
                if (!_titanfall.HasGame)
                {
                    Status("Pick your Titanfall 2 folder first", true);
                    return false;
                }
                if (Platform.IsTitanfall2Running())
                {
                    Status("Close Titanfall 2 before changing the installation", true);
                    return false;
                }
                return true;
            }

            if (!HasGame)
            {
                Status("Pick your Big Walk folder first", true);
                return false;
            }
            if (GameLauncher.IsRunning())
            {
                Status("Close Big Walk before changing mods", true);
                return false;
            }
            return true;
        }

        async void RestoreVanilla_Click(object sender, RoutedEventArgs e)
        {
            if (!Ready()) return;
            if (!await Confirm("Restore vanilla Big Walk", "Permanently removes every installed mod, BepInEx, and MelonLoader.", "Restore vanilla")) return;

            var verify = false;
            try
            {
                verify = _bigWalk.RestoreVanilla();
                Status(verify ? $"Mods removed. {VerifyGameFiles}" : "Big Walk is back to vanilla");
            }
            catch (Exception ex)
            {
                Status($"Restore failed: {ex.Message}", true, ex);
            }
            await Refresh();
            if (verify) await ShowVerifyGameFiles();
        }

        async void InstallBepInEx_Click(object sender, RoutedEventArgs e)
        {
            if (await InstallBepInEx()) await Refresh();
        }

        async Task<bool> InstallBepInEx()
        {
            if (!Ready()) return false;
            if (BepInExInstaller.IsMelonLoaderInstalled(_bigWalk.GamePath) && !await Confirm(
                "Remove MelonLoader",
                "Installing BepInEx will permanently remove MelonLoader and everything in its Mods, Plugins, and UserLibs folders. BigWalkVR settings will be migrated. No backup will be created.",
                "Remove and install")) return false;

            var installed = false;
            _bepInExBusy = true;
            BepInExButton.IsEnabled = false;
            BepInExProgressPanel.IsVisible = true;
            BepInExProgress.Value = 0;
            BepInExProgressText.Text = "Downloading BepInEx...";
            Status("Downloading BepInEx...");
            try
            {
                var progress = new Progress<double>(value =>
                {
                    BepInExProgress.Value = value;
                    BepInExProgressText.Text = $"Downloading BepInEx  {value * 100:0}%";
                });
                var bytes = await RepoClient.Download(_bepInExSource.url, _bepInExSource.sha256, progress);

                BepInExProgressText.Text = "Installing BepInEx...";
                BepInExProgress.Value = 1;
                var migration = await Task.Run(() => _bigWalk.InstallLoader(bytes));
                Status(migration.Migrated ? migration.Details : $"BepInEx v{_bepInExSource.version} installed");
                installed = true;
            }
            catch (Exception ex)
            {
                Status($"BepInEx install failed: {ex.Message}", true, ex);
            }
            finally
            {
                _bepInExBusy = false;
                BepInExProgressPanel.IsVisible = false;
                UpdateBigWalkSetupState();
            }
            return installed;
        }

        async void TitanfallInstall_Click(object sender, RoutedEventArgs e) => await InstallTitanfallPackage();

        async Task InstallTitanfallPackage(string packagePath = null)
        {
            if (!Ready() || (packagePath == null && _titanfallRelease == null)) return;
            SetTitanfallBusy(true);
            try
            {
                await InstallTitanfall(packagePath);
            }
            catch (Exception ex)
            {
                Status($"Titanfall 2 VR install failed: {ex.Message}", true, ex);
            }
            finally
            {
                SetTitanfallBusy(false);
            }
        }

        // installs, launches and the installer's own update keep the dashboard overlay running off the dashboard
        public bool Busy => (_titanfallBusy && !_titanfallLaunching) || _bepInExBusy || !SelfUpdateButton.IsEnabled || _mods.Concat(_titanfallAddons).Any(mod => mod.Busy);

        void SetTitanfallBusy(bool busy)
        {
            _titanfallBusy = busy;
            RefreshTitanfallState();
            UpdateGameCards();
        }

        // downloads fill the first half of the bar by size, installing the rest
        const double TitanfallDownloadShare = 0.5;

        async Task InstallTitanfall(string packagePath = null)
        {
            TitanfallModCard.ShowProgress = true;
            TitanfallModCard.Progress = 0;
            TitanfallModCard.BusyText = null;
            try
            {
                await EnsureTitanfallFolderAccess();
                var northstarShare = packagePath != null ? TitanfallDownloadShare
                    : TitanfallDownloadShare * Titanfall2Installer.NorthstarSize / (Titanfall2Installer.NorthstarSize + _titanfallRelease.size);
                Status("Downloading Northstar...");
                var northstarProgress = new Progress<double>(value =>
                {
                    TitanfallModCard.Progress = northstarShare * value;
                    TitanfallModCard.BusyText = $"Downloading Northstar  {value * 100:0}%";
                });
                var northstar = await RepoClient.CachedDownload(Titanfall2Installer.NorthstarUrl, Titanfall2Installer.NorthstarSha256,
                    Titanfall2Installer.NorthstarCache(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData)), northstarProgress);

                byte[] mod;
                if (packagePath != null)
                {
                    Status("Reading ZIP...");
                    mod = await Task.Run(() => File.ReadAllBytes(packagePath));
                }
                else
                {
                    Status("Downloading Titanfall 2 VR...");
                    var modProgress = new Progress<double>(value =>
                    {
                        TitanfallModCard.Progress = northstarShare + (TitanfallDownloadShare - northstarShare) * value;
                        TitanfallModCard.BusyText = $"Downloading Titanfall 2 VR  {value * 100:0}%";
                    });
                    mod = await RepoClient.Download(_titanfallRelease.url, _titanfallRelease.sha256, modProgress);
                }

                Status("Installing Titanfall 2 VR...");
                TitanfallModCard.BusyText = "Installing  0%";
                var installProgress = new Progress<double>(value =>
                {
                    TitanfallModCard.Progress = TitanfallDownloadShare + (1 - TitanfallDownloadShare) * value;
                    TitanfallModCard.BusyText = $"Installing  {value * 100:0}%";
                });
                await Task.Run(() => _titanfall.Install(northstar, mod, packagePath == null ? _titanfallChannel?.id : null, installProgress, custom: packagePath != null));
                Status($"Titanfall 2 VR v{_titanfall.Record.version} installed");
                PulseLaunch(true);
            }
            finally
            {
                TitanfallModCard.ShowProgress = false;
            }
        }

        // asks for admin once when the game is in a protected folder
        async Task EnsureTitanfallFolderAccess()
        {
            if (_titanfall.CanWriteGameFolder()) return;
            if (!await Confirm("Allow access to the game folder",
                $"Titanfall 2 VR needs to write to {_titanfall.GamePath}. Windows will ask for permission once.",
                "Continue", danger: false))
                throw new Exception("the game folder needs write access.");
            Status("Approve the Windows prompt to allow access to the game folder.");
            await Task.Run(() => _titanfall.GrantGameFolderAccess());
        }

        async void TitanfallUninstall_Click(object sender, RoutedEventArgs e)
        {
            if (!Ready()) return;
            if (!await Confirm("Uninstall Titanfall 2 VR", "Removes the TF2VR profile, renamed launcher, and files owned by this installer.", "Uninstall")) return;
            try
            {
                await EnsureTitanfallFolderAccess();
                _titanfall.Uninstall();
                Status("Titanfall 2 VR removed");
            }
            catch (Exception ex)
            {
                Status($"Titanfall 2 VR uninstall failed: {ex.Message}", true, ex);
            }
            RefreshTitanfallState();
            UpdateGameCards();
        }

        async void TitanfallEa_Click(object sender, RoutedEventArgs e)
        {
            if (!Platform.HasEaApp(_titanfall.GamePath))
            {
                Open(() =>
                {
                    Titanfall2Installer.LaunchFromSteam();
                    Status("Launching Titanfall 2 from Steam. Sign in to EA when asked, close the game, then press Refresh.");
                });
                return;
            }
            try
            {
                Platform.OpenEaApp(_titanfall.GamePath);
            }
            catch (Exception ex)
            {
                Status($"Couldn't open the EA app: {ex.Message}", true, ex);
                return;
            }
            if (!await Confirm("Sign in to EA app", "Sign in and stay signed in so Titanfall 2 VR can start without asking in VR.", "I'm signed in", danger: false)) return;
            _settings.Titanfall2EaSignedIn = true;
            _settings.Save();
            Status("EA app sign in confirmed");
            RefreshTitanfallState();
        }

        // the Launch theme glows while the button has the pulse class and is enabled
        void PulseLaunch(bool pulse) => LaunchButton.Classes.Set("pulse", pulse);

        async void LaunchNonVr_Click(object sender, RoutedEventArgs e)
        {
            PulseLaunch(false);
            if (!await PatchTexturesBeforeLaunch()) return;
            Launch(() => _bigWalk.PlayNonVr(), "Launching Big Walk in Non-VR mode", "");
        }

        const string VerifyGameFiles = "Verify Big Walk's game files in Steam before playing.";

        Task ShowVerifyGameFiles() => Confirm("Verify game files", "Big Walk VR unpacked the game's data. In Steam, right click Big Walk, then Properties > Installed Files > Verify integrity of game files before playing.", "OK", danger: false, cancelLabel: null);

        // game updates and verification restore data.unity3d
        async Task<bool> PatchTexturesBeforeLaunch()
        {
            if (!_bigWalk.NeedsTexturePatch) return true;
            OpenLaunchModal("Optimizing textures...", "One time after a game update. This can take a minute.", stoppable: false);
            try
            {
                ReportTexturePatch(await Task.Run(() => _bigWalk.PatchTextures()));
                return true;
            }
            catch (Exception ex)
            {
                Status($"Texture optimization failed: {ex.Message}", true, ex);
                return false;
            }
            finally
            {
                LaunchOverlay.IsVisible = false;
            }
        }

        // returns true when it reported a reason texture streaming is off
        bool ReportTexturePatch(TextureStreamingResult result)
        {
            if (result == TextureStreamingResult.NotEnoughDisk)
                Status("Texture streaming needs about 6 GB free on the Big Walk drive. It turns on at the next launch with enough space.", true);
            else if (result == TextureStreamingResult.UnsupportedGameVersion)
                Status("Texture streaming is off until Big Walk VR supports this game update.");
            else
                return false;
            return true;
        }

        async void Launch_Click(object sender, RoutedEventArgs e)
        {
            PulseLaunch(false);
            if (_selectedGame == SelectedGame.Titanfall2)
            {
                _titanfallLaunching = true;
                SetTitanfallBusy(true);
                try
                {
                    if (!Platform.EaSignInStep && !Platform.HasEaApp(_titanfall.GamePath))
                    {
                        Titanfall2Installer.LaunchFromSteam();
                        Status("Titanfall 2 starts normally once to install the EA app. Sign in to EA, close the game, then press Launch in VR again.");
                        return;
                    }
                    if (!await ConfirmLaunchPermissions(Platform.ElevatedApps())) return;
                    await EnsureTitanfallFolderAccess();
                    OpenLaunchModal("Launching Titanfall 2 VR...", Platform.Titanfall2LaunchHint, stoppable: false);
                    Status(Platform.EaSignInStep ? "Checking headset resolution..." : "Starting the EA app. Sign in if it asks, then Titanfall 2 starts.");
                    using (var monitor = await Task.Run(() => _titanfall.Play()))
                    {
                        Status("Starting Titanfall 2 VR...");
                        while (!Platform.HasTitanfall2Window())
                        {
                            if (monitor.HasExited) throw new Exception("Titanfall 2 didn't start. Create a crash report and share it on Discord.");
                            await Task.Delay(500);
                        }
                    }
                    Status("Titanfall 2 VR is running");
                }
                catch (Exception ex)
                {
                    Status($"Launch failed: {ex.Message}", true, ex);
                }
                finally
                {
                    LaunchOverlay.IsVisible = false;
                    _titanfallLaunching = false;
                    SetTitanfallBusy(false);
                }
                return;
            }

            if (!await PatchTexturesBeforeLaunch()) return;
            Launch(() => _bigWalk.Play(), "Launching Big Walk in VR", "Make sure your VR runtime is running and your headset is connected.");
        }

        Task<bool> ConfirmLaunchPermissions(string[] elevatedApps)
        {
            if (elevatedApps.Length == 0) return Task.FromResult(true);
            return Confirm("Detected apps running as admin", string.Join("\n", elevatedApps.Select(app => "• " + app))
                + "\n\nVR may not start. Turn off \"Run this program as an administrator\" in Properties > Compatibility, then restart these apps.",
                "Launch anyway", danger: false);
        }

        void Launch(Action launch, string title, string description)
        {
            try
            {
                launch();
                Status(title);
                ShowLaunchModal(title + "...", description);
            }
            catch (Exception ex)
            {
                Status($"Launch failed: {ex.Message}", true, ex);
            }
        }

        void OpenLaunchModal(string title, string description, bool stoppable)
        {
            LaunchTitle.Text = title;
            LaunchDescription.Text = description;
            LaunchDescription.IsVisible = !string.IsNullOrEmpty(description);
            GenPanel.IsVisible = false;
            LaunchStopButton.IsVisible = stoppable;
            LaunchOverlay.IsVisible = true;
        }

        void ShowLaunchModal(string title, string description)
        {
            StopWatcher();
            OpenLaunchModal(title, description, stoppable: true);
            _watcher = new GameStartupWatcher(_bigWalk.GamePath, new Progress<LaunchPhase>(OnLaunchPhase));
            _watcher.Start();
        }

        async void OnLaunchPhase(LaunchPhase phase)
        {
            switch (phase)
            {
                case LaunchPhase.Generating:
                    GenPanel.IsVisible = true;
                    GenCheck.IsVisible = false;
                    GenTitle.Text = "Doing one-time setup for this game version";
                    GenText.Text = "This can take a minute, please wait.";
                    GenText.IsVisible = true;
                    Status("BepInEx is doing one-time setup for this game version");
                    break;
                case LaunchPhase.GenerationDone:
                    GenCheck.IsVisible = true;
                    GenTitle.Text = "Setup complete";
                    GenText.IsVisible = false;
                    Status("One-time setup finished");
                    break;
                case LaunchPhase.Ready:
                    LaunchTitle.Text = "Big Walk is running";
                    LaunchDescription.IsVisible = false;
                    Status("Big Walk is running");
                    break;
                case LaunchPhase.Exited:
                    CloseLaunchModal();
                    Status("Big Walk closed");
                    break;
                case LaunchPhase.Crashed:
                    CloseLaunchModal();
                    Status("Big Walk may have crashed", true);
                    await PromptCrashReport("Big Walk may have crashed");
                    break;
            }
        }

        void CloseLaunchModal()
        {
            StopWatcher();
            LaunchOverlay.IsVisible = false;
        }

        void StopWatcher()
        {
            _watcher?.Stop();
            _watcher = null;
        }

        void LaunchStop_Click(object sender, RoutedEventArgs e)
        {
            _watcher?.StopGame();
            CloseLaunchModal();
            Status("Stopping Big Walk");
        }

        async void Refresh_Click(object sender, RoutedEventArgs e)
        {
            Status("Refreshing...");
            await Refresh();
        }

        void Channels_Click(object sender, RoutedEventArgs e)
        {
            var mod = (ModEntry)((Control)sender).DataContext;
            ShowChannels((Control)e.Source, mod.Available, mod.Channel?.id, false,
                channel => SelectChannel(channel, value => _settings.BigWalkChannel = value));
        }

        void TitanfallChannels_Click(object sender, RoutedEventArgs e)
        {
            var custom = _titanfall.Record?.custom == true;
            ShowChannels((Control)e.Source, _titanfallAvailable, _titanfallChannel?.id, custom, async channel =>
            {
                await SelectChannel(channel, value => _settings.Titanfall2Channel = value);
                if (custom) await InstallTitanfallPackage();
            }, Platform.InDashboard ? null : InstallTitanfallZip);
        }

        async Task SelectChannel(ModChannel channel, Action<string> select)
        {
            select(channel?.id);
            _settings.Save();
            Status(channel != null ? $"{channel.Title} selected" : "Stable selected");
            await Refresh();
        }

        async Task InstallTitanfallZip()
        {
            if (!Ready()) return;
            var files = await StorageProvider.OpenFilePickerAsync(new FilePickerOpenOptions
            {
                Title = "Install from ZIP",
                FileTypeFilter = new[] { new FilePickerFileType("Mod package") { Patterns = new[] { "*.zip" } } }
            });
            if (files.Count == 0) return;
            if (!await Confirm("Install custom build", "Only install from sources you trust.\n\nSelect a release to replace this custom build.", "Install", danger: false)) return;
            await InstallTitanfallPackage(files[0].TryGetLocalPath());
        }

        void ShowChannels(Control action, ManifestMod available, string current, bool custom, Func<ModChannel, Task> select, Func<Task> installZip = null)
        {
            var menu = CreateChannelMenu(available, current, custom, select, installZip);
            // right aligned under the chevron at the action's right edge
            menu.Placement = PlacementMode.BottomEdgeAlignedRight;
            menu.Open(action);
        }

        // custom installs check no channel
        ContextMenu CreateChannelMenu(ManifestMod available, string current, bool custom, Func<ModChannel, Task> select, Func<Task> installZip)
        {
            var menu = new ContextMenu { Theme = App.Resource<ControlTheme>("ChannelMenu") };
            if (available != null)
            {
                menu.Items.Add(ChannelItem($"Stable v{available.version}", "Recommended", !custom && current == null, () => select(null)));
                foreach (var channel in available.AvailableChannels)
                    menu.Items.Add(ChannelItem($"{channel.Title} v{channel.version}", channel.description, !custom && current == channel.id, () => select(channel)));
            }
            if (installZip != null)
            {
                var zip = PackageItem("Install from ZIP…", "Choose a custom build");
                zip.Click += async (sender, e) => await installZip();
                menu.Items.Add(zip);
            }
            return menu;
        }

        MenuItem PackageItem(string title, string detail)
        {
            var header = new StackPanel();
            header.Children.Add(new TextBlock { Text = title, FontSize = 12.5, FontWeight = FontWeight.SemiBold });
            if (!string.IsNullOrEmpty(detail))
                header.Children.Add(new TextBlock { Text = detail, FontSize = 11, Foreground = Brush("TextDim"), Margin = new Thickness(0, 1, 0, 0) });
            return new MenuItem { Header = header, Theme = App.Resource<ControlTheme>("ChannelMenuItem") };
        }

        MenuItem ChannelItem(string title, string detail, bool selected, Func<Task> select)
        {
            var item = PackageItem(title, detail);
            item.IsChecked = selected;
            item.Click += async (sender, e) =>
            {
                if (selected) return;
                await select();
            };
            return item;
        }

        async void ChangeGamePath_Click(object sender, RoutedEventArgs e)
        {
            if (await PromptGamePath()) await Refresh();
        }

        async Task<bool> PromptGamePath()
        {
            var titanfall = _selectedGame == SelectedGame.Titanfall2;
            var current = titanfall ? (_titanfall.HasGame ? _titanfall.GamePath : null) : HasGame ? _bigWalk.GamePath : null;
            var folders = await StorageProvider.OpenFolderPickerAsync(new FolderPickerOpenOptions
            {
                Title = titanfall ? "Select the Titanfall 2 game folder" : "Select the Big Walk game folder",
                SuggestedStartLocation = current != null ? await StorageProvider.TryGetFolderFromPathAsync(current) : null
            });
            if (folders.Count == 0) return false;

            try
            {
                if (titanfall) _titanfall.SetGamePath(folders[0].TryGetLocalPath());
                else _bigWalk.SetGamePath(folders[0].TryGetLocalPath());
                Status($"Game folder set to {(titanfall ? _titanfall.GamePath : _bigWalk.GamePath)}");
                return true;
            }
            catch (Exception ex)
            {
                Status(ex.Message, true, ex);
                return false;
            }
        }

        void OpenGameFolder_Click(object sender, RoutedEventArgs e) => Open(() =>
            Platform.OpenFolder(_selectedGame == SelectedGame.Titanfall2 ? _titanfall.GamePath : _bigWalk.GamePath));

        void TitanfallSaves_Click(object sender, RoutedEventArgs e) =>
            ShowTitanfallSaves(Platform.Titanfall2AppData(_titanfall.GamePath));

        void ShowTitanfallSaves(string localAppData)
        {
            TitanfallVrSaveStatus.Text = SaveStatusText(Titanfall2Installer.GetCampaignSaveStatus(Titanfall2Installer.SaveDirectory(localAppData)));
            InstallerView.IsEnabled = false;
            TitanfallSavesOverlay.IsVisible = true;
            TitanfallSavesCloseButton.Focus();
        }

        void CloseTitanfallSaves_Click(object sender, RoutedEventArgs e)
        {
            TitanfallSavesOverlay.IsVisible = false;
            InstallerView.IsEnabled = true;
            TitanfallSavesButton.Focus();
        }

        void Changelog_Click(object sender, RoutedEventArgs e)
        {
            var mod = (ModEntry)((Control)sender).DataContext;
            ShowChangelog((Control)sender, mod.Available, mod.Name, mod.InstalledVersion, mod.Remote.version,
                mod.CanUpdate && !mod.Busy ? mod.UpdateLabel : null, () => InstallMod(mod));
        }

        void Repository_Click(object sender, RoutedEventArgs e)
        {
            var mod = (ModEntry)((Control)sender).DataContext;
            Open(() => Platform.OpenUrl(mod.Remote.repository));
        }

        // null updateLabel hides the update action
        void ShowChangelog(Control source, ManifestMod available, string name, string installedVersion, string latestVersion, string updateLabel, Func<Task> update)
        {
            _changelogLink = source;
            _changelogUpdate = update;
            ChangelogTitle.Text = $"{name} changelog";
            ChangelogSubtitle.Text = installedVersion == null ? $"Latest v{latestVersion}"
                : updateLabel != null ? $"v{installedVersion} → v{latestVersion}" : $"Installed v{installedVersion}";
            ChangelogList.ItemsSource = available.Changelog(installedVersion);
            ChangelogUpdateButton.Content = updateLabel;
            ChangelogUpdateButton.IsVisible = updateLabel != null;
            InstallerView.IsEnabled = false;
            ChangelogOverlay.IsVisible = true;
            ChangelogCloseButton.Focus();
        }

        void CloseChangelog()
        {
            ChangelogOverlay.IsVisible = false;
            InstallerView.IsEnabled = true;
            _changelogLink.Focus();
        }

        void CloseChangelog_Click(object sender, RoutedEventArgs e) => CloseChangelog();

        async void ChangelogUpdate_Click(object sender, RoutedEventArgs e)
        {
            CloseChangelog();
            await _changelogUpdate();
        }

        static string SaveStatusText(CampaignSaveStatus status) =>
            status == CampaignSaveStatus.Available ? "Save found" : status == CampaignSaveStatus.Missing ? "No save" : "Incomplete save";

        void OpenTitanfallSaves_Click(object sender, RoutedEventArgs e) => Open(() =>
        {
            var path = Titanfall2Installer.SaveDirectory(Platform.Titanfall2AppData(_titanfall.GamePath));
            Directory.CreateDirectory(path);
            Platform.OpenFolder(path);
        });

        void OpenModLogs_Click(object sender, RoutedEventArgs e) => Open(() =>
        {
            var log = Path.Combine(_bigWalk.GamePath, "BepInEx", "LogOutput.log");
            if (File.Exists(log)) Platform.OpenFile(log);
            else Platform.OpenFolder(Path.Combine(_bigWalk.GamePath, "BepInEx"));
        });

        void OpenDiscord_Click(object sender, RoutedEventArgs e) => Open(() => Platform.OpenUrl(DiscordUrl));
        async void UninstallApp_Click(object sender, RoutedEventArgs e)
        {
            if (!await Confirm("Uninstall CircuitLord's VR Mod Installer?", "Installed mods stay in your games. Afterwards, remove it from your Steam library with Manage > Remove non-Steam game.", "Uninstall")) return;
            Platform.UninstallApp();
        }

        async void OpenSupport_Click(object sender, RoutedEventArgs e)
        {
            // let the confetti show before the browser takes focus
            await Task.Delay(300);
            Open(() => Platform.OpenUrl(SupportUrl));
        }
        void OpenRepo_Click(object sender, RoutedEventArgs e) => Open(() => Platform.OpenUrl(RepoUrl));
        async void CreateCrashReport_Click(object sender, RoutedEventArgs e)
        {
            if (_selectedGame == SelectedGame.Titanfall2)
                await PromptCrashReport("Create crash report", "latest session logs and saved crash diagnostics", () => CrashReportService.CreateTitanfall(_titanfall.GamePath));
            else await PromptCrashReport("Create crash report");
        }

        Task PromptCrashReport(string title) => PromptCrashReport(title, "the BepInEx and Unity logs and saved crash diagnostics", () => CrashReportService.Create(_bigWalk.GamePath));

        async Task PromptCrashReport(string title, string contents, Func<string> create)
        {
            if (!await Confirm(title,
                $"Create a ZIP containing {contents}. Logs may contain personal or device details, so review them before sharing.",
                "Create report", false)) return;

            try
            {
                Platform.RevealFile(create());
                Status("Crash report created on the Desktop.");
                if (await Confirm("Crash report ready",
                    "The ZIP is selected in Explorer. You can send it in the #support channel on the Discord.",
                    "Open Discord", false)) Platform.OpenUrl(DiscordUrl);
            }
            catch (Exception ex)
            {
                Status($"Couldn't create the crash report: {ex.Message}", true, ex);
            }
        }

        void Open(Action action)
        {
            try { action(); }
            catch (Exception ex) { Status($"Couldn't open that: {ex.Message}", true, ex); }
        }

        async void SelfUpdate_Click(object sender, RoutedEventArgs e)
        {
            if (_selfUpdate == null) return;
            SelfUpdateButton.IsEnabled = false;
            SelfUpdateButton.Content = "Updating...";
            try
            {
                Status("Downloading installer update...");
                await SelfUpdater.ApplyUpdate(_selfUpdate);
                Close();
            }
            catch (Exception ex)
            {
                SelfUpdateButton.IsEnabled = true;
                SelfUpdateButton.Content = "Update now";
                Status($"Installer update failed: {ex.Message}", true);
            }
        }

        // IsCheckedChanged also fires for the pill that was unchecked
        void Nav_Checked(object sender, RoutedEventArgs e)
        {
            // the group unchecks the previous pill after this event, so go by the sender
            var nav = (RadioButton)sender;
            if (nav.IsChecked != true) return;
            InstallView.IsVisible = nav == NavInstall;
            NewsView.IsVisible = nav == NavNews;
            AddonsView.IsVisible = nav == NavAddons;
            LogsView.IsVisible = nav == NavLogs;
            if (nav == NavNews) MarkNewsSeen();
        }

        void MarkNewsSeen()
        {
            var seen = News(_selectedGame).Select(item => item.Key).ToList();
            if (_selectedGame == SelectedGame.BigWalk) _settings.BigWalkSeenNews = seen;
            else _settings.Titanfall2SeenNews = seen;
            _settings.Save();
            RefreshNewsState();
        }

        void NewsTeaser_Click(object sender, RoutedEventArgs e) => NavNews.IsChecked = true;

        void TextLink_Click(object sender, RoutedEventArgs e) => Open(() => Platform.OpenUrl(((LinkRun)e.Source).Uri.AbsoluteUri));

        void NewsScroll_ScrollChanged(object sender, ScrollChangedEventArgs e)
        {
            var scroll = (ScrollViewer)sender;
            NewsTopFade.IsVisible = scroll.Offset.Y > 0;
            NewsBottomFade.IsVisible = scroll.Offset.Y < scroll.Extent.Height - scroll.Viewport.Height;
        }

        void AcknowledgeAddons_Click(object sender, RoutedEventArgs e)
        {
            _settings.AddonsAcknowledged = true;
            _settings.Save();
            RefreshTitanfallState();
        }

        TaskCompletionSource<bool> _confirm;

        Task<bool> Confirm(string title, string text, string okLabel, bool danger = true, string cancelLabel = "Cancel")
        {
            if (_confirm != null) return Task.FromResult(false);
            ConfirmTitle.Text = title;
            ConfirmText.Text = text;
            ConfirmOk.Content = okLabel;
            ConfirmCancel.Content = cancelLabel;
            ConfirmCancel.IsVisible = cancelLabel != null;
            ConfirmOk.Theme = App.Resource<ControlTheme>(danger ? "Danger" : "Primary");
            ConfirmOverlay.IsVisible = true;
            _confirm = new TaskCompletionSource<bool>();
            return _confirm.Task;
        }

        void CloseConfirm(bool result)
        {
            ConfirmOverlay.IsVisible = false;
            var confirm = _confirm;
            _confirm = null;
            confirm?.TrySetResult(result);
        }

        void ConfirmOk_Click(object sender, RoutedEventArgs e) => CloseConfirm(true);
        void ConfirmCancel_Click(object sender, RoutedEventArgs e) => CloseConfirm(false);

        void Window_PreviewKeyDown(object sender, KeyEventArgs e)
        {
            if (e.Key != Key.Escape) return;
            if (_confirm != null)
            {
                CloseConfirm(false);
                e.Handled = true;
                return;
            }
            if (TitanfallSavesOverlay.IsVisible)
            {
                CloseTitanfallSaves_Click(sender, e);
                e.Handled = true;
                return;
            }
            if (ChangelogOverlay.IsVisible)
            {
                CloseChangelog();
                e.Handled = true;
                return;
            }
            if (_selectedGame != SelectedGame.None && !LaunchOverlay.IsVisible)
            {
                ShowGameSelection();
                e.Handled = true;
            }
        }

        // the caption drags the window like a native title bar, also under the overlays
        void Window_PointerPressed(object sender, PointerPressedEventArgs e)
        {
            if (e.GetPosition(this).Y < CaptionHeight && e.GetCurrentPoint(this).Properties.IsLeftButtonPressed) BeginMoveDrag(e);
        }

        void Minimize_Click(object sender, RoutedEventArgs e) => WindowState = WindowState.Minimized;
        void Close_Click(object sender, RoutedEventArgs e) => Close();

        // errors open the logs tab so they're never hidden
        void Status(string text, bool error = false, Exception exception = null)
        {
            Log.Write((error ? "error: " : "") + text + (exception != null ? Environment.NewLine + exception : ""));
            if (error) NavLogs.IsChecked = true;
            _logs.Add(new LogEntry { Time = DateTime.Now.ToString("HH:mm:ss"), Message = text, IsError = error });
            LogsView.ScrollToEnd();
        }
    }
}
