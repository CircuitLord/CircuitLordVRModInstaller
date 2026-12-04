using System;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Text;
using System.Reflection;
using System.Threading.Tasks;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Documents;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Interactivity;
using Avalonia.Layout;
using Avalonia.Styling;
using Avalonia.VisualTree;
using BigWalkVRInstaller;
using BigWalkVRInstaller.Installers;
using BigWalkVRInstaller.Services;

namespace InstallerValidation
{
    static class Program
    {

        [STAThread]
        static int Main(string[] args) => args.Length == 0 ? Validate() : args[0] == "apply" ? FakeAssetPatcher(args) : args[0] == "texture-streaming" ? PatchGameTextures(args[1]) : FakeMonitor(args);

        // manual run against a real Big Walk install
        static int PatchGameTextures(string game)
        {
            var timer = System.Diagnostics.Stopwatch.StartNew();
            Console.WriteLine($"{TextureStreamingPatcher.Apply(game)} in {timer.Elapsed.TotalSeconds:0.0} s");
            return 0;
        }

        static int FakeMonitor(string[] args)
        {
            File.WriteAllLines(Path.Combine(args[0], "monitor-launch.txt"), args);
            File.WriteAllText(Path.Combine(args[0], "monitor-started"), "");
            return 0;
        }

        // the installer runs this exe as the package's asset patcher, a fail-assets file in the game folder makes it fail
        static int FakeAssetPatcher(string[] args)
        {
            if (args[0] != "apply" || !File.Exists(Path.Combine(args[2], "manifest.json"))) return 2;
            if (File.Exists(Path.Combine(args[1], "fail-assets")))
            {
                Console.Error.WriteLine("game file differs");
                return 1;
            }
            Console.WriteLine("progress 1 4");
            Console.WriteLine("progress 4 4");
            var output = Path.Combine(args[3], "mods", "Titanfall2VR.Cockpit", "mod", "patched.txt");
            Directory.CreateDirectory(Path.GetDirectoryName(output));
            File.WriteAllText(output, "patched");
            return 0;
        }

        // records reports synchronously, unlike Progress<T>
        sealed class ProgressLog : IProgress<double>
        {
            public readonly System.Collections.Generic.List<double> Values = new System.Collections.Generic.List<double>();
            public void Report(double value) => Values.Add(value);
        }

