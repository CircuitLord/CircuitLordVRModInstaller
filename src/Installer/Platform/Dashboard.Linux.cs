using System;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Threading;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.ApplicationLifetimes;
using Avalonia.Controls.Primitives;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Media.Imaging;
using Avalonia.Platform;
using Avalonia.Styling;
using Avalonia.Threading;
using Valve.VR;

namespace BigWalkVRInstaller
{
    // the installer lives in SteamVR's dashboard: the Steam library entry has SteamVR start it with OverlayArgument, and the tab's close button quits it
    public static partial class Platform
    {
        const string OverlayKey = "circuitlord.vrmodinstaller";
        const string LauncherKey = OverlayKey + ".launcher";
        const string OverlayName = "CircuitLord's VR Mod Installer";
        const string OverlayArgument = "--overlay";

        public static bool InDashboard => true;

        // the window renders offscreen, the dashboard host starts once the main loop runs
        public static AppBuilder Configure(AppBuilder builder) => builder
            .UseHeadless(new AvaloniaHeadlessPlatformOptions { UseHeadlessDrawing = false, FrameBufferFormat = PixelFormat.Rgba8888 })
            .UseSkia().WithInterFont()
            .AfterSetup(_ => Dispatcher.UIThread.Post(() => DashboardOverlay.Start(((IClassicDesktopStyleApplicationLifetime)Application.Current.ApplicationLifetime).MainWindow)));

        // registers the dashboard app with SteamVR and starts it, a running one opens the dashboard to itself
        public static bool RunDashboardLauncher(string[] args)
        {
            if (args.Length == 1 && args[0] == OverlayArgument) return false;
            // stays running while an install or launch finishes off the dashboard
            var running = FindProcess(command => command == Environment.ProcessPath + "\0" + OverlayArgument + "\0");
            if (running != 0)
            {
                if (kill(running, ShowSignal) != 0) throw new Exception("couldn't reach the running installer");
                return true;
            }
            // vrserver reads steam's game ids from the process environment and makes vrclient wait 2 seconds for an app key, so the launcher runs again without them
            if (Environment.GetEnvironmentVariable("SteamGameId") != null)
            {
                var info = new System.Diagnostics.ProcessStartInfo(Environment.ProcessPath);
                foreach (var name in new[] { "SteamGameId", "SteamOverlayGameId", "SteamAppId", "LD_PRELOAD" }) info.Environment.Remove(name);
                using (var launcher = System.Diagnostics.Process.Start(info)) launcher.WaitForExit();
                return true;
            }
            // matched by its path it would count as the overlay, which then couldn't start
            setenv("STEAMVR_APPKEY", LauncherKey, 1);
            InitOpenVR();
            var manifest = Path.Combine(AppContext.BaseDirectory, "dashboard.vrmanifest");
            File.WriteAllText(manifest, JsonSerializer.Serialize(new
            {
                source = "builtin",
                applications = new[]
                {
                    new
                    {
                        app_key = OverlayKey,
                        launch_type = "binary",
                        // vrserver reads the binary for its own platform's key
                        binary_path_linux_arm = Environment.ProcessPath,
                        arguments = OverlayArgument,
                        is_dashboard_overlay = true,
                        strings = new { en_us = new { name = OverlayName } }
                    }
                }
            }));
            Check(OpenVR.Applications.AddApplicationManifest(manifest, false));
            // installs before quitting off the dashboard had SteamVR start it with every session
            Check(OpenVR.Applications.SetApplicationAutoLaunch(OverlayKey, false));
            Check(OpenVR.Applications.LaunchDashboardOverlay(OverlayKey));
            OpenVR.Shutdown();
            return true;
        }

        // install-frame.sh's layout, game and mod files stay, steam removes its library entry with Remove non-Steam game
        public static void UninstallApp()
        {
            var data = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            var installDir = Path.Combine(data, "CircuitLordVRModInstaller") + Path.DirectorySeparatorChar;
            if (AppContext.BaseDirectory != installDir) throw new InvalidOperationException("only the installed app uninstalls itself, this one runs from " + AppContext.BaseDirectory);
            Check(OpenVR.Applications.RemoveApplicationManifest(Path.Combine(installDir, "dashboard.vrmanifest")));
            File.Delete(Path.Combine(data, "applications", "circuitlord-vr-mod-installer.desktop"));
            var script = "while kill -0 \"$1\" 2> /dev/null; do sleep 0.2; done; rm -rf \"$2\"";
            System.Diagnostics.Process.Start("/bin/sh", new[] { "-c", script, "sh", Environment.ProcessId.ToString(), installDir });
            ((IClassicDesktopStyleApplicationLifetime)Application.Current.ApplicationLifetime).Shutdown();
        }

