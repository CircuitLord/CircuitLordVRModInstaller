using System;
using System.IO;
using System.IO.Compression;
using System.Runtime.InteropServices;

namespace BigWalkVRInstaller
{
    // install layout shared with the setup, which doubles as the launcher starting the newest app-<version> folder
    public static partial class Platform
    {
        public const string AppName = "CircuitLord's VR Mod Installer";
        public const string UpdateArgument = "--update";
        public const string UninstallArgument = "--uninstall";
        public const string UninstallKey = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\CircuitLordVRModInstaller";

        public static string InstallDir { get; } = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs", "CircuitLordVRModInstaller");
        public static string InstalledExe { get; } = Path.Combine(InstallDir, "CircuitLordVRModInstaller.exe");
        public const string AppDirPrefix = "app-";

        public static string AppDir(string version) => Path.Combine(InstallDir, AppDirPrefix + version);

        // unpacks to a temp folder first so an app folder is always complete
        public static void ExtractApp(Stream zip, string version)
        {
            var dir = AppDir(version);
            var temp = dir + ".tmp";
            if (Directory.Exists(temp)) Directory.Delete(temp, true);
            using (var archive = new ZipArchive(zip)) archive.ExtractToDirectory(temp);
            Directory.Move(temp, dir);
        }

        public static string[] Shortcuts { get; } =
        {
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Programs), AppName + ".lnk"),
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), AppName + ".lnk")
        };

        public const uint MessageError = 0x10;
        public const uint MessageYesNoQuestion = 0x24;
        public const int MessageYes = 6;

        public static int ShowMessage(string text, uint type) => MessageBox(IntPtr.Zero, text, AppName, type);

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        static extern int MessageBox(IntPtr owner, string text, string caption, uint type);
    }
}