        static int Validate()
        {
            var root = Path.Combine(Path.GetTempPath(), "CircuitLordInstallerValidation-" + Guid.NewGuid().ToString("N"));
            try
            {
                AppBuilder.Configure<App>().UseHeadless(new AvaloniaHeadlessPlatformOptions()).SetupWithoutStarting();
                // blocking waits below would deadlock on continuations posted to the idle dispatcher, as WPF never installed its context here
                System.Threading.SynchronizationContext.SetSynchronizationContext(null);
                ValidateProgressBar();
                ValidateSupportFooter();
                ValidateSaveModal(root);
                ValidateLaunchPermissions();
                ValidateChannelMenu();
                ValidateDownloadListErrors();
                ValidateNorthstarCache(root);
                Directory.CreateDirectory(Path.Combine(root, "R2Northstar"));
                File.WriteAllText(Path.Combine(root, "Titanfall2.exe"), "game");
                File.WriteAllText(Path.Combine(root, "NorthstarLauncher.exe"), "standard-launcher");
                File.WriteAllText(Path.Combine(root, "R2Northstar", "Northstar.dll"), "standard-profile");

                ValidateTextureStreaming(root);
                ValidateManifestChannels();
                ValidateSelfUpdate();
                ValidateChangelog();
                ValidateNews();
                ValidateLinkText();

                var profile = Path.Combine(root, "TF2VR");
                var userFile = Path.Combine(profile, "save_data", "user.json");
                Directory.CreateDirectory(Path.GetDirectoryName(userFile));
                File.WriteAllText(userFile, "user-data");
                File.WriteAllText(Path.Combine(profile, "Northstar.dll"), "untracked-profile");
                File.WriteAllText(Path.Combine(root, "Titanfall2VRLauncher.exe"), "untracked-launcher");

                var documents = Path.Combine(root, "Documents");
                var defaultProfile = Path.Combine(documents, "Respawn", "Titanfall2", "profile");
                var localAppData = Path.Combine(root, "Local");
                var saveDirectory = Titanfall2Installer.SaveDirectory(localAppData);
                Assert(saveDirectory == Path.Combine(localAppData, "Respawn", "Titanfall2_VR"), "wrong save directory");
                var vrProfile = Path.Combine(saveDirectory, "profile");
                var fnfSave = Path.Combine(documents, "Respawn", "Titanfall2_fnf", "profile", "savegames", "savegame.sav");
                Directory.CreateDirectory(Path.GetDirectoryName(fnfSave));
                File.WriteAllText(fnfSave, "other-mod-progress");
                Directory.CreateDirectory(Path.Combine(defaultProfile, "savegames"));
                File.WriteAllText(Path.Combine(defaultProfile, "savegames", "savegame.sav"), "default-checkpoint");
                File.WriteAllText(Path.Combine(defaultProfile, "profile.cfg"), "campaign-unlocks");

                var installer = new Titanfall2Installer(new AppSettings { Titanfall2Path = root });
                var user = System.Security.Principal.WindowsIdentity.GetCurrent().User.Value;
                Icacls(root, $"/inheritance:r /grant:r *{user}:(OI)(CI)RX *S-1-5-18:(OI)(CI)F");
                Assert(!installer.CanWriteGameFolder(), "protected game folder was reported writable");
                // the elevated step's own code, the test folder's owner can change its access without admin
                Platform.ApplyFolderAccess(root, user);
                Assert(installer.CanWriteGameFolder(), "unlocked game folder was reported read only");
                File.AppendAllText(Path.Combine(root, "R2Northstar", "Northstar.dll"), "");
                var progress = new ProgressLog();
                installer.Install(NorthstarPackage("vr-launcher-v1", true), ModPackage("vr-plugin-v1", "0.1.0"), null, progress);
                Assert(installer.Record.version == "0.1.0", "package version not recorded");
                Assert(progress.Values.Contains(0.2) && progress.Values.Last() == 1, "install progress missed asset building or completion: " + string.Join(", ", progress.Values));
                Assert(progress.Values.Zip(progress.Values.Skip(1), (previous, next) => next >= previous).All(rising => rising), "install progress went backwards");

                Assert(File.ReadAllText(Path.Combine(root, "NorthstarLauncher.exe")) == "standard-launcher", "standard launcher changed");
                Assert(File.ReadAllText(Path.Combine(root, "R2Northstar", "Northstar.dll")) == "standard-profile", "standard profile changed");
                Assert(File.ReadAllText(Path.Combine(root, "Titanfall2VRLauncher.exe")) == "vr-launcher-v1", "renamed launcher missing");
                Assert(File.ReadAllText(Path.Combine(root, "TF2VR", "Northstar.dll")) == "vr-profile", "VR profile missing");
                Assert(File.ReadAllText(Path.Combine(root, "TF2VR", "plugins", "Titanfall2VR.dll")) == "vr-plugin-v1", "VR plugin missing");
                Assert(File.ReadAllText(userFile) == "user-data", "untracked user file changed during adoption");

                Assert(!Directory.Exists(saveDirectory), "install created a VR save");
                Directory.CreateDirectory(Path.Combine(vrProfile, "savegames"));
                File.WriteAllText(Path.Combine(vrProfile, "savegames", "savegame.sav"), "vr-progress");
                Assert(File.ReadAllText(Path.Combine(defaultProfile, "savegames", "savegame.sav")) == "default-checkpoint", "default checkpoint changed");
                Assert(File.ReadAllText(Path.Combine(defaultProfile, "profile.cfg")) == "campaign-unlocks", "default profile changed");

                Assert(installer.IsInstalled, "complete VR package was not recognized");
                ValidateOptionalTitanfallUpdate(root, installer);
                Assert(File.Exists(Path.Combine(root, "TF2VR", "tools", "xr_probe.exe")), "diagnostic probe missing");
                Assert(File.Exists(Path.Combine(root, "TF2VR", "tools", "crash_monitor.exe")), "crash monitor missing");
                var replacedDirectX = Path.Combine(root, "bin", "x64_retail", "dxgi.dll");
                Directory.CreateDirectory(Path.GetDirectoryName(replacedDirectX));
                File.WriteAllText(replacedDirectX, "reshade");
                var replacementError = "";
                try { installer.Play(); }
                catch (Exception ex) { replacementError = ex.Message; }
                Assert(replacementError.Contains(replacedDirectX) && !File.Exists(Path.Combine(profile, "monitor-started")), "launch ignored a replaced DirectX file: " + replacementError);
                var launcherLog = Path.Combine(profile, "launcher.txt");
                Assert(File.ReadAllText(launcherLog).Contains("launch_error=Exception"), "blocked launch error was not logged");
                File.Delete(replacedDirectX);
                var monitorPath = Path.Combine(profile, "tools", "crash_monitor.exe");
                File.Move(monitorPath, monitorPath + ".disabled");
                try { installer.Play(); }
                catch (System.ComponentModel.Win32Exception) { }
                Assert(File.ReadAllText(launcherLog).Contains("win32_error=2"), "Windows launch error was not logged");
                File.Move(monitorPath + ".disabled", monitorPath);
                installer.Play();
                var launchLog = File.ReadAllText(launcherLog);
                Assert(launchLog.Contains("monitor_started pid=") && launchLog.Contains("binary=TF2VR/Northstar.dll exists=True") && !launchLog.Contains("launch_error="), "launch diagnostics missing or stale");
                Assert(System.Threading.SpinWait.SpinUntil(() => File.Exists(Path.Combine(profile, "monitor-started")), 5000), "Play did not launch the crash monitor");
                var monitored = File.ReadAllLines(Path.Combine(profile, "monitor-launch.txt"));
                Assert(monitored[0] == profile && monitored[1] == Path.Combine(root, "Titanfall2VRLauncher.exe"), "Play bypassed crash capture");
                Assert(!File.Exists(Path.Combine(profile, "tools", "xr_views.json")), "Play still used probe dimensions");
                Assert(File.Exists(Path.Combine(root, "TF2VR", "mods", "Titanfall2VR.Cockpit", "mod.json")), "cockpit assets missing");
                Assert(File.ReadAllText(Path.Combine(root, "TF2VR", "mods", "Titanfall2VR.Cockpit", "mod", "patched.txt")) == "patched", "patched game assets missing");
                Assert(!File.Exists(Path.Combine(root, "TF2VR", "tools", "asset_patcher.exe")), "asset patcher was installed");
                foreach (var license in new[] { "LICENSE.txt", "THIRD_PARTY_NOTICES.md", Path.Combine("licenses", "OpenXR.txt") })
                    Assert(File.Exists(Path.Combine(root, "TF2VR", license)), license + " missing");
                var launch = Titanfall2Installer.CreateLaunchInfo(root);
                Assert(launch.FileName == Path.Combine(root, "TF2VR", "tools", "crash_monitor.exe"), "launch bypassed crash capture");
                Assert(launch.Arguments == "\"" + profile + "\" \"" + Path.Combine(root, "Titanfall2VRLauncher.exe")
                    + "\" -profile=TF2VR -windowed -w 1280 -h 720 +sound_without_focus 1 +mat_vsync_mode 0", "wrong monitored launch arguments");
                Assert(launch.EnvironmentVariables["TF2VR_OPENXR"] == "1", "OpenXR was not enabled");
                Assert(!launch.EnvironmentVariables.ContainsKey("TF2VR_DEV_SESSION"), "development session inherited");
                Assert(!launch.EnvironmentVariables.ContainsKey("XR_RUNTIME_JSON"), "runtime override inherited");
                Assert(!launch.UseShellExecute, "VR environment cannot reach launcher");
                Assert(launch.WorkingDirectory == root, "wrong working directory");

                var failFlag = Path.Combine(root, "fail-assets");
                File.WriteAllText(failFlag, "");
                var patchFailed = false;
                try { installer.Install(NorthstarPackage("vr-launcher-v2", false), ModPackage("vr-plugin-v2", "0.2.0"), "beta", new ProgressLog()); }
                catch (Exception ex) { patchFailed = ex.Message.Contains("game file differs"); }
                Assert(patchFailed, "asset patch failure did not stop the install");
                Assert(installer.Record.version == "0.1.0", "failed install recorded a version");
                Assert(File.ReadAllText(Path.Combine(root, "Titanfall2VRLauncher.exe")) == "vr-launcher-v1", "failed install changed the launcher");
                Assert(File.ReadAllText(Path.Combine(root, "TF2VR", "plugins", "Titanfall2VR.dll")) == "vr-plugin-v1", "failed install changed the plugin");
                File.Delete(failFlag);

                installer.Install(NorthstarPackage("vr-launcher-v2", false), ModPackage("vr-plugin-v2", "0.2.0"), "beta", new ProgressLog());
                Assert(installer.Record.version == "0.2.0", "updated package version not recorded");
                Assert(!File.Exists(Path.Combine(root, "TF2VR", "plugins", "ranim.dll")), "stale owned file survived update");
                Assert(File.ReadAllText(userFile) == "user-data", "user file changed during update");
                Assert(installer.Record.channel == "beta", "beta channel was not recorded");
                Assert(File.ReadAllText(Path.Combine(vrProfile, "savegames", "savegame.sav")) == "vr-progress", "update changed VR progress");

                ValidateCustomInstall(root, installer);
                ValidateTitanfallAddon(root, installer);

                var logs = Path.Combine(root, "TF2VR", "logs");
                var diagnostics = Path.Combine(root, "TF2VR", "plugins", "Titanfall2VR-data");
                Directory.CreateDirectory(logs);
                Directory.CreateDirectory(diagnostics);
                File.WriteAllText(Path.Combine(logs, "nslog-test.txt"), "northstar-log");
                File.WriteAllText(Path.Combine(logs, "nsdump-test.dmp"), "minidump");
                File.WriteAllText(Path.Combine(diagnostics, "engine.txt"), "engine-log");
                File.WriteAllText(Path.Combine(diagnostics, "events.txt"), "events");
                var frameLogs = Directory.CreateDirectory(Path.Combine(root, "TF2VR", "frame")).FullName;
                File.WriteAllText(Path.Combine(frameLogs, "launch.log"), "waiting for the EA app to sign in");
                File.WriteAllText(Path.Combine(frameLogs, "ea_run.log"), "ea-log");
                var report = CrashReportService.CreateTitanfall(root, root);
                using (var archive = ZipFile.OpenRead(report))
                {
                    Assert(archive.GetEntry("Northstar/nslog-test.txt") != null, "Northstar log missing from crash report");
                    Assert(archive.GetEntry("Northstar/nsdump-test.dmp") == null, "Northstar memory dump was packaged");
                    Assert(archive.GetEntry("Titanfall2VR/engine.txt") != null, "engine log missing from crash report");
                    Assert(archive.GetEntry("report.json") != null, "crash metadata missing from report");
                    Assert(archive.GetEntry("Launcher/launcher.txt") != null, "launcher log missing from report");
                    Assert(archive.GetEntry("Frame/launch.log") != null && archive.GetEntry("Frame/ea_run.log") != null, "Steam Frame launcher logs missing from report");
                }

                ValidateCrashCaptureReport(root, profile);
                ValidateBigWalkCrashReport(root);

                installer.Uninstall();
                Assert(!File.Exists(Path.Combine(root, "Titanfall2VRLauncher.exe")), "renamed launcher survived uninstall");
                Assert(!File.Exists(Path.Combine(root, "TF2VR", "Northstar.dll")), "VR profile survived uninstall");
                Assert(!File.Exists(Path.Combine(root, "TF2VR", "tools", "xr_probe.exe")), "probe survived uninstall");
                Assert(!File.Exists(Path.Combine(root, "TF2VR", "tools", "crash_monitor.exe")), "monitor survived uninstall");
                Assert(!File.Exists(Path.Combine(root, "TF2VR", "mods", "Titanfall2VR.Cockpit", "mod.json")), "cockpit survived uninstall");
                Assert(!File.Exists(Path.Combine(root, "TF2VR", "mods", "Titanfall2VR.Cockpit", "mod", "patched.txt")), "patched game assets survived uninstall");
                Assert(!File.Exists(Path.Combine(root, "TF2VR", "licenses", "OpenXR.txt")), "licenses survived uninstall");
                Assert(!File.Exists(Path.Combine(root, "TF2VR", "plugins", "Addon.dll")) && OwnedFileStore.Read(root, "Addon") == null, "addon survived uninstall");
                Assert(File.ReadAllText(userFile) == "user-data", "user file changed during uninstall");
                Assert(File.ReadAllText(Path.Combine(vrProfile, "savegames", "savegame.sav")) == "vr-progress", "uninstall changed VR progress");
                Assert(File.ReadAllText(Path.Combine(root, "NorthstarLauncher.exe")) == "standard-launcher", "standard launcher changed after uninstall");
                Assert(File.ReadAllText(Path.Combine(root, "R2Northstar", "Northstar.dll")) == "standard-profile", "standard profile changed after uninstall");

                installer.Install(NorthstarPackage("vr-launcher-v3", false), ModPackage("vr-plugin-v3", "0.3.0"), null, new ProgressLog());
                Assert(installer.IsInstalled, "VR package was not recognized after reinstall");
                Assert(File.ReadAllText(Path.Combine(root, "TF2VR", "plugins", "Titanfall2VR.dll")) == "vr-plugin-v3", "reinstalled VR plugin missing");
                Assert(File.ReadAllText(userFile) == "user-data", "user file changed during reinstall");

                Assert(File.ReadAllText(Path.Combine(defaultProfile, "profile.cfg")) == "campaign-unlocks", "reinstall changed the default profile");
                Assert(File.ReadAllText(fnfSave) == "other-mod-progress", "FNF campaign progress changed");
                Assert(File.ReadAllText(Path.Combine(vrProfile, "savegames", "savegame.sav")) == "vr-progress", "reinstall changed campaign progress");
                Console.WriteLine("validated Northstar cache, TF2VR install, install progress, asset patching and its failure, save isolation, updates, crash reports, uninstall, and reinstall");
                return 0;
            }
            catch (Exception ex)
            {
                Console.Error.WriteLine(ex);
                return 1;
            }
            finally
            {
                if (Directory.Exists(root)) Directory.Delete(root, true);
            }
        }