        const int ShowSignal = 10; // SIGUSR1
        [DllImport("libc")] static extern int kill(int pid, int signal);
        [DllImport("libc")] static extern int setenv(string name, string value, int overwrite);

        static void InitOpenVR()
        {
            // SteamVR ships no ARM64 client library, Steam's is on every Frame
            NativeLibrary.SetDllImportResolver(typeof(OpenVR).Assembly, (name, assembly, path) =>
                name == "openvr_api" ? NativeLibrary.Load(Path.Combine(SteamRoot(), "steamrtarm64", "libopenvr_api.so")) : IntPtr.Zero);
            var error = EVRInitError.None;
            OpenVR.Init(ref error, EVRApplicationType.VRApplication_Overlay);
            if (error != EVRInitError.None) throw new Exception($"SteamVR isn't running: {error}");
        }

        static void Check<T>(T error) where T : Enum
        {
            if (Convert.ToInt32(error) != 0) throw new Exception($"SteamVR failed: {error}");
        }

        // renders the main window into a dashboard overlay and feeds it the laser pointer as mouse input
        static class DashboardOverlay
        {
            // overlays show near headset resolution, so the window renders at twice its size
            const double Scale = 2;
            const float WidthInMeters = 1.5f;

            [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
            [return: MarshalAs(UnmanagedType.I1)]
            delegate bool PollEvent(ulong overlay, IntPtr vrEvent, uint size);

            static Window _window;
            static ulong _overlay;
            static PollEvent _pollEvent;
            static IntPtr _event;
            static Point _pointer;
            static byte[] _frame, _shown;
            static uint _texture;
            static PixelSize _textureSize;
            static PosixSignalRegistration _showSignal;
            static bool _closing;
            static Action<Point, RawInputModifiers> _mouseMove;
            static Action<Point, MouseButton, RawInputModifiers> _mouseDown, _mouseUp;
            static Action<Point, Vector, RawInputModifiers> _mouseWheel;

            public static void Start(Window window)
            {
                _window = window;
                InitOpenVR();
                ulong thumbnail = 0;
                Check(OpenVR.Overlay.CreateDashboardOverlay(OverlayKey, OverlayName, ref _overlay, ref thumbnail));
                var icon = Path.Combine(AppContext.BaseDirectory, "dashboard.png");
                using (var bitmap = new Bitmap(AssetLoader.Open(new Uri("avares://CircuitLordVRModInstaller/app.ico")))) bitmap.Save(icon);
                Check(OpenVR.Overlay.SetOverlayFromFile(thumbnail, icon));
                Check(OpenVR.Overlay.SetOverlayWidthInMeters(_overlay, WidthInMeters));
                Check(OpenVR.Overlay.SetOverlayInputMethod(_overlay, VROverlayInputMethod.Mouse));
                Check(OpenVR.Overlay.SetOverlayFlag(_overlay, VROverlayFlags.SendVRSmoothScrollEvents, true));
                Check(OpenVR.Overlay.SetOverlayFlag(_overlay, VROverlayFlags.EnableControlBar, true));
                Check(OpenVR.Overlay.SetOverlayFlag(_overlay, VROverlayFlags.EnableControlBarClose, true));
                var mouse = new HmdVector2_t { v0 = (float)(window.ClientSize.Width * Scale), v1 = (float)(window.ClientSize.Height * Scale) };
                Check(OpenVR.Overlay.SetOverlayMouseScale(_overlay, ref mouse));
                PrepareWindow();
                PrepareEvents();
                _texture = Gl.CreateContextAndTexture();
                // the texture's first row is the frame's top, GL samples it as the bottom
                var bounds = new VRTextureBounds_t { uMin = 0, vMin = 1, uMax = 1, vMax = 0 };
                Check(OpenVR.Overlay.SetOverlayTextureBounds(_overlay, ref bounds));
                // the first frame is ready before the dashboard opens to it, also after an update restarts the installer
                using (var frame = _window.CaptureRenderedFrame()) ShowFrame(frame);
                OpenVR.Overlay.ShowDashboard(OverlayKey);
                new DispatcherTimer(TimeSpan.FromMilliseconds(33), DispatcherPriority.Background, (sender, e) => Update()).Start();
                // the steam library entry's launcher
                _showSignal = PosixSignalRegistration.Create((PosixSignal)ShowSignal, context =>
                {
                    context.Cancel = true;
                    Dispatcher.UIThread.Post(() => OpenVR.Overlay.ShowDashboard(OverlayKey));
                });
            }

            // the headless window renders at a fixed scale of 1 and opens popups as separate windows the frame wouldn't show
            static void PrepareWindow()
            {
                var impl = _window.PlatformImpl;
                impl.GetType().GetField("<RenderScaling>k__BackingField", BindingFlags.NonPublic | BindingFlags.Instance).SetValue(impl, Scale);
                ((Action<double>)impl.GetType().GetProperty("ScalingChanged").GetValue(impl)).Invoke(Scale);
                Application.Current.Styles.Add(new Style(x => x.OfType<Popup>()) { Setters = { new Setter(Popup.ShouldUseOverlayLayerProperty, true) } });
                ToolTip.SetServiceEnabled(_window, false);
                // the public input extensions render twice per event, so queued laser moves blocked the UI thread for seconds, the window's own input waits for the next capture
                var input = impl.GetType().GetInterfaces().Single(type => type.Name == "IHeadlessWindow");
                _mouseMove = input.GetMethod("MouseMove").CreateDelegate<Action<Point, RawInputModifiers>>(impl);
                _mouseDown = input.GetMethod("MouseDown").CreateDelegate<Action<Point, MouseButton, RawInputModifiers>>(impl);
                _mouseUp = input.GetMethod("MouseUp").CreateDelegate<Action<Point, MouseButton, RawInputModifiers>>(impl);
                _mouseWheel = input.GetMethod("MouseWheel").CreateDelegate<Action<Point, Vector, RawInputModifiers>>(impl);
            }

            // the bindings read events with the Windows struct layout, Linux packs VREvent_t to 4 bytes so its data starts at 12
            static void PrepareEvents()
            {
                var error = EVRInitError.None;
                var table = OpenVRInterop.GetGenericInterface("FnTable:" + OpenVR.IVROverlay_Version, ref error);
                Check(error);
                var poll = Marshal.ReadIntPtr(table, (int)Marshal.OffsetOf<IVROverlay>(nameof(IVROverlay.PollNextOverlayEvent)));
                _pollEvent = Marshal.GetDelegateForFunctionPointer<PollEvent>(poll);
                _event = Marshal.AllocHGlobal(Marshal.SizeOf<VREvent_t_Packed>());
            }

            static void Update()
            {
                var size = (uint)Marshal.SizeOf<VREvent_t_Packed>();
                while (_pollEvent(_overlay, _event, size)) HandleEvent();
                // a close during an install or launch quits once it's done
                if (_closing && !((MainWindow)_window).Busy) _window.Close();
                if (!OpenVR.Overlay.IsOverlayVisible(_overlay)) return;
                // each capture is a new bitmap in native memory, so free it now instead of in the finalizer
                using (var frame = _window.CaptureRenderedFrame()) ShowFrame(frame);
            }

            static void HandleEvent()
            {
                var type = (EVREventType)Marshal.ReadInt32(_event, 0);
                var x = BitConverter.Int32BitsToSingle(Marshal.ReadInt32(_event, 12));
                var y = BitConverter.Int32BitsToSingle(Marshal.ReadInt32(_event, 16));
                // mouse coordinates follow the flipped texture bounds, so they start at the top left like the window
                var point = new Point(x / Scale, y / Scale);
                switch (type)
                {
                    case EVREventType.VREvent_MouseMove: _pointer = point; _mouseMove(point, RawInputModifiers.None); break;
                    case EVREventType.VREvent_MouseButtonDown: _mouseDown(point, MouseButton.Left, RawInputModifiers.None); break;
                    case EVREventType.VREvent_MouseButtonUp: _mouseUp(point, MouseButton.Left, RawInputModifiers.None); break;
                    case EVREventType.VREvent_FocusLeave: _mouseMove(new Point(-1, -1), RawInputModifiers.None); break;
                    case EVREventType.VREvent_ScrollSmooth: _mouseWheel(_pointer, new Vector(x, y), RawInputModifiers.None); break;
                    case EVREventType.VREvent_OverlayClosed: _closing = true; break;
                    case EVREventType.VREvent_Quit:
                        OpenVR.System.AcknowledgeQuit_Exiting();
                        ((IClassicDesktopStyleApplicationLifetime)Application.Current.ApplicationLifetime).Shutdown();
                        break;
                }
            }

            // sends changed frames through one texture, SetOverlayRaw recreates it and flickers
            static void ShowFrame(WriteableBitmap bitmap)
            {
                var size = bitmap.PixelSize;
                var length = size.Width * size.Height * 4;
                if (_frame?.Length != length) (_frame, _shown) = (new byte[length], new byte[length]);
                using (var pixels = bitmap.Lock())
                {
                    if (pixels.Format != PixelFormat.Rgba8888) throw new Exception($"overlay frames must be RGBA, got {pixels.Format}");
                    for (var row = 0; row < size.Height; row++) Marshal.Copy(pixels.Address + row * pixels.RowBytes, _frame, row * size.Width * 4, size.Width * 4);
                }
                if (_frame.AsSpan().SequenceEqual(_shown)) return;
                var handle = GCHandle.Alloc(_frame, GCHandleType.Pinned);
                try { Gl.Upload(_texture, size != _textureSize, size, handle.AddrOfPinnedObject()); }
                finally { handle.Free(); }
                _textureSize = size;
                var texture = new Texture_t { handle = (IntPtr)_texture, eType = ETextureType.OpenGL, eColorSpace = EColorSpace.Auto };
                Check(OpenVR.Overlay.SetOverlayTexture(_overlay, ref texture));
                (_frame, _shown) = (_shown, _frame);
            }
        }

