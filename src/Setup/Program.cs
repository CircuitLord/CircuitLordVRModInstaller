using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Threading;
using Microsoft.Win32;

namespace BigWalkVRInstaller
{
    // installs the app into app-<version> and copies itself beside it as the launcher the shortcuts start
    static class Program
    {
        static readonly Version Version = new Version(Assembly.GetExecutingAssembly().GetName().Version.ToString(3));

        [STAThread]
        static int Main(string[] args)
        {
            try
            {
                Run(args);
                return 0;
            }
            catch (Exception ex)
            {
                Platform.ShowMessage($"Couldn't install {Platform.AppName}. Close it if it's open and try again.\n\n{ex.Message}", Platform.MessageError);
                return 1;
            }
        }

        static void Run(string[] args)
        {
            if (args.Length == 1 && args[0] == Platform.UninstallArgument)
            {
                Uninstall();
                return;
            }
            // 2.0.9 and older update by starting the setup with their process id
            var updating = args.Length == 2 && args[0] == Platform.UpdateArgument;
            if (updating) WaitForExit(int.Parse(args[1]));
            if (NewestApp() == null || NewestApp() < Version)
            {
                Install();
                if (!updating) CreateShortcuts();
            }
            var newest = NewestApp().ToString(3);
            Register(newest);
            Process.Start(new ProcessStartInfo(Path.Combine(Platform.AppDir(newest), "CircuitLordVRModInstaller.exe")) { WorkingDirectory = Platform.AppDir(newest) });
            DeleteStaleVersions(newest);
        }

        static Version NewestApp() => Directory.Exists(Platform.InstallDir)
            ? Directory.GetDirectories(Platform.InstallDir, Platform.AppDirPrefix + "*")
                .Select(dir => Version.TryParse(Path.GetFileName(dir).Substring(Platform.AppDirPrefix.Length), out var version) ? version : null)
                .Max()
            : null;

        static void WaitForExit(int processId)
        {
            Process process;
            try { process = Process.GetProcessById(processId); }
            catch (ArgumentException) { return; } // already exited
            using (process) process.WaitForExit();
        }

        // swaps the whole folder so nothing from the previous install stays, including the 2.0.9 and older layout without app folders
        static void Install()
        {
            var previous = Platform.InstallDir + ".old";
            if (Directory.Exists(previous)) RetryWhileLocked(() => Directory.Delete(previous, true));
            // the move fails while the app runs, leaving that install untouched
            if (Directory.Exists(Platform.InstallDir)) RetryWhileLocked(() => Directory.Move(Platform.InstallDir, previous));
            Platform.ExtractApp(Assembly.GetExecutingAssembly().GetManifestResourceStream("app.zip"), Version.ToString(3));
            File.Copy(Assembly.GetExecutingAssembly().Location, Platform.InstalledExe);
        }

        // antivirus scans files right after they change and an updating app takes a moment to exit
        static void RetryWhileLocked(Action action)
        {
            for (var attempt = 0; ; attempt++)
            {
                try { action(); return; }
                catch (Exception) when (attempt < 20) { Thread.Sleep(500); }
            }
        }

        // versions still running or locked stay until a later launch
        static void DeleteStaleVersions(string newest)
        {
            var stale = Directory.GetDirectories(Platform.InstallDir, Platform.AppDirPrefix + "*").Where(dir => dir != Platform.AppDir(newest)).ToList();
            if (Directory.Exists(Platform.InstallDir + ".old")) stale.Add(Platform.InstallDir + ".old");
            foreach (var dir in stale)
            {
                try
                {
                    // the rename fails while that version runs, so a running version is never half deleted
                    var trash = dir.EndsWith(".delete") ? dir : dir + ".delete";
                    if (trash != dir) Directory.Move(dir, trash);
                    Directory.Delete(trash, true);
                }
                catch (IOException) { }
                catch (UnauthorizedAccessException) { }
            }
        }

        static void CreateShortcuts()
        {
            dynamic shell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell"));
            foreach (var path in Platform.Shortcuts)
            {
                var shortcut = shell.CreateShortcut(path);
                shortcut.TargetPath = Platform.InstalledExe;
                shortcut.WorkingDirectory = Platform.InstallDir;
                shortcut.Save();
            }
        }

        static void Register(string version)
        {
            long size = 0;
            foreach (var file in Directory.GetFiles(Platform.InstallDir, "*", SearchOption.AllDirectories)) size += new FileInfo(file).Length;
            using (var key = Registry.CurrentUser.CreateSubKey(Platform.UninstallKey))
            {
                key.SetValue("DisplayName", Platform.AppName);
                key.SetValue("DisplayVersion", version);
                key.SetValue("Publisher", "CircuitLord");
                key.SetValue("DisplayIcon", Platform.InstalledExe);
                key.SetValue("InstallLocation", Platform.InstallDir);
                key.SetValue("EstimatedSize", (int)(size / 1024));
                key.SetValue("NoModify", 1);
                key.SetValue("NoRepair", 1);
                key.SetValue("UninstallString", $"\"{Platform.InstalledExe}\" {Platform.UninstallArgument}");
            }
        }

        // game and mod files stay, the install folder goes once this process exits
        static void Uninstall()
        {
            if (Platform.ShowMessage($"Uninstall {Platform.AppName}? Installed mods stay in your games.", Platform.MessageYesNoQuestion) != Platform.MessageYes) return;
            foreach (var shortcut in Platform.Shortcuts) File.Delete(shortcut);
            Registry.CurrentUser.DeleteSubKeyTree(Platform.UninstallKey, false);
            using (var current = Process.GetCurrentProcess())
            {
                var script = $"Wait-Process -Id {current.Id} -ErrorAction SilentlyContinue; Remove-Item -LiteralPath '{Platform.InstallDir.Replace("'", "''")}' -Recurse -Force";
                Process.Start(new ProcessStartInfo("powershell.exe", $"-NoProfile -NonInteractive -Command \"{script}\"")
                {
                    UseShellExecute = false,
                    CreateNoWindow = true,
                    WorkingDirectory = Path.GetTempPath()
                });
            }
        }
    }
}