        // the themed bar fills in proportion to its value
        static void ValidateProgressBar()
        {
            var bar = new ProgressBar { Theme = App.Resource<ControlTheme>("Progress"), Width = 200 };
            var host = new Window { Content = bar };
            host.Show();
            foreach (var value in new[] { 0.25, 0.5, 1 })
            {
                bar.Value = value;
                bar.UpdateLayout();
                var fill = bar.GetVisualDescendants().OfType<Border>().Single(border => border.Name == "PART_Indicator").Bounds.Width;
                Assert(Math.Abs(fill - 200 * value) < 0.5, $"progress bar filled {fill} of 200 at {value}");
            }
            host.Close();
        }

        // the saves modal reports the VR save and opens its folder, with no base game import
        // the URL refuses connections, so only cache hits succeed
        static void ValidateNorthstarCache(string root)
        {
            const string url = "https://127.0.0.1:1/Northstar.zip";
            var cache = Titanfall2Installer.NorthstarCache(Path.Combine(root, "Local"));
            var package = Encoding.UTF8.GetBytes("northstar-package");
            var sha256 = RepoClient.Sha256(package);
            Directory.CreateDirectory(cache);
            File.WriteAllBytes(Path.Combine(cache, sha256 + ".zip"), package);
            var progress = new ProgressLog();
            Assert(RepoClient.CachedDownload(url, sha256, cache, progress).GetAwaiter().GetResult().SequenceEqual(package), "cached Northstar was not reused");
            Assert(progress.Values.SequenceEqual(new[] { 1.0 }), "cached Northstar did not complete its progress");

            File.WriteAllText(Path.Combine(cache, sha256 + ".zip"), "corrupt");
            var downloaded = false;
            try { RepoClient.CachedDownload(url, sha256, cache).GetAwaiter().GetResult(); }
            catch (System.Net.Http.HttpRequestException) { downloaded = true; }
            Assert(downloaded, "corrupt cached Northstar was reused");
            Directory.Delete(cache, true);
        }

        static void ValidateLaunchPermissions()
        {
            var previous = Environment.GetEnvironmentVariable(Platform.TestElevatedAppsEnvironment);
            Environment.SetEnvironmentVariable(Platform.TestElevatedAppsEnvironment, null);
            try
            {
                using (var current = System.Diagnostics.Process.GetCurrentProcess())
                using (var identity = System.Security.Principal.WindowsIdentity.GetCurrent())
                {
                    var principal = new System.Security.Principal.WindowsPrincipal(identity);
                    var elevated = principal.IsInRole(System.Security.Principal.WindowsBuiltInRole.Administrator);
                    Assert(Platform.IsElevated(current.Id) == elevated, "process elevation differs from its Windows token");
                    Assert(Platform.ElevatedApps().Contains("Installer") == elevated, "app check missed the installer's elevation");
                }

                Environment.SetEnvironmentVariable(Platform.TestElevatedAppsEnvironment, "Steam, EA app");
                Assert(Platform.ElevatedApps().SequenceEqual(new[] { "Steam", "EA app" }), "test elevation override was not applied");
                Environment.SetEnvironmentVariable(Platform.TestElevatedAppsEnvironment, null);

                var window = new MainWindow();
                var confirm = typeof(MainWindow).GetMethod("ConfirmLaunchPermissions", BindingFlags.Instance | BindingFlags.NonPublic);
                var overlay = window.FindControl<Border>("ConfirmOverlay");
                var normal = (Task<bool>)confirm.Invoke(window, new object[] { Array.Empty<string>() });
                Assert(normal.IsCompleted && normal.Result && !overlay.IsVisible, "normal launch displayed a permissions warning");
                var cancel = window.FindControl<Button>("ConfirmCancel");
                var launch = window.FindControl<Button>("ConfirmOk");
                var cases = new[] { new[] { "Installer" }, new[] { "Steam" }, new[] { "EA app" }, new[] { "Steam", "EA app" }, new[] { "Installer", "Steam", "EA app" } };
                for (var i = 0; i < cases.Length; i++)
                {
                    var pending = (Task<bool>)confirm.Invoke(window, new object[] { cases[i] });
                    Assert(!pending.IsCompleted && overlay.IsVisible, "elevated launch did not display a warning");
                    Assert(window.FindControl<TextBlock>("ConfirmTitle").Text == "Detected apps running as admin", "permissions warning title changed");
                    var text = window.FindControl<TextBlock>("ConfirmText").Text;
                    Assert(text.StartsWith(string.Join("\n", cases[i].Select(app => "• " + app)) + "\n\n"), "permissions warning did not list affected apps");
                    Assert(text.Contains("Properties > Compatibility"), "permissions warning missed the fix");
                    Assert(launch.Theme == window.FindResource("Primary"), "permissions warning changed the standard confirm style");
                    Assert((string)launch.Content == "Launch anyway" && (string)cancel.Content == "Cancel", "permissions warning changed its actions");
                    cancel.RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
                    Assert(!pending.Result && !overlay.IsVisible, "cancel did not stop the elevated launch");
                    pending = (Task<bool>)confirm.Invoke(window, new object[] { cases[i] });
                    launch.RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
                    Assert(pending.Result && !overlay.IsVisible, "launch anyway did not allow the elevated launch");
                }
                window.Close();
                Console.WriteLine("validated Windows process elevation, test override, silent normal launches, permissions warnings, cancel and launch anyway");
            }
            finally { Environment.SetEnvironmentVariable(Platform.TestElevatedAppsEnvironment, previous); }
        }

        static void ValidateDownloadListErrors()
        {
            var socket = new System.Net.Sockets.SocketException((int)System.Net.Sockets.SocketError.HostNotFound);
            var dns = new System.Net.WebException("The remote name could not be resolved.", socket, System.Net.WebExceptionStatus.NameResolutionFailure, null);
            var request = new System.Net.Http.HttpRequestException("An error occurred while sending the request.", dns);
            var details = RepoClient.DescribeError(request);
            Assert(details.Contains($"HttpRequestException (0x{request.HResult:X8})") && details.Contains(request.Message), "request error lost its type, code or message");
            Assert(details.Contains("[network: NameResolutionFailure]"), "request error lost its DNS status");
            Assert(details.Contains("SocketException") && details.Contains("[Windows error: 11001]"), "request error lost its underlying socket code");
            Assert(details.Split(new[] { Environment.NewLine }, StringSplitOptions.None).Length == 3, "request error lost part of its exception chain");

            var certificate = new System.ComponentModel.Win32Exception(unchecked((int)0x80090325), "The certificate chain was issued by an authority that is not trusted.");
            var tls = new System.Security.Authentication.AuthenticationException("Authentication failed.", certificate);
            details = RepoClient.DescribeError(new System.Net.Http.HttpRequestException("An error occurred while sending the request.", tls));
            Assert(details.Contains("AuthenticationException") && details.Contains(certificate.Message), "request error lost its TLS cause");
            Assert(details.Contains($"[Windows error: {certificate.NativeErrorCode}]"), "request error lost its certificate code");

            var schema = new Exception("invalid manifest schema");
            Assert(RepoClient.DescribeError(schema) == $"Exception (0x{schema.HResult:X8}): invalid manifest schema", "manifest schema failure was mislabeled as a network error");
            var timeout = new TaskCanceledException("The request timed out.");
            Assert(RepoClient.DescribeError(timeout).Contains("TaskCanceledException") && RepoClient.DescribeError(timeout).Contains(timeout.Message), "request error lost its timeout details");
            Console.WriteLine("validated download list errors with DNS, TLS, Windows codes, timeout and schema details");
        }