        // a surfaceless GL context on the UI thread, only to hold the overlay's texture
        static class Gl
        {
            const int PlatformSurfacelessMesa = 0x31DD, OpenGLApi = 0x30A2;
            const int Texture2D = 0x0DE1, MinFilter = 0x2801, MagFilter = 0x2800, Linear = 0x2601, Rgba8 = 0x8058, Rgba = 0x1908, UnsignedByte = 0x1401;

            [DllImport("libEGL.so.1")] static extern IntPtr eglGetPlatformDisplay(int platform, IntPtr nativeDisplay, IntPtr attributes);
            [DllImport("libEGL.so.1")] static extern bool eglInitialize(IntPtr display, out int major, out int minor);
            [DllImport("libEGL.so.1")] static extern bool eglBindAPI(int api);
            [DllImport("libEGL.so.1")] static extern IntPtr eglCreateContext(IntPtr display, IntPtr config, IntPtr share, IntPtr attributes);
            [DllImport("libEGL.so.1")] static extern bool eglMakeCurrent(IntPtr display, IntPtr draw, IntPtr read, IntPtr context);
            [DllImport("libOpenGL.so.0")] static extern void glGenTextures(int count, out uint texture);
            [DllImport("libOpenGL.so.0")] static extern void glBindTexture(int target, uint texture);
            [DllImport("libOpenGL.so.0")] static extern void glTexParameteri(int target, int name, int value);
            [DllImport("libOpenGL.so.0")] static extern void glTexImage2D(int target, int level, int internalFormat, int width, int height, int border, int format, int type, IntPtr pixels);
            [DllImport("libOpenGL.so.0")] static extern void glTexSubImage2D(int target, int level, int x, int y, int width, int height, int format, int type, IntPtr pixels);
            [DllImport("libOpenGL.so.0")] static extern void glFinish();

