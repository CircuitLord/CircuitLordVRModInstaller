using System.Diagnostics;
using System.IO;
using System.Linq;

namespace BigWalkVRInstaller.Services
{
    public static class GameLauncher
    {
        public const string ProcessName = "Big Walk";
        const string VrMarkerFileName = "bigwalkvr-launch-vr";

        public static bool IsRunning() => Process.GetProcessesByName(ProcessName).Any();

        public static void LaunchNonVr(string gamePath)
        {
            File.Delete(Path.Combine(gamePath, VrMarkerFileName));
            Launch(gamePath, "-bigwalkvr-non-vr");
        }

        public static void LaunchVr(string gamePath)
        {
            File.WriteAllText(Path.Combine(gamePath, VrMarkerFileName), "");
            Launch(gamePath, "-bigwalkvr-vr -force-d3d11");
        }

        // steam has to own the launch so the game gets its app context
        static void Launch(string gamePath, string arguments)
        {
            var steam = Platform.SteamExePath();
            if (steam != null)
            {
                Process.Start(steam, $"-applaunch {GameLocator.AppId} {arguments}");
                return;
            }
            Process.Start(new ProcessStartInfo
            {
                FileName = Path.Combine(gamePath, GameLocator.ExeName),
                Arguments = arguments,
                WorkingDirectory = gamePath,
            });
        }
    }
}