        // channels come from the manifest and show only while newer than stable
        static void ValidateManifestChannels()
        {
            var manifest = JsonUtil.Deserialize<Manifest>("{\"mods\":[{\"id\":\"BigWalkVR\",\"version\":\"1.0.0\",\"url\":\"stable.zip\",\"channels\":["
                + "{\"id\":\"beta\",\"description\":\"unstable\",\"version\":\"1.1.0\",\"url\":\"beta.zip\",\"sha256\":\"abc\",\"size\":11},"
                + "{\"id\":\"multiplayer\",\"version\":\"1.2.0-mp.1\",\"url\":\"mp.zip\"},"
                + "{\"id\":\"stale\",\"version\":\"1.0.0\",\"url\":\"stale.zip\"}]}],"
                + "\"titanfall2vr\":{\"id\":\"Titanfall2VR\",\"version\":\"1.0.0\"},"
                + "\"titanfall2vrFrame\":{\"id\":\"Titanfall2VR\",\"version\":\"1.0.39\"},"
                + "\"titanfall2addons\":[{\"id\":\"Addon\",\"version\":\"1.0.0\",\"repository\":\"https://example.com/addon\"}]}");
            var mod = manifest.mods[0];
            var addon = new ModEntry { Available = manifest.titanfall2addons[0], Remote = manifest.titanfall2addons[0].SelectRelease(null) };
            Assert(addon.HasRepository && addon.Remote.repository == "https://example.com/addon" && !addon.ShowChannels, "addon fields were not read");
            Assert(mod.AvailableChannels.Select(channel => channel.id).SequenceEqual(new[] { "beta", "multiplayer" }), "manifest channels were not listed in order without stale ones");
            var beta = mod.FindChannel("beta");
            Assert(beta.description == "unstable" && beta.sha256 == "abc" && beta.size == 11 && beta.Title == "Beta", "channel fields were not read");
            var release = mod.SelectRelease(mod.FindChannel("multiplayer"));
            Assert(release.version == "1.2.0-mp.1" && release.url == "mp.zip" && release.id == "BigWalkVR", "channel release was not selected");
            Assert(mod.SelectRelease(mod.FindChannel(null)) == mod && mod.FindChannel("stale") == null, "stable or stale channel selected a channel");
            Assert(manifest.titanfall2vr.AvailableChannels.Count == 0, "manifest without channels offered one");
            Assert(manifest.Titanfall2Package(false).version == "1.0.0" && manifest.Titanfall2Package(true).version == "1.0.39", "PCVR and Steam Frame packages were mixed up");
        }

        // Windows updates from the app zip in installerWindows, installer is the setup for 2.0.9 and older, installerLinux is the Steam Frame binary
        static void ValidateSelfUpdate()
        {
            Manifest Parse(string version) => JsonUtil.Deserialize<Manifest>("{\"installer\":{\"version\":\"99.0.0\",\"url\":\"setup.exe\"},"
                + "\"installerWindows\":{\"version\":\"" + version + "\",\"url\":\"app.zip\",\"commit\":\"abc\"},"
                + "\"installerLinux\":{\"version\":\"99.0.0\",\"url\":\"linux\"}}");
            var newer = Parse("99.0.0");
            Assert(newer.installerLinux.url == "linux", "linux installer was not read");
            Assert(SelfUpdater.AvailableUpdate(newer)?.url == "app.zip", "newer app was not offered");
            Assert(SelfUpdater.AvailableUpdate(Parse(SelfUpdater.CurrentVersion)) == null, "current version offered an update");
            Assert(SelfUpdater.AvailableUpdate(new Manifest()) == null, "manifest without installer offered an update");
            Console.WriteLine("validated installer update selection");
        }

        // versions newer than the install are marked new, notes pass through untouched
        static void ValidateChangelog()
        {
            var manifest = JsonUtil.Deserialize<Manifest>("{\"mods\":[{\"id\":\"BigWalkVR\",\"version\":\"1.1.4\",\"changes\":["
                + "{\"version\":\"1.1.4\",\"date\":\"2026-10-09\",\"notes\":\"- snap turn\\n- fixed drift\"},"
                + "{\"version\":\"1.1.3\",\"date\":\"2026-10-02\",\"notes\":\"fixes\"}]}],"
                + "\"titanfall2vr\":{\"id\":\"Titanfall2VR\",\"version\":\"1.0.0\"}}");
            var mod = manifest.mods[0];
            var items = mod.Changelog("1.1.3");
            Assert(mod.HasChanges && !manifest.titanfall2vr.HasChanges, "changelog presence was wrong");
            Assert(items[0].Notes == "- snap turn\n- fixed drift" && items[0].Date == "Oct 9, 2026", "changelog entry was not read");
            Assert(items[0].IsNew && !items[0].IsInstalled && !items[1].IsNew && items[1].IsInstalled, "installed or new versions were not marked");
            Assert(mod.Changelog(null).All(item => !item.IsNew && !item.IsInstalled), "uninstalled mod marked versions");
        }

        // announcements merge with changes newest first, announcements lead on the same day
        static void ValidateNews()
        {
            var mod = JsonUtil.Deserialize<Manifest>("{\"titanfall2vr\":{\"id\":\"Titanfall2VR\",\"version\":\"1.0.25\",\"changes\":["
                + "{\"version\":\"1.0.25\",\"date\":\"2026-10-24\",\"notes\":\"ticks\"},"
                + "{\"version\":\"1.0.24\",\"date\":\"2026-10-23\",\"notes\":\"titans\"}],"
                + "\"news\":[{\"date\":\"2026-11-12\",\"title\":\"Beta testers\",\"notes\":\"try it\"},"
                + "{\"date\":\"2026-10-24\",\"title\":\"Launch\",\"notes\":\"out now\"}]}}").titanfall2vr;
            var items = mod.News("1.0.24");
            Assert(string.Join("|", items.Select(item => item.Title)) == "Beta testers|Launch|Update v1.0.25|Update v1.0.24", "news order was wrong");
            Assert(items[0].Date == "Nov 12, 2026" && items[0].Notes == "try it" && items[0].Key == "2026-11-12 Beta testers", "news post was not read");
            Assert(items[3].IsInstalled && !items[2].IsInstalled && !items[0].IsInstalled, "installed update was not marked");
            Assert(items[2].IsUpdate && !items[1].IsUpdate, "updates and announcements were not told apart");
            Assert(new ManifestMod { version = "1.0.0" }.News(null).Count == 0, "empty feed had items");
        }

        // http links become link runs without trailing punctuation, malformed links stay text
        static void ValidateLinkText()
        {
            var block = new TextBlock();
            LinkText.SetText(block, "Join https://discord.gg/abc! or http://[bad and https://example.com/a.");
            var links = block.Inlines.OfType<LinkRun>().ToList();
            Assert(string.Join("|", links.Select(link => link.Uri.OriginalString)) == "https://discord.gg/abc|https://example.com/a", "links were not detected");
            var text = string.Concat(block.Inlines.Cast<Run>().Select(run => run.Text));
            Assert(text == "Join https://discord.gg/abc! or http://[bad and https://example.com/a.", "link text changed the notes");
        }