            public static uint CreateContextAndTexture()
            {
                var display = eglGetPlatformDisplay(PlatformSurfacelessMesa, IntPtr.Zero, IntPtr.Zero);
                if (display == IntPtr.Zero || !eglInitialize(display, out _, out _) || !eglBindAPI(OpenGLApi)) throw new Exception("EGL failed to start");
                var context = eglCreateContext(display, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero);
                if (context == IntPtr.Zero || !eglMakeCurrent(display, IntPtr.Zero, IntPtr.Zero, context)) throw new Exception("EGL failed to create a context");
                glGenTextures(1, out var texture);
                glBindTexture(Texture2D, texture);
                glTexParameteri(Texture2D, MinFilter, Linear);
                glTexParameteri(Texture2D, MagFilter, Linear);
                return texture;
            }

            // the upload finishes before SteamVR reads the texture
            public static void Upload(uint texture, bool resize, PixelSize size, IntPtr pixels)
            {
                glBindTexture(Texture2D, texture);
                if (resize) glTexImage2D(Texture2D, 0, Rgba8, size.Width, size.Height, 0, Rgba, UnsignedByte, pixels);
                else glTexSubImage2D(Texture2D, 0, 0, 0, size.Width, size.Height, Rgba, UnsignedByte, pixels);
                glFinish();
            }
        }
    }
}
