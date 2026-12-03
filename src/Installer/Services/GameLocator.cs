namespace BigWalkVRInstaller.Services
{
    public static class GameLocator
    {
        public const string AppId = "1478500";
        public const string ExeName = "Big Walk.exe";
        public const string DataDir = "Big Walk_Data";

        public static bool IsValidGamePath(string path) => InstallerFileSystem.HasFile(path, ExeName);

        public static string DetectGamePath() => Platform.FindSteamGame("Big Walk", ExeName);

        public static string Canonical(string path) => InstallerFileSystem.Canonical(path);
    }
}
