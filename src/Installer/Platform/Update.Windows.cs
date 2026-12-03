using System.Diagnostics;
using System.IO;
using System.Linq;
using Microsoft.Win32;

namespace BigWalkVRInstaller
{
    public static partial class Platform
    {
        public static ReleaseInfo InstallerRelease(Manifest manifest) => manifest.installer;

        // the setup passes this when it replaced a 1.2.x portable exe
        public static bool UpgradedFromPortable() => System.Environment.GetCommandLineArgs().Contains(PortableUpgradeArgument);

        // the setup waits for this process to exit, replaces the install and starts it again
        public static void ApplyUpdate(byte[] setup)
        {
            var path = Path.Combine(Path.GetTempPath(), "CircuitLordVRModInstallerSetup.exe");
            File.WriteAllBytes(path, setup);
            using (var current = Process.GetCurrentProcess())
                Process.Start(path, $"{UpdateArgument} {current.Id}");
        }

        public static void UninstallApp() => throw new System.InvalidOperationException("windows uninstalls from its app list");

        // game and mod files stay, the install folder goes once this process exits
        public static bool RunUninstall(string[] args)
        {
            if (args.Length != 1 || args[0] != UninstallArgument) return false;
            if (ShowMessage($"Uninstall {AppName}? Installed mods stay in your games.", MessageYesNoQuestion) != MessageYes) return true;
            foreach (var shortcut in Shortcuts) File.Delete(shortcut);
            Registry.CurrentUser.DeleteSubKeyTree(UninstallKey, false);
            using (var current = Process.GetCurrentProcess())
            {
                var script = $"Wait-Process -Id {current.Id} -ErrorAction SilentlyContinue; Remove-Item -LiteralPath '{InstallDir.Replace("'", "''")}' -Recurse -Force";
                Process.Start(new ProcessStartInfo("powershell.exe", $"-NoProfile -NonInteractive -Command \"{script}\"")
                {
                    UseShellExecute = false,
                    CreateNoWindow = true,
                    WorkingDirectory = Path.GetTempPath()
                });
            }
            return true;
        }
    }
}
