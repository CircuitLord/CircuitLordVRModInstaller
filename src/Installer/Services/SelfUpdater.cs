using System;
using System.Reflection;
using System.Threading.Tasks;

namespace BigWalkVRInstaller.Services
{
    public static class SelfUpdater
    {
        public static string CurrentVersion =>
            Assembly.GetExecutingAssembly().GetName().Version.ToString(3);

        // this platform's release when it is newer, otherwise null
        public static ReleaseInfo AvailableUpdate(Manifest manifest)
        {
            var release = Platform.InstallerRelease(manifest);
            return release != null && !string.IsNullOrEmpty(release.url) && VersionUtil.IsNewer(release.version, CurrentVersion) ? release : null;
        }

        // the caller closes the app afterwards
        public static async Task ApplyUpdate(ReleaseInfo release, IProgress<double> progress = null) =>
            Platform.ApplyUpdate(release, await RepoClient.Download(release.url, release.sha256, progress));
    }
}