        static void ValidateChannelMenu()
        {
            var window = new MainWindow();
            var create = typeof(MainWindow).GetMethod("CreateChannelMenu", BindingFlags.Instance | BindingFlags.NonPublic);
            var selected = "";
            Func<ModChannel, Task> select = channel => { selected = channel?.id ?? "stable"; return Task.CompletedTask; };
            Func<Task> zip = () => { selected = "zip"; return Task.CompletedTask; };
            var stable = new ManifestMod { version = "1.0.0" };
            var menu = (ContextMenu)create.Invoke(window, new object[] { stable, null, false, select, zip });
            Assert(menu.Items.Count == 2 && menu.Items.Cast<object>().All(item => item is MenuItem), "stable menu contains a separator or is missing ZIP action");
            Assert(((MenuItem)menu.Items[0]).IsChecked, "stable selection missing");
            var zipHeader = (StackPanel)((MenuItem)menu.Items[1]).Header;
            Assert(((TextBlock)zipHeader.Children[0]).Text == "Install from ZIP…", "ZIP action label changed");
            ((MenuItem)menu.Items[1]).RaiseEvent(new RoutedEventArgs(MenuItem.ClickEvent));
            Assert(selected == "zip", "ZIP action did not run");
            stable.channels = new System.Collections.Generic.List<ModChannel> { new ModChannel { id = "beta", description = "New features, may be unstable", version = "1.1.0" } };
            menu = (ContextMenu)create.Invoke(window, new object[] { stable, null, true, select, zip });
            Assert(menu.Items.Count == 3, "beta menu missing a release or ZIP action");
            Assert(((TextBlock)((StackPanel)((MenuItem)menu.Items[1]).Header).Children[0]).Text == "Beta v1.1.0", "beta channel label changed");
            var betaHeader = (StackPanel)((MenuItem)menu.Items[1]).Header;
            zipHeader = (StackPanel)((MenuItem)menu.Items[2]).Header;
            for (var i = 0; i < 2; i++)
            {
                var betaText = (TextBlock)betaHeader.Children[i];
                var zipText = (TextBlock)zipHeader.Children[i];
                Assert(betaText.FontSize == zipText.FontSize && betaText.FontWeight == zipText.FontWeight
                    && betaText.Foreground == zipText.Foreground && betaText.Margin == zipText.Margin, "ZIP styling differs from beta");
            }
            Assert(!((MenuItem)menu.Items[0]).IsChecked && !((MenuItem)menu.Items[1]).IsChecked, "custom install selected a published release");
            ((MenuItem)menu.Items[0]).RaiseEvent(new RoutedEventArgs(MenuItem.ClickEvent));
            Assert(selected == "stable", "custom install could not select stable");
            ((MenuItem)menu.Items[1]).RaiseEvent(new RoutedEventArgs(MenuItem.ClickEvent));
            Assert(selected == "beta", "custom install could not select beta");
            menu = (ContextMenu)create.Invoke(window, new object[] { null, null, false, select, zip });
            Assert(menu.Items.Count == 1, "offline menu did not retain ZIP installation");
            menu = (ContextMenu)create.Invoke(window, new object[] { stable, "beta", false, select, null });
            Assert(menu.Items.Count == 2 && ((MenuItem)menu.Items[1]).IsChecked, "Big Walk channel selection changed");
            stable.channels.Add(new ModChannel { id = "multiplayer", version = "1.2.0" });
            menu = (ContextMenu)create.Invoke(window, new object[] { stable, "multiplayer", false, select, null });
            var multiplayer = (MenuItem)menu.Items[2];
            Assert(menu.Items.Count == 3 && multiplayer.IsChecked && !((MenuItem)menu.Items[1]).IsChecked, "added channel missing or unselected");
            Assert(((StackPanel)multiplayer.Header).Children.Count == 1, "channel without description showed an empty detail");
            ((MenuItem)menu.Items[1]).RaiseEvent(new RoutedEventArgs(MenuItem.ClickEvent));
            Assert(selected == "beta", "could not switch between channels");
            window.Close();
            Console.WriteLine("validated version menus and ZIP action");
        }

        static void ValidateOptionalTitanfallUpdate(string root, Titanfall2Installer installer)
        {
            var window = new MainWindow();
            var flags = BindingFlags.Instance | BindingFlags.NonPublic;
            var release = new ManifestMod { version = "9.0.0" };
            typeof(MainWindow).GetField("_settings", flags).SetValue(window, new AppSettings { Titanfall2Path = root });
            typeof(MainWindow).GetField("_titanfall", flags).SetValue(window, installer);
            typeof(MainWindow).GetField("_titanfallAvailable", flags).SetValue(window, release);
            typeof(MainWindow).GetField("_titanfallRelease", flags).SetValue(window, release);
            foreach (var channel in new[] { null, new ModChannel { id = "beta", version = "9.0.0" } })
            {
                typeof(MainWindow).GetField("_titanfallChannel", flags).SetValue(window, channel);
                typeof(MainWindow).GetMethod("RefreshTitanfallState", flags).Invoke(window, null);
                var card = window.FindControl<ModStepCard>("TitanfallModCard");
                Assert(card.State == InstallState.Update && card.ActionEnabled, "optional update action unavailable");
                var launch = window.FindControl<Button>("LaunchButton");
                Assert(launch.IsEnabled && (string)launch.Content == "Launch in VR", "pending update changed the launch action");
                Assert((string)ToolTip.GetTip(launch) == "Launch Titanfall 2 VR", "launch tooltip required an update");
                Assert(card.Done, "pending update marked installation incomplete");
            }
            // PCVR installs of newer Steam Frame builds switch back to the manifest's release
            typeof(MainWindow).GetField("_titanfallRelease", flags).SetValue(window, new ManifestMod { version = "0.0.1" });
            typeof(MainWindow).GetField("_titanfallChannel", flags).SetValue(window, null);
            typeof(MainWindow).GetMethod("RefreshTitanfallState", flags).Invoke(window, null);
            var olderCard = window.FindControl<ModStepCard>("TitanfallModCard");
            Assert(olderCard.State == InstallState.Update && olderCard.Label == "Switch to v0.0.1", "older manifest release was not offered: " + olderCard.Label);
            window.Close();
            Console.WriteLine("validated optional Titanfall updates, switching back to older releases, and launch availability");
        }

        static void ValidateCustomInstall(string root, Titanfall2Installer installer)
        {
            var package = Path.Combine(root, "custom.zip");
            File.WriteAllBytes(package, ModPackage("custom-plugin", "0.2.0"));
            installer.Install(NorthstarPackage("custom-launcher", false), File.ReadAllBytes(package), null, new ProgressLog(), custom: true);
            Assert(installer.Record.custom && installer.Record.channel == null, "custom install was not recorded");
            Assert(File.ReadAllText(Path.Combine(root, "TF2VR", "plugins", "Titanfall2VR.dll")) == "custom-plugin", "ZIP plugin was not installed");
            var settings = new AppSettings { Titanfall2Path = root };
            var reopened = new Titanfall2Installer(settings);
            var release = new ManifestMod { version = "9.0.0" };
            Assert(!reopened.CanUpdate(release, null) && !reopened.CanUpdate(release, "beta"), "published release would replace custom build on launch");
            var window = new MainWindow();
            var flags = BindingFlags.Instance | BindingFlags.NonPublic;
            typeof(MainWindow).GetField("_settings", flags).SetValue(window, settings);
            typeof(MainWindow).GetField("_titanfall", flags).SetValue(window, reopened);
            typeof(MainWindow).GetField("_titanfallAvailable", flags).SetValue(window, release);
            typeof(MainWindow).GetField("_titanfallRelease", flags).SetValue(window, release);
            typeof(MainWindow).GetMethod("RefreshTitanfallState", flags).Invoke(window, null);
            var card = window.FindControl<ModStepCard>("TitanfallModCard");
            var action = card.FindControl<InstallAction>("Action");
            Assert(action.FindControl<Button>("ChannelsButton").IsVisible, "dropdown hidden without beta");
            Assert(card.Detail.Contains("custom"), "custom version label missing");
            var chip = action.FindControl<ContentControl>("InstalledChip");
            Assert(chip.IsVisible, "custom install did not show the Installed chip");
            chip.ApplyTemplate();
            var installedContent = (StackPanel)((Border)chip.GetVisualChildren().Single()).Child;
            Assert(installedContent.Children.All(child => child.VerticalAlignment == VerticalAlignment.Center), "installed checkmark and label are not centered");
            Assert((string)window.FindControl<Button>("LaunchButton").Content == "Launch in VR", "custom launch offered a public update");
            window.Close();
            var rejected = false;
            try { reopened.Install(NorthstarPackage("bad-launcher", false), new byte[] { 1, 2, 3 }, null, new ProgressLog(), custom: true); }
            catch (InvalidDataException) { rejected = true; }
            Assert(rejected && reopened.Record.custom, "invalid ZIP changed custom install state");
            Assert(File.ReadAllText(Path.Combine(root, "TF2VR", "plugins", "Titanfall2VR.dll")) == "custom-plugin", "invalid ZIP replaced custom plugin");
            reopened.Install(NorthstarPackage("vr-launcher-v2", false), ModPackage("vr-plugin-v2", "0.2.0"), null, new ProgressLog());
            Assert(!reopened.Record.custom && reopened.CanUpdate(release, null), "selecting stable did not restore published updates");
            Console.WriteLine("validated custom ZIP install, persistence, launch pinning, invalid ZIP rejection, and return to stable");
        }

