using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using Avalonia;
using Avalonia.Media;
using BigWalkVRInstaller.Installers;

[assembly: System.Runtime.Versioning.SupportedOSPlatform("linux")]

namespace BigWalkVRInstaller
{
    // the Steam Frame runs Steam's Titanfall 2 in its Proton prefix through the mod's frame/ launcher scripts
    public static partial class Platform
    {
        public static bool HasBigWalk => false;

        // Steam keeps the plain name
        public const string AppTitle = "CircuitLord's VR Mod Installer (Steam Frame Edition)";

        public const string Titanfall2Title = "Titanfall 2 VR: Standalone";

        public static FontFamily Font { get; } = new FontFamily("fonts:Inter#Inter");

        public static int? RunElevatedTask(string[] args) => null;

        public static void GrantFolderAccess(string path) => throw new Exception($"{path} isn't writable.");

        // gaming mode has no desktop browser, so web pages open in Steam's browser, which shows in the headset
        public static void OpenUrl(string url) => OpenFile("steam://openurl/" + url);

        public static void OpenFile(string path) => Process.Start("xdg-open", new[] { path });

        public static void OpenFolder(string path)
        {
            if (!Directory.Exists(path)) throw new Exception($"folder not found: {path}");
            OpenFile(path);
        }

        // file managers share no select argument, so the containing folder opens
        public static void RevealFile(string path) => OpenFolder(Path.GetDirectoryName(path));

        public static string CrashReportDirectory() => Directory.CreateDirectory(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory)).FullName;

        // proton has no windows event log
        public static string CrashEvents(string exeName) => null;

        public static string GpuResetEvents() => null;

        // forwards to the running client
        public static string SteamExePath() => "steam";

        static string SteamRoot() => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".local", "share", "Steam");

        public static string FindTitanfall2() => FindSteamGame("Titanfall2", Titanfall2Installer.ExeName);

        // steam keeps a game's prefix in the library holding it
        static string Prefix(string gamePath) =>
            Path.Combine(Path.GetDirectoryName(Path.GetDirectoryName(gamePath)), "compatdata", Titanfall2Installer.SteamAppId, "pfx", "drive_c");

        // wine keeps the app's current version behind a junction that Linux sees under another name
        public static bool HasEaApp(string gamePath) => Directory.Exists(Path.Combine(Prefix(gamePath), "Program Files", "Electronic Arts", "EA Desktop"));

        // play_vr.sh starts the EA app and waits for its sign in
        public const bool EaSignInStep = false;

        public static void OpenEaApp(string gamePath) => throw new InvalidOperationException("the Frame has no EA app step");

        public static string Titanfall2AppData(string gamePath) => Path.Combine(Prefix(gamePath), "users", "steamuser", "AppData", "Local");

        public const string AssetPatcherName = "asset_patcher";

        // the package's frame/ folder is the Steam Frame launcher
        public const bool InstallsFrameLauncher = true;

        public static void MarkExecutable(string path) =>
            File.SetUnixFileMode(path, File.GetUnixFileMode(path) | UnixFileMode.UserExecute | UnixFileMode.GroupExecute | UnixFileMode.OtherExecute);

        // play_vr.sh waits for the EA sign in and returns once the game started, its last line explains a failure
        // the output goes to a file since wineserver outlives the script and would keep a pipe open
        public static Process LaunchTitanfall2(string gamePath)
        {
            var frame = Path.Combine(gamePath, Titanfall2Installer.ProfileName, "frame");
            var log = Path.Combine(frame, "launch.log");
            var script = Process.Start("bash", new[] { "-c", "exec \"$0\" menu > \"$1\" 2>&1", Path.Combine(frame, "play_vr.sh"), log });
            script.WaitForExit();
            if (script.ExitCode != 0) throw new Exception(File.ReadAllLines(log).Last(line => line.Trim() != ""));
            return script;
        }

        // play_vr.sh returns once the game started
        public static bool HasTitanfall2Window() => IsTitanfall2Running();

        public const string Titanfall2LaunchHint = "If the EA app opens, make sure you're signed in.";

        // wine processes keep their windows path in the command line
        public static bool IsTitanfall2Running() =>
            FindProcess(command => command.Contains("\\Titanfall2VRLauncher.exe") || command.Contains("\\Titanfall2.exe")) != 0;

        // the first process whose nul separated command line matches, or 0
        static int FindProcess(Func<string, bool> matches)
        {
            foreach (var process in Directory.GetDirectories("/proc"))
            {
                if (!int.TryParse(Path.GetFileName(process), out var pid)) continue;
                try { if (matches(File.ReadAllText(Path.Combine(process, "cmdline")))) return pid; }
                // exited while listing
                catch (IOException) { }
            }
            return 0;
        }

        public static string[] ElevatedApps() => Array.Empty<string>();
    }
}
