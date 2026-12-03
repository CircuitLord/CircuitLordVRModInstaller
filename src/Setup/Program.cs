using System;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Threading;
using Microsoft.Win32;

namespace BigWalkVRInstaller
{
    static class Program
    {
        static readonly string Version = Assembly.GetExecutingAssembly().GetName().Version.ToString(3);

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
            if (args.Length == 2 && args[0] == Platform.UpdateArgument)
            {
                WaitForExit(int.Parse(args[1]));
                Install();
                Process.Start(Platform.InstalledExe);
                return;
            }
            // an old setup left in downloads only opens the app, which may have updated itself since
            if (InstalledVersion() == null || InstalledVersion() < new Version(Version))
            {
                Install();
                CreateShortcuts();
            }
            Process.Start(Platform.InstalledExe, DeleteOldExe() ? Platform.PortableUpgradeArgument : "");
        }

        static Version InstalledVersion() => File.Exists(Platform.InstalledExe)
            ? new Version(new Version(FileVersionInfo.GetVersionInfo(Platform.InstalledExe).FileVersion).ToString(3))
            : null;

        static void WaitForExit(int processId)
        {
            Process process;
            try { process = Process.GetProcessById(processId); }
            catch (ArgumentException) { return; } // already exited
            using (process) process.WaitForExit();
        }

        // swaps the whole folder so no file from the previous version stays
        static void Install()
        {
            var previous = Platform.InstallDir + ".old";
            if (Directory.Exists(previous)) Directory.Delete(previous, true);
            var replacing = Directory.Exists(Platform.InstallDir);
            // the move fails while the app runs, leaving that install untouched
            if (replacing) Directory.Move(Platform.InstallDir, previous);
            using (var zip = new ZipArchive(Assembly.GetExecutingAssembly().GetManifestResourceStream("app.zip")))
                zip.ExtractToDirectory(Platform.InstallDir);
            if (replacing) Directory.Delete(previous, true);
            Register();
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

        static void Register()
        {
            long size = 0;
            foreach (var file in Directory.GetFiles(Platform.InstallDir, "*", SearchOption.AllDirectories)) size += new FileInfo(file).Length;
            using (var key = Registry.CurrentUser.CreateSubKey(Platform.UninstallKey))
            {
                key.SetValue("DisplayName", Platform.AppName);
                key.SetValue("DisplayVersion", Version);
                key.SetValue("Publisher", "CircuitLord");
                key.SetValue("DisplayIcon", Platform.InstalledExe);
                key.SetValue("InstallLocation", Platform.InstallDir);
                key.SetValue("EstimatedSize", (int)(size / 1024));
                key.SetValue("NoModify", 1);
                key.SetValue("NoRepair", 1);
                key.SetValue("UninstallString", $"\"{Platform.InstalledExe}\" {Platform.UninstallArgument}");
            }
        }

        // the portable installer (1.2.16 and older) updates by renaming itself to .old.exe and starting this setup in its place
        static bool DeleteOldExe()
        {
            var old = Path.ChangeExtension(Assembly.GetExecutingAssembly().Location, null) + ".old.exe";
            var found = File.Exists(old);
            for (var attempt = 0; File.Exists(old); attempt++)
            {
                try { File.Delete(old); }
                catch (Exception) when (attempt < 20) { Thread.Sleep(500); } // still exiting
            }
            return found;
        }
    }
}
