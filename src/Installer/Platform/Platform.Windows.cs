using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Diagnostics.Eventing.Reader;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;
using System.Text.RegularExpressions;
using Avalonia;
using Avalonia.Media;
using BigWalkVRInstaller.Installers;
using BigWalkVRInstaller.Services;
using Microsoft.Win32;
using Microsoft.Win32.SafeHandles;

namespace BigWalkVRInstaller
{
    public static partial class Platform
    {
        public static bool HasBigWalk => true;

        public const string AppTitle = "CircuitLord's VR Mod Installer";

        public const string Titanfall2Title = "Titanfall 2 VR";

        public static bool InDashboard => false;

        public static bool RunDashboardLauncher(string[] args) => false;

        public static FontFamily Font { get; } = new FontFamily("Segoe UI");

        // the installer ships without ANGLE
        public static AppBuilder Configure(AppBuilder builder) => builder.UseWin32().UseSkia()
            .With(new Win32PlatformOptions { RenderingMode = new[] { Win32RenderingMode.Software } });

        const string GrantAccessArgument = "--grant-game-folder-access";

        // the elevated copy started by GrantFolderAccess applies the rule and exits, null is a normal start
        public static int? RunElevatedTask(string[] args)
        {
            if (args.Length != 3 || args[0] != GrantAccessArgument) return null;
            try { ApplyFolderAccess(args[1], args[2]); }
            catch { return 1; }
            return 0;
        }

        // one UAC prompt for this installer gives this user modify rights on the folder
        public static void GrantFolderAccess(string path)
        {
            var info = new ProcessStartInfo(Process.GetCurrentProcess().MainModule.FileName,
                $"{GrantAccessArgument} \"{path}\" {WindowsIdentity.GetCurrent().User.Value}")
            {
                Verb = "runas",
                UseShellExecute = true
            };
            Process process;
            try { process = Process.Start(info); }
            catch (Win32Exception ex) when (ex.NativeErrorCode == 1223) { throw new Exception("the Windows prompt was declined, so the installer can't write to the game folder."); }
            using (process)
            {
                process.WaitForExit();
                if (process.ExitCode != 0) throw new Exception($"couldn't unlock {path}.");
            }
        }

        // runs in the elevated copy, every file in the folder inherits the rule
        public static void ApplyFolderAccess(string path, string sid)
        {
            var security = Directory.GetAccessControl(path, AccessControlSections.Access);
            security.AddAccessRule(new FileSystemAccessRule(new SecurityIdentifier(sid), FileSystemRights.Modify,
                InheritanceFlags.ContainerInherit | InheritanceFlags.ObjectInherit, PropagationFlags.None, AccessControlType.Allow));
            Directory.SetAccessControl(path, security);
        }

        public static void OpenUrl(string url) => Process.Start(url);

        public static void OpenFile(string path) => Process.Start(path);

        public static void OpenFolder(string path)
        {
            if (!Directory.Exists(path)) throw new Exception($"folder not found: {path}");
            Process.Start("explorer.exe", $"\"{path}\"");
        }

        public static void RevealFile(string path) => Process.Start("explorer.exe", $"/select,\"{path}\"");

        public static string CrashReportDirectory() => Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory);

        // windows logs every crash, including fail fast exits that skip unity's crash handler
        public static string CrashEvents(string exeName)
        {
            var query = new EventLogQuery("Application", PathType.LogName, "*[System[Provider[@Name='Application Error'] and EventID=1000 and TimeCreated[timediff(@SystemTime) <= 2592000000]]]") { ReverseDirection = true };
            var text = new StringBuilder();
            var count = 0;
            using (var reader = new EventLogReader(query))
                for (var record = reader.ReadEvent(); record != null && count < 11; record = reader.ReadEvent())
                    using (record)
                    {
                        var values = record.Properties.Select(property => property.Value).ToArray();
                        if (!exeName.Equals(values[0] as string, StringComparison.OrdinalIgnoreCase)) continue;
                        text.AppendLine($"{record.TimeCreated:O} pid={values[8]} exception=0x{values[6]} module={values[3]} version={values[4]} offset=0x{values[7]} app={values[1]}");
                        count++;
                    }
            return text.ToString();
        }

        // display driver timeout resets, a hung GPU freezes the game before its driver crashes
        public static string GpuResetEvents()
        {
            var query = new EventLogQuery("System", PathType.LogName, "*[System[Provider[@Name='Display'] and EventID=4101 and TimeCreated[timediff(@SystemTime) <= 2592000000]]]") { ReverseDirection = true };
            var text = new StringBuilder();
            var count = 0;
            using (var reader = new EventLogReader(query))
                for (var record = reader.ReadEvent(); record != null && count < 11; record = reader.ReadEvent(), count++)
                    using (record)
                        text.AppendLine($"{record.TimeCreated:O} {string.Join(" ", record.Properties.Select(property => property.Value))}");
            return text.ToString();
        }

        public static string SteamExePath()
        {
            var steam = SteamRoot();
            if (steam == null) return null;
            var exe = Path.Combine(steam, "steam.exe");
            return File.Exists(exe) ? exe : null;
        }