        static void ValidateTitanfallAddon(string root, Titanfall2Installer installer)
        {
            var addon = new ManifestMod { id = "Addon", version = "1.0.0" };
            installer.InstallAddon(addon, AddonPackage("addon-v1", true));
            Assert(File.ReadAllText(Path.Combine(root, "TF2VR", "plugins", "Addon.dll")) == "addon-v1", "addon plugin missing");
            Assert(File.Exists(Path.Combine(root, "TF2VR", "plugins", "lib", "old.dll")) && File.Exists(Path.Combine(root, "TF2VR", "mods", "Addon", "mod.json")), "addon files missing");
            Assert(OwnedFileStore.Read(root, "Addon").version == "1.0.0", "addon version not recorded");
            installer.Install(NorthstarPackage("vr-launcher-v2", false), ModPackage("vr-plugin-v2", "0.2.0"), null, new ProgressLog());
            Assert(File.ReadAllText(Path.Combine(root, "TF2VR", "plugins", "Addon.dll")) == "addon-v1", "VR update changed the addon");
            addon.version = "1.1.0";
            installer.InstallAddon(addon, AddonPackage("addon-v2", false));
            Assert(File.ReadAllText(Path.Combine(root, "TF2VR", "plugins", "Addon.dll")) == "addon-v2", "addon update missing");
            Assert(!Directory.Exists(Path.Combine(root, "TF2VR", "plugins", "lib")), "stale addon file survived update");
            Assert(OwnedFileStore.Read(root, "Addon").version == "1.1.0" && installer.Record.version == "0.2.0", "addon update changed the wrong record");
            installer.UninstallAddon("Addon");
            Assert(!Directory.Exists(Path.Combine(root, "TF2VR", "mods", "Addon")) && OwnedFileStore.Read(root, "Addon") == null, "addon survived its uninstall");
            Assert(installer.IsInstalled, "addon uninstall removed Titanfall 2 VR");
            installer.InstallAddon(addon, AddonPackage("addon-v2", false));
            Console.WriteLine("validated addon install, update, isolation from VR updates, and uninstall");
        }

        static byte[] AddonPackage(string plugin, bool includeOld)
        {
            using (var stream = new MemoryStream())
            {
                using (var archive = new ZipArchive(stream, ZipArchiveMode.Create, true))
                {
                    Add(archive, "plugins/Addon.dll", plugin);
                    if (includeOld) Add(archive, "plugins/lib/old.dll", "old");
                    Add(archive, "mods/Addon/mod.json", "{}");
                }
                return stream.ToArray();
            }
        }

        // hovering animates the button's transforms and clicking throws confetti, which crashed when animations targeted the transforms
        static void ValidateSupportFooter()
        {
            // animations schedule on the dispatcher's context, which the rest of the validation runs without
            System.Threading.SynchronizationContext.SetSynchronizationContext(new Avalonia.Threading.AvaloniaSynchronizationContext());
            var footer = new SupportFooter();
            var window = new Window { Width = 400, Height = 200, Content = footer };
            window.Show();
            var button = footer.FindControl<Button>("SupportButton");
            var center = button.TranslatePoint(new Point(button.Bounds.Width / 2, button.Bounds.Height / 2), window).Value;
            window.MouseMove(new Point(0, 0));
            window.MouseMove(center);
            window.MouseDown(center, MouseButton.Left);
            window.MouseUp(center, MouseButton.Left);
            Avalonia.Threading.Dispatcher.UIThread.RunJobs();
            Assert(footer.FindControl<Canvas>("Confetti").Children.Count > 0, "support click threw no confetti");
            window.Close();
            System.Threading.SynchronizationContext.SetSynchronizationContext(null);
            Console.WriteLine("validated support button hover and confetti");
        }

        static void ValidateSaveModal(string root)
        {
            var window = new MainWindow();
            var documents = Path.Combine(root, "save-dialog");
            var show = typeof(MainWindow).GetMethod("ShowTitanfallSaves", BindingFlags.Instance | BindingFlags.NonPublic);
            var overlay = window.FindControl<Border>("TitanfallSavesOverlay");
            var status = window.FindControl<TextBlock>("TitanfallVrSaveStatus");
            var profile = Path.Combine(Titanfall2Installer.SaveDirectory(documents), "profile");
            Assert((string)window.FindControl<Button>("TitanfallSavesButton").Content == "Campaign saves", "saves modal button missing");
            Assert((string)window.FindControl<Button>("TitanfallSaveDirectoryButton").Content == "Open folder", "save folder label changed");
            Assert(window.FindControl<Control>("TitanfallCopySaveButton") == null, "base game save import remains");
            show.Invoke(window, new object[] { documents });
            Assert(overlay.IsVisible, "saves modal did not open");
            Assert(!window.FindControl<Grid>("InstallerView").IsEnabled, "saves modal left launch controls enabled");
            Assert(status.Text == "No save", "missing save status incorrect");
            Directory.CreateDirectory(Path.Combine(profile, "savegames"));
            File.WriteAllText(Path.Combine(profile, "savegames", "savegame.sav"), "vr-checkpoint");
            show.Invoke(window, new object[] { documents });
            Assert(status.Text == "Incomplete save", "incomplete save status incorrect");
            File.WriteAllText(Path.Combine(profile, "profile.cfg"), "vr-unlocks");
            show.Invoke(window, new object[] { documents });
            Assert(status.Text == "Save found", "complete save status incorrect");
            window.FindControl<Button>("TitanfallSavesCloseButton").RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            Assert(!overlay.IsVisible, "saves modal did not close");
            Assert(window.FindControl<Grid>("InstallerView").IsEnabled, "closing saves modal left launch controls disabled");
            window.Close();
        }

        static void ValidateTextureStreaming(string root)
        {
            var game = Path.Combine(root, "TextureStreaming");
            var data = Path.Combine(game, GameLocator.DataDir);
            var rules = Path.Combine(game, "BepInEx", "plugins", "BigWalkVR", "texture-streaming.json");
            Directory.CreateDirectory(data);
            Directory.CreateDirectory(Path.GetDirectoryName(rules));
            var bundlePath = Path.Combine(data, "data.unity3d");
            // one LZ4 block holding "abababab" from a match, then the literals "XY\0Z\0"
            var block = new byte[] { 0x22, (byte)'a', (byte)'b', 2, 0, 0x50, (byte)'X', (byte)'Y', 0, (byte)'Z', 0 };
            File.WriteAllBytes(bundlePath, UnityFsBundle(block, 13, ("first", 10), ("Resources/second", 3)));
            string hash;
            using (var sha = System.Security.Cryptography.SHA256.Create())
                hash = string.Concat(sha.ComputeHash(File.ReadAllBytes(bundlePath)).Select(b => b.ToString("x2")));

            File.WriteAllText(rules, $"{{\"bundleSize\":{new FileInfo(bundlePath).Length + 1},\"bundleSha256\":\"{hash}\",\"files\":[]}}");
            Assert(TextureStreamingPatcher.Apply(game) == TextureStreamingResult.UnsupportedGameVersion, "mismatched bundle was patched");
            File.WriteAllText(rules, $"{{\"bundleSize\":{new FileInfo(bundlePath).Length},\"bundleSha256\":\"{hash}\",\"files\":[{{\"path\":\"first\",\"flags\":[]}},{{\"path\":\"Resources/second\",\"flags\":[0,2]}}]}}");
            Assert(TextureStreamingPatcher.Apply(game) == TextureStreamingResult.Patched, "bundle was not patched");
            Assert(Encoding.ASCII.GetString(File.ReadAllBytes(Path.Combine(data, "first"))) == "ababababXY", "unpacked node incorrect");
            Assert(File.ReadAllBytes(Path.Combine(data, "Resources", "second")).SequenceEqual(new byte[] { 1, (byte)'Z', 1 }), "streaming flags not set");
            Assert(!File.Exists(bundlePath), "bundle kept after unpacking");
            Assert(TextureStreamingPatcher.Apply(game) == TextureStreamingResult.AlreadyPatched, "patched game was patched again");
            Assert(TextureStreamingPatcher.Remove(game), "removal did not ask for verification");
            Assert(!File.Exists(Path.Combine(data, "first")) && !File.Exists(Path.Combine(data, "Resources", "second")), "unpacked files kept after removal");
            Assert(!TextureStreamingPatcher.Remove(game), "second removal asked for verification");
            Console.WriteLine("validated texture streaming patch");
        }

