using System.Diagnostics;
using System.IO;

namespace BigWalkVRInstaller
{
    public static partial class Platform
    {
        public static ReleaseInfo InstallerRelease(Manifest manifest) => manifest.installerWindows;

        // unpacks beside this version and starts the launcher, which removes this version on a later launch
        public static void ApplyUpdate(ReleaseInfo release, byte[] app)
        {
            using (var zip = new MemoryStream(app)) ExtractApp(zip, release.version);
            Process.Start(InstalledExe);
        }

        public static void UninstallApp() => throw new System.InvalidOperationException("windows uninstalls from its app list");
    }
}