        // the EA app registers its install, Steam installs are found in the libraries
        public static string FindTitanfall2()
        {
            const string key = @"SOFTWARE\Respawn\Titanfall2";
            var registered = RegistryValue(Registry.LocalMachine, key, "Install Dir")
                ?? RegistryValue(Registry.LocalMachine, @"SOFTWARE\WOW6432Node\" + key, "Install Dir");
            if (InstallerFileSystem.HasFile(registered, Titanfall2Installer.ExeName)) return InstallerFileSystem.Canonical(registered);
            return FindSteamGame("Titanfall2", Titanfall2Installer.ExeName);
        }

        // same key OriginSDK and Northstar use to start the EA app
        static string EaAppPath() => RegistryValue(Registry.LocalMachine, @"SOFTWARE\WOW6432Node\Origin", "ClientPath");

        public static bool HasEaApp(string gamePath) => File.Exists(EaAppPath());

        public const bool EaSignInStep = true;

        // opens visibly so sign in happens on the desktop, Northstar starts it minimized
        public static void OpenEaApp(string gamePath) => Process.Start(EaAppPath());

        public static string Titanfall2AppData(string gamePath) => Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);

        public const string AssetPatcherName = "asset_patcher.exe";

        // the package's frame/ folder is the Steam Frame launcher
        public const bool InstallsFrameLauncher = false;

        public static void MarkExecutable(string path) { }

        public static Process LaunchTitanfall2(string gamePath) => Process.Start(Titanfall2Installer.CreateLaunchInfo(gamePath));

        public static bool IsTitanfall2Running() => Titanfall2Processes().Any();

        // the launcher process starts long before the game opens its window
        public static bool HasTitanfall2Window() => Titanfall2Processes().Any(process => process.MainWindowHandle != IntPtr.Zero);

        static Process[] Titanfall2Processes() =>
            Process.GetProcessesByName("Titanfall2").Concat(Process.GetProcessesByName("Titanfall2VRLauncher")).ToArray();

        public const string Titanfall2LaunchHint = "Make sure your OpenXR runtime (SteamVR, Virtual Desktop, Meta Link) is connected and running.";

        static string SteamRoot()
        {
            var fromRegistry = RegistryValue(Registry.CurrentUser, @"Software\Valve\Steam", "SteamPath")
                ?? RegistryValue(Registry.LocalMachine, @"SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath");
            if (!string.IsNullOrEmpty(fromRegistry) && Directory.Exists(fromRegistry)) return fromRegistry;

            var fallback = @"C:\Program Files (x86)\Steam";
            return Directory.Exists(fallback) ? fallback : null;
        }

        static string RegistryValue(RegistryKey hive, string subKey, string name)
        {
            try
            {
                using (var key = hive.OpenSubKey(subKey))
                    return key?.GetValue(name) as string;
            }
            catch { return null; }
        }

        public const string TestElevatedAppsEnvironment = "CIRCUITLORD_TEST_ELEVATED_APPS";
        const uint ProcessQueryLimitedInformation = 0x1000;
        const uint TokenQuery = 0x0008;
        const int TokenElevation = 20;

        // apps running as admin keep VR from starting
        public static string[] ElevatedApps()
        {
            var testApps = Environment.GetEnvironmentVariable(TestElevatedAppsEnvironment);
            if (!string.IsNullOrWhiteSpace(testApps)) return testApps.Split(',').Select(app => app.Trim()).Where(app => app.Length > 0).ToArray();
            var apps = new List<string>();
            using (var current = Process.GetCurrentProcess())
            {
                if (IsElevated(current.Id)) apps.Add("Installer");
                foreach (var app in new[] { (process: "steam", label: "Steam"), (process: "EADesktop", label: "EA app") })
                {
                    var elevated = false;
                    foreach (var process in Process.GetProcessesByName(app.process))
                    {
                        using (process)
                            if (process.SessionId == current.SessionId && IsElevated(process.Id)) elevated = true;
                    }
                    if (elevated) apps.Add(app.label);
                }
            }
            return apps.ToArray();
        }

        public static bool IsElevated(int processId)
        {
            using (var process = OpenProcess(ProcessQueryLimitedInformation, false, processId))
            {
                if (process.IsInvalid) throw new Win32Exception(Marshal.GetLastWin32Error());
                if (!OpenProcessToken(process, TokenQuery, out var token)) throw new Win32Exception(Marshal.GetLastWin32Error());
                using (token)
                {
                    if (!GetTokenInformation(token, TokenElevation, out var elevated, sizeof(int), out _)) throw new Win32Exception(Marshal.GetLastWin32Error());
                    return elevated != 0;
                }
            }
        }

        [DllImport("kernel32.dll", SetLastError = true)]
        static extern SafeProcessHandle OpenProcess(uint access, bool inheritHandle, int processId);

        [DllImport("advapi32.dll", SetLastError = true)]
        static extern bool OpenProcessToken(SafeProcessHandle process, uint access, out SafeAccessTokenHandle token);

        [DllImport("advapi32.dll", SetLastError = true)]
        static extern bool GetTokenInformation(SafeAccessTokenHandle token, int informationClass, out int information, int length, out int returnLength);
    }
}