        static byte[] UnityFsBundle(byte[] lz4Block, int uncompressedSize, params (string path, long size)[] nodes)
        {
            var info = new MemoryStream();
            info.Write(new byte[16], 0, 16);
            WriteBigEndian(info, 1, 4);
            WriteBigEndian(info, uncompressedSize, 4);
            WriteBigEndian(info, lz4Block.Length, 4);
            WriteBigEndian(info, 2, 2);
            WriteBigEndian(info, nodes.Length, 4);
            long offset = 0;
            foreach (var (path, size) in nodes)
            {
                WriteBigEndian(info, offset, 8);
                WriteBigEndian(info, size, 8);
                WriteBigEndian(info, 4, 4);
                var name = Encoding.UTF8.GetBytes(path + "\0");
                info.Write(name, 0, name.Length);
                offset += size;
            }

            var bundle = new MemoryStream();
            var header = Encoding.UTF8.GetBytes("UnityFS\0");
            bundle.Write(header, 0, header.Length);
            WriteBigEndian(bundle, 8, 4);
            var versions = Encoding.UTF8.GetBytes("5.x.x\06000.3.17\0");
            bundle.Write(versions, 0, versions.Length);
            WriteBigEndian(bundle, 0, 8);
            WriteBigEndian(bundle, info.Length, 4);
            WriteBigEndian(bundle, info.Length, 4);
            WriteBigEndian(bundle, 0x240, 4);
            bundle.SetLength((bundle.Length + 15) / 16 * 16);
            bundle.Position = bundle.Length;
            info.WriteTo(bundle);
            bundle.SetLength((bundle.Length + 15) / 16 * 16);
            bundle.Position = bundle.Length;
            bundle.Write(lz4Block, 0, lz4Block.Length);
            return bundle.ToArray();
        }

        static void WriteBigEndian(Stream stream, long value, int bytes)
        {
            for (int i = bytes - 1; i >= 0; i--) stream.WriteByte((byte)(value >> (i * 8)));
        }

        static void ValidateBigWalkCrashReport(string root)
        {
            var game = Path.Combine(root, "BigWalk");
            var crashes = Path.Combine(game, "BepInEx", "crashes");
            var earlier = Path.Combine(crashes, "20261202T000000000Z-10");
            Directory.CreateDirectory(Path.Combine(earlier, "exception"));
            File.WriteAllText(Path.Combine(earlier, "incident.txt"), "exception");
            File.WriteAllText(Path.Combine(earlier, "exception", "stacks.txt"), "amdxx64.dll+0x11");
            File.WriteAllText(Path.Combine(earlier, "exception", "VirtualDesktop-OpenXR.log"), "runtime log");
            File.WriteAllText(Path.Combine(earlier, "exception", "process.dmp"), "earlier-memory");
            var crashed = Path.Combine(crashes, "20261202T010000000Z-11");
            Directory.CreateDirectory(Path.Combine(crashed, "exception"));
            File.WriteAllText(Path.Combine(game, "BepInEx", "LogOutput.log"), "live log");
            File.WriteAllText(Path.Combine(crashed, "incident.txt"), "exception");
            File.WriteAllText(Path.Combine(crashed, "session.json"), "{}");
            File.WriteAllText(Path.Combine(crashed, "exception", "stacks.txt"), "UnityPlayer.dll+0x11");
            File.WriteAllText(Path.Combine(crashed, "exception", "LogOutput.log"), "crashed log");
            File.WriteAllText(Path.Combine(crashed, "exception", "process.dmp"), "captured-memory");
            var killed = Path.Combine(crashes, "20261202T020000000Z-12");
            Directory.CreateDirectory(Path.Combine(killed, "termination"));
            File.WriteAllText(Path.Combine(killed, "monitor.txt"), "process_exit code=4294967295");
            File.WriteAllText(Path.Combine(killed, "termination", "LogOutput.log"), "killed log");
            var report = CrashReportService.Create(game, root);
            using (var archive = ZipFile.OpenRead(report))
            {
                using (var reader = new StreamReader(archive.GetEntry("Capture/exception/stacks.txt").Open()))
                    Assert(reader.ReadToEnd() == "UnityPlayer.dll+0x11", "Big Walk crash stacks missing");
                using (var reader = new StreamReader(archive.GetEntry("Capture/exception/LogOutput.log").Open()))
                    Assert(reader.ReadToEnd() == "crashed log", "Big Walk log at crash missing");
                using (var reader = new StreamReader(archive.GetEntry("LatestSession/termination/LogOutput.log").Open()))
                    Assert(reader.ReadToEnd() == "killed log", "latest Big Walk session missing");
                Assert(archive.GetEntry("BepInEx-LogOutput.log") != null, "live Big Walk log missing");
                using (var reader = new StreamReader(archive.GetEntry("EarlierCrashes/20261202T000000000Z-10/exception/stacks.txt").Open()))
                    Assert(reader.ReadToEnd() == "amdxx64.dll+0x11", "earlier Big Walk crash missing");
                using (var reader = new StreamReader(archive.GetEntry("EarlierCrashes/20261202T000000000Z-10/exception/VirtualDesktop-OpenXR.log").Open()))
                    Assert(reader.ReadToEnd() == "runtime log", "Virtual Desktop runtime log missing");
                Assert(!archive.Entries.Any(entry => entry.FullName.StartsWith("EarlierCrashes/20261202T010000000Z-11/")), "newest crash was repeated as an earlier crash");
                Assert(archive.GetEntry("WindowsCrashEvents.txt") != null, "windows crash events missing");
                Assert(archive.GetEntry("WindowsGpuResets.txt") != null, "windows GPU resets missing");
                Assert(!archive.Entries.Any(entry => entry.Name.StartsWith("process.")), "Big Walk memory dump was packaged");
            }
            Console.WriteLine("validated Big Walk crash monitor reports");
        }

