using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.ApplicationLifetimes;
using Avalonia.Markup.Xaml;

namespace BigWalkVRInstaller
{
    public partial class App : Application
    {
        public override void Initialize()
        {
            AvaloniaXamlLoader.Load(this);
            // windows and popups take their font from this theme key
            Resources["ContentControlThemeFontFamily"] = Platform.Font;
        }

        public override void OnFrameworkInitializationCompleted()
        {
            // headless tests run without a desktop lifetime
            if (ApplicationLifetime is IClassicDesktopStyleApplicationLifetime desktop) desktop.MainWindow = new MainWindow();
            base.OnFrameworkInitializationCompleted();
        }

        public static T Resource<T>(string key) => (T)Current.FindResource(key);
    }
}
