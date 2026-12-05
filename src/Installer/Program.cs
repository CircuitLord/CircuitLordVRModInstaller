using System;
using System.Threading.Tasks;
using Avalonia;
using Avalonia.Threading;
using BigWalkVRInstaller.Services;

namespace BigWalkVRInstaller
{
    static class Program
    {
        [STAThread]
        static int Main(string[] args)
        {
            Log.Write($"start v{SelfUpdater.CurrentVersion} args=[{string.Join(" ", args)}] os={Environment.OSVersion.VersionString}");
            AppDomain.CurrentDomain.UnhandledException += (_, e) => Log.Write("unhandled exception: " + e.ExceptionObject);
            TaskScheduler.UnobservedTaskException += (_, e) => Log.Error("unobserved task exception", e.Exception);
            if (Platform.RunElevatedTask(args) is int exitCode) return exitCode;
            if (Platform.RunDashboardLauncher(args)) return 0;
            // the dispatcher takes the platform's loop when first used, so only after setup
            return BuildAvaloniaApp().AfterSetup(_ => Dispatcher.UIThread.UnhandledException += (_, e) => Log.Error("unhandled ui exception", e.Exception)).StartWithClassicDesktopLifetime(args);
        }

        public static AppBuilder BuildAvaloniaApp() => Platform.Configure(AppBuilder.Configure<App>());
    }
}