        static void ValidateCrashCaptureReport(string root, string profile)
        {
            var session = Path.Combine(profile, "crashes", "20260920T000000000Z-11");
            var incident = Path.Combine(session, "exception-11");
            Directory.CreateDirectory(incident);
            File.WriteAllText(Path.Combine(session, "monitor.txt"), "process_exit code=3221225477");
            File.WriteAllText(Path.Combine(session, "session.json"), "{\"modSha256\":\"captured-plugin\"}");
            File.WriteAllText(Path.Combine(session, "diagnostics.txt"), "commit_limit_bytes=100");
            File.WriteAllText(Path.Combine(session, "memory.txt"), "process_private_bytes=10");
            File.WriteAllText(Path.Combine(session, "launcher.txt"), "monitor_started pid=11");
            var firstChance = Path.Combine(session, "first-chance-11-1");
            Directory.CreateDirectory(firstChance);
            File.WriteAllText(Path.Combine(firstChance, "exceptions.txt"), "exception=0xc0000005 parameter1=0x48");
            File.WriteAllText(Path.Combine(firstChance, "stacks.txt"), "ntdll.dll+0x11");
            File.WriteAllText(Path.Combine(firstChance, "process.dmp"), "handled-memory");
            File.WriteAllText(Path.Combine(firstChance, "process.partial"), "incomplete-memory");
            File.WriteAllText(Path.Combine(firstChance, "unrelated.txt"), "unrelated");
            File.WriteAllText(Path.Combine(session, "monitor.txt"), "first_chance=first-chance-11-1\nprocess_exit code=0");
            var handled = CrashReportService.CreateTitanfall(root, root);
            using (var archive = ZipFile.OpenRead(handled))
            {
                using (var reader = new StreamReader(archive.GetEntry("LatestSession/first-chance-11-1/exceptions.txt").Open()))
                    Assert(reader.ReadToEnd() == "exception=0xc0000005 parameter1=0x48", "handled exception missing without an incident");
                using (var reader = new StreamReader(archive.GetEntry("LatestSession/first-chance-11-1/stacks.txt").Open()))
                    Assert(reader.ReadToEnd() == "ntdll.dll+0x11", "handled exception stacks missing without an incident");
                Assert(!archive.Entries.Any(entry => entry.FullName.StartsWith("Capture/")), "handled exception was marked as a fatal capture");
                Assert(!archive.Entries.Any(entry => entry.Name.StartsWith("process.") || entry.Name == "unrelated.txt"), "unapproved first exception file was packaged");
                using (var reader = new StreamReader(archive.GetEntry("report.json").Open()))
                {
                    var metadata = JsonUtil.Deserialize<TitanfallCrashMetadata>(reader.ReadToEnd());
                    Assert(metadata.captureSession == null && metadata.capturedModSha256 == null, "handled exception acquired a fatal capture identity");
                    Assert(metadata.latestSession == Path.GetFileName(session), "handled exception session date missing");
                }
            }
            Console.WriteLine("validated first exception reports without an incident or fatal exit");
            File.WriteAllText(Path.Combine(session, "incident.txt"), "exception");
            File.WriteAllText(Path.Combine(session, "monitor.txt"), "process_exit code=3221225477");
            File.WriteAllText(Path.Combine(session, "stderr.txt"), "Titanfall2VR: positional head tracking is required\n");
            File.WriteAllText(Path.Combine(incident, "capture.txt"), "dump_written=1");
            File.WriteAllText(Path.Combine(incident, "engine.txt"), "frozen-log");
            File.WriteAllText(Path.Combine(incident, "stacks.txt"), "thread 11 event\n  Titanfall2VR.dll+0x11");
            File.WriteAllText(Path.Combine(incident, "process.dmp"), "captured-memory");
            File.WriteAllText(Path.Combine(incident, "process.partial"), "incomplete-memory");
            var later = Path.Combine(profile, "crashes", "20260920T010000000Z-12");
            Directory.CreateDirectory(later);
            File.WriteAllText(Path.Combine(later, "monitor.txt"), "normal exit");
            File.WriteAllText(Path.Combine(later, "stderr.txt"), "latest stderr");
            File.WriteAllText(Path.Combine(later, "session.json"), "{\"modSha256\":\"later-plugin\"}");
            var logs = Path.Combine(profile, "logs");
            File.SetLastWriteTimeUtc(Path.Combine(logs, "nslog-test.txt"), new DateTime(2026, 9, 20, 0, 0, 0, DateTimeKind.Utc));
            File.WriteAllText(Path.Combine(logs, "nslog-latest.txt"), "latest connection error");
            File.SetLastWriteTimeUtc(Path.Combine(logs, "nslog-latest.txt"), new DateTime(2026, 9, 20, 1, 0, 0, DateTimeKind.Utc));
            var data = Path.Combine(profile, "plugins", "Titanfall2VR-data");
            foreach (var name in new[] { "engine.txt", "events.txt", "runtime.txt", "frames.csv" })
                File.WriteAllText(Path.Combine(data, name), "latest " + name);
            var report = CrashReportService.CreateTitanfall(root, root);
            using (var archive = ZipFile.OpenRead(report))
            {
                Assert(archive.GetEntry("Capture/exception-11/stacks.txt") != null, "captured stacks missing");
                Assert(archive.GetEntry("Capture/stderr.txt") != null, "game stderr missing");
                Assert(archive.GetEntry("Capture/diagnostics.txt") != null, "system diagnostics missing");
                Assert(archive.GetEntry("Capture/memory.txt") != null, "memory samples missing");
                Assert(archive.GetEntry("Capture/launcher.txt") != null, "captured launcher log missing");
                Assert(archive.GetEntry("Capture/first-chance-11-1/exceptions.txt") != null, "first exception missing");
                Assert(archive.GetEntry("Capture/first-chance-11-1/stacks.txt") != null, "first exception stacks missing");
                Assert(!archive.Entries.Any(entry => entry.Name.StartsWith("process.")), "memory dump was packaged");
                Assert(archive.GetEntry("Northstar/nsdump-test.dmp") == null, "unrelated Northstar dump was mixed into capture");
                Assert(archive.GetEntry("Northstar/nslog-test.txt") == null, "older live Northstar log was selected");
                using (var reader = new StreamReader(archive.GetEntry("Northstar/nslog-latest.txt").Open()))
                    Assert(reader.ReadToEnd() == "latest connection error", "latest Northstar log missing with an older crash");
                foreach (var name in new[] { "engine.txt", "events.txt", "runtime.txt", "frames.csv" })
                    using (var reader = new StreamReader(archive.GetEntry("Titanfall2VR/" + name).Open()))
                        Assert(reader.ReadToEnd() == "latest " + name, "latest plugin diagnostic missing: " + name);
                using (var reader = new StreamReader(archive.GetEntry("LatestSession/monitor.txt").Open()))
                    Assert(reader.ReadToEnd() == "normal exit", "latest session monitor missing");
                using (var reader = new StreamReader(archive.GetEntry("LatestSession/stderr.txt").Open()))
                    Assert(reader.ReadToEnd() == "latest stderr", "latest session stderr missing");
                using (var reader = new StreamReader(archive.GetEntry("Capture/monitor.txt").Open()))
                    Assert(reader.ReadToEnd() == "process_exit code=3221225477", "latest session replaced crash monitor");
                using (var reader = new StreamReader(archive.GetEntry("Capture/exception-11/engine.txt").Open()))
                    Assert(reader.ReadToEnd() == "frozen-log", "live logs replaced incident logs");
                using (var reader = new StreamReader(archive.GetEntry("report.json").Open()))
                {
                    var metadata = JsonUtil.Deserialize<TitanfallCrashMetadata>(reader.ReadToEnd());
                    Assert(metadata.capturedModSha256 == "captured-plugin", "installed binary replaced capture identity");
                    Assert(metadata.captureSession == Path.GetFileName(session), "crash session date missing");
                    Assert(metadata.latestSession == Path.GetFileName(later), "latest session date missing");
                }
            }
            File.WriteAllText(Path.Combine(later, "incident.txt"), "monitor_error");
            File.WriteAllText(Path.Combine(later, "session.json"), "{\"modSha256\":\"later-plugin\"}");
            var missing = CrashReportService.CreateTitanfall(root, root);
            using (var archive = ZipFile.OpenRead(missing))
            {
                Assert(!archive.Entries.Any(entry => entry.Name == "stacks.txt"), "capture failure borrowed older stacks");
                Assert(archive.GetEntry("Northstar/nslog-latest.txt") != null, "latest log missing when latest session has an incident");
                Assert(archive.GetEntry("LatestSession/monitor.txt") != null, "latest session missing when it is also the crash session");
            }
        }

        static byte[] NorthstarPackage(string launcher, bool includeRanim)
        {
            using (var stream = new MemoryStream())
            {
                using (var archive = new ZipArchive(stream, ZipArchiveMode.Create, true))
                {
                    Add(archive, "NorthstarLauncher.exe", launcher);
                    Add(archive, "R2Northstar/Northstar.dll", "vr-profile");
                    if (includeRanim) Add(archive, "R2Northstar/plugins/ranim.dll", "ranim");
                }
                return stream.ToArray();
            }
        }

        static byte[] ModPackage(string plugin, string version)
        {
            using (var stream = new MemoryStream())
            {
                using (var archive = new ZipArchive(stream, ZipArchiveMode.Create, true))
                {
                    Add(archive, "Titanfall2VR.dll", plugin);
                    Add(archive, "release.json", "{\n  \"version\": \"" + version + "\",\n  \"description\": \"test\"\n}\n");
                    Add(archive, "xr_probe.exe", "diagnostic-probe");
                    Add(archive, "crash_monitor.exe", File.ReadAllBytes(Assembly.GetExecutingAssembly().Location));
                    Add(archive, "launch.json", JsonUtil.Serialize(new TitanfallLaunchSettings {
                        arguments = new[] { "-profile={profile}", "-windowed", "-w", "{width}", "-h", "{height}", "+sound_without_focus", "{sound}" },
                        vrArguments = new[] { "+mat_vsync_mode", "0" }
                    }));
                    Add(archive, "mods/Titanfall2VR.Cockpit/mod.json", "{}");
                    Add(archive, "LICENSE.txt", "license");
                    Add(archive, "THIRD_PARTY_NOTICES.md", "notices");
                    Add(archive, "licenses/OpenXR.txt", "openxr");
                    Add(archive, "asset_patcher.exe", File.ReadAllBytes(Assembly.GetExecutingAssembly().Location));
                    Add(archive, "patches/manifest.json", "{}");
                }
                return stream.ToArray();
            }
        }

        static void Add(ZipArchive archive, string path, string contents) => Add(archive, path, Encoding.UTF8.GetBytes(contents));

        static void Add(ZipArchive archive, string path, byte[] bytes)
        {
            var entry = archive.CreateEntry(path);
            using (var output = entry.Open())
                output.Write(bytes, 0, bytes.Length);
        }

        static void Icacls(string path, string arguments)
        {
            using (var process = System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("icacls.exe", $"\"{path}\" {arguments}") { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true }))
            {
                process.StandardOutput.ReadToEnd();
                process.WaitForExit();
                Assert(process.ExitCode == 0, "icacls failed: " + arguments);
            }
        }

        static void Assert(bool condition, string message)
        {
            if (!condition) throw new Exception(message);
        }
    }
}
