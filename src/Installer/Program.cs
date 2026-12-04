using System;
using Avalonia;

namespace BigWalkVRInstaller
{
    static class Program
    {
        [STAThread]
        static int Main(string[] args)
        {
            if (Platform.RunElevatedTask(args) is int exitCode) return exitCode;
            if (Platform.RunDashboardLauncher(args)) return 0;
            return BuildAvaloniaApp().StartWithClassicDesktopLifetime(args);
        }

        public static AppBuilder BuildAvaloniaApp() => Platform.Configure(AppBuilder.Configure<App>());
    }
}
