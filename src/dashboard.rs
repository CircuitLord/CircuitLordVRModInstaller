use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::{CString, c_char, c_void};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use i_slint_core::partial_renderer::DirtyRegion;
use i_slint_renderer_skia::skia_safe::ColorType;
use i_slint_renderer_skia::software_surface::{RenderBuffer, SoftwareSurface};
use i_slint_renderer_skia::{SkiaRenderer, SkiaSharedContext};
use slint::platform::{EventLoopProxy, Platform, PointerEventButton, Renderer, WindowAdapter, WindowEvent};
use slint::{LogicalPosition, LogicalSize, PhysicalSize, PlatformError};

use crate::{log, platform};

// the installer lives in SteamVR's dashboard: the Steam library entry has SteamVR start it with OVERLAY_ARGUMENT, and the tab's close button quits it
const OVERLAY_KEY: &str = "circuitlord.vrmodinstaller";
const LAUNCHER_KEY: &str = "circuitlord.vrmodinstaller.launcher";
const OVERLAY_NAME: &str = "CircuitLord's VR Mod Installer";
const OVERLAY_ARGUMENT: &str = "--overlay";
const NOT_INSTALLED_MESSAGE: &str = "This copy isn't installed. Download and run install-frame.desktop from github.com/CircuitLord/CircuitLordVRModInstaller, then open the installer from your Steam library.";
// overlays show near headset resolution, so the window renders at twice its size
const SCALE: f32 = 2.0;
const WIDTH_IN_METERS: f32 = 1.5;
const WINDOW_SIZE: (u32, u32) = (720, 640);
// laser scrolls come in small steps
const SCROLL_SPEED: f32 = 50.0;
const FRAME_INTERVAL: Duration = Duration::from_millis(33);

static SHOW_REQUESTED: AtomicBool = AtomicBool::new(false);

fn install_dir() -> PathBuf {
    platform::local_app_data().join("CircuitLordVRModInstaller")
}

// install-frame.sh's copy, the only one that registers with SteamVR
fn is_installed(exe: &Path) -> bool {
    exe.parent() == Some(install_dir().as_path())
}

// registers the dashboard app with SteamVR and starts it, a running one opens the dashboard to itself
pub fn run_launcher(args: &[String]) -> Option<i32> {
    if args.len() == 1 && args[0] == OVERLAY_ARGUMENT {
        return None;
    }
    match launch() {
        Ok(()) => Some(0),
        Err(error) => {
            log::error("dashboard launcher failed", &error);
            Some(1)
        }
    }
}

fn launch() -> Result<()> {
    let exe = std::env::current_exe()?;
    if !is_installed(&exe) {
        if let Err(error) = std::process::Command::new("kdialog").arg("--title").arg(OVERLAY_NAME).arg("--error").arg(NOT_INSTALLED_MESSAGE).spawn() {
            log::write(format!("kdialog failed: {error}"));
        }
        bail!("not installed, runs from {}", exe.display());
    }
    // stays running while an install or launch finishes off the dashboard
    let overlay_command = format!("{}\0{OVERLAY_ARGUMENT}\0", exe.display());
    if let Some(running) = platform::find_process_by(|command| command == overlay_command) {
        if unsafe { libc::kill(running as i32, libc::SIGUSR1) } != 0 {
            bail!("couldn't reach the running installer");
        }
        return Ok(());
    }
    // vrserver reads steam's game ids from the process environment and makes vrclient wait 2 seconds for an app key, so the launcher runs again without them
    if std::env::var_os("SteamGameId").is_some() {
        let mut command = std::process::Command::new(&exe);
        for name in ["SteamGameId", "SteamOverlayGameId", "SteamAppId", "LD_PRELOAD"] {
            command.env_remove(name);
        }
        command.status()?;
        return Ok(());
    }
    // matched by its path it would count as the overlay, which then couldn't start
    unsafe { std::env::set_var("STEAMVR_APPKEY", LAUNCHER_KEY) };
    let vr = OpenVr::init()?;
    // SteamVR keeps the first registration of a key until it restarts, so a stray copy's would launch instead of ours and its running overlay fails the launch with ApplicationAlreadyRunning
    if let Some(registered) = vr.application_binary_path(OVERLAY_KEY)? && registered != exe {
        let stray = vr.application_process_id(OVERLAY_KEY);
        log::write(format!("removing stray registration {} pid {stray}", registered.display()));
        if stray != 0 {
            platform::kill_process(stray);
            // a killed process keeps an empty command line until it's reaped
            while std::fs::read(format!("/proc/{stray}/cmdline")).is_ok_and(|command| !command.is_empty()) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        vr.check(vr.remove_application_manifest(&registered.parent().unwrap().join("dashboard.vrmanifest")))?;
    }
    let manifest = exe.parent().unwrap().join("dashboard.vrmanifest");
    let json = serde_json::json!({
        "source": "builtin",
        "applications": [{
            "app_key": OVERLAY_KEY,
            "launch_type": "binary",
            // vrserver reads the binary for its own platform's key
            "binary_path_linux_arm": exe.to_string_lossy(),
            "arguments": OVERLAY_ARGUMENT,
            "is_dashboard_overlay": true,
            "strings": { "en_us": { "name": OVERLAY_NAME } }
        }]
    });
    std::fs::write(&manifest, json.to_string())?;
    vr.check(vr.add_application_manifest(&manifest))?;
    // installs before quitting off the dashboard had SteamVR start it with every session
    vr.check(vr.set_application_auto_launch(OVERLAY_KEY, false))?;
    vr.check(vr.launch_dashboard_overlay(OVERLAY_KEY))?;
    vr.shutdown();
    Ok(())
}

// install-frame.sh's layout, game and mod files stay, steam removes its library entry with Remove non-Steam game
pub fn uninstall_app() -> Result<()> {
    let exe = std::env::current_exe()?;
    if !is_installed(&exe) {
        bail!("only the installed app uninstalls itself, this one runs from {}", exe.display());
    }
    let install_dir = install_dir();
    OVERLAY.with(|overlay| {
        let overlay = overlay.borrow();
        let vr = &overlay.as_ref().unwrap().vr;
        vr.check(vr.remove_application_manifest(&install_dir.join("dashboard.vrmanifest")))
    })?;
    let _ = std::fs::remove_file(platform::local_app_data().join("applications").join("circuitlord-vr-mod-installer.desktop"));
    let script = "while kill -0 \"$1\" 2> /dev/null; do sleep 0.2; done; rm -rf \"$2\"";
    std::process::Command::new("/bin/sh").arg("-c").arg(script).arg("sh").arg(std::process::id().to_string()).arg(&install_dir).spawn()?;
    slint::quit_event_loop()?;
    Ok(())
}

// the window renders offscreen into a dashboard overlay, the laser pointer arrives as mouse events
pub fn install_platform() {
    let pixels = Rc::new(RefCell::new(Vec::new()));
    let renderer = SkiaRenderer::new_with_surface(&SkiaSharedContext::default(), Box::new(SoftwareSurface::from(OverlayBuffer(pixels.clone()))));
    let window = Rc::new_cyclic(|adapter: &std::rc::Weak<OverlayWindow>| OverlayWindow { window: slint::Window::new(adapter.clone()), renderer, pixels, needs_redraw: Cell::new(true) });
    let queue = Arc::new(Queue::default());
    slint::platform::set_platform(Box::new(DashboardPlatform { window, queue })).unwrap();
}

// rgba pixels skia draws into, uploaded to the overlay's texture after each frame
struct OverlayBuffer(Rc<RefCell<Vec<u8>>>);

impl RenderBuffer for OverlayBuffer {
    fn with_buffer(
        &self,
        _window: &slint::Window,
        size: PhysicalSize,
        render_callback: &mut dyn FnMut(NonZeroU32, NonZeroU32, ColorType, u8, &mut [u8]) -> Result<Option<DirtyRegion>, PlatformError>,
    ) -> Result<(), PlatformError> {
        let mut pixels = self.0.borrow_mut();
        pixels.resize((size.width * size.height * 4) as usize, 0);
        // age 0 repaints the whole frame
        render_callback(NonZeroU32::new(size.width).unwrap(), NonZeroU32::new(size.height).unwrap(), ColorType::RGBA8888, 0, &mut pixels)?;
        Ok(())
    }
}

struct OverlayWindow {
    window: slint::Window,
    renderer: SkiaRenderer,
    pixels: Rc<RefCell<Vec<u8>>>,
    needs_redraw: Cell<bool>,
}

impl WindowAdapter for OverlayWindow {
    fn window(&self) -> &slint::Window {
        &self.window
    }

    fn size(&self) -> PhysicalSize {
        texture_size()
    }

    fn renderer(&self) -> &dyn Renderer {
        &self.renderer
    }

    fn request_redraw(&self) {
        self.needs_redraw.set(true);
    }
}

fn texture_size() -> PhysicalSize {
    PhysicalSize::new((WINDOW_SIZE.0 as f32 * SCALE) as u32, (WINDOW_SIZE.1 as f32 * SCALE) as u32)
}

#[derive(Default)]
struct Queue {
    events: Mutex<(VecDeque<Box<dyn FnOnce() + Send>>, bool)>,
    wake: Condvar,
}

struct Proxy(Arc<Queue>);

impl EventLoopProxy for Proxy {
    fn quit_event_loop(&self) -> Result<(), slint::EventLoopError> {
        self.0.events.lock().unwrap().1 = true;
        self.0.wake.notify_one();
        Ok(())
    }

    fn invoke_from_event_loop(&self, event: Box<dyn FnOnce() + Send>) -> Result<(), slint::EventLoopError> {
        self.0.events.lock().unwrap().0.push_back(event);
        self.0.wake.notify_one();
        Ok(())
    }
}

struct DashboardPlatform {
    window: Rc<OverlayWindow>,
    queue: Arc<Queue>,
}

thread_local! {
    static OVERLAY: RefCell<Option<Overlay>> = const { RefCell::new(None) };
}

extern "C" fn on_show_signal(_: libc::c_int) {
    SHOW_REQUESTED.store(true, Ordering::SeqCst);
}

impl Platform for DashboardPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }

    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        Some(Box::new(Proxy(self.queue.clone())))
    }

    fn run_event_loop(&self) -> Result<(), PlatformError> {
        let window = &self.window.window;
        window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: SCALE });
        window.dispatch_event(WindowEvent::Resized { size: LogicalSize::new(WINDOW_SIZE.0 as f32, WINDOW_SIZE.1 as f32) });
        let overlay = Overlay::start().map_err(|error| PlatformError::Other(format!("{error:#}")))?;
        OVERLAY.with(|cell| *cell.borrow_mut() = Some(overlay));
        // the steam library entry's launcher
        unsafe { libc::signal(libc::SIGUSR1, on_show_signal as *const () as libc::sighandler_t) };
        let mut closing = false;
        let mut pointer = LogicalPosition::new(0.0, 0.0);
        let mut first_frame = true;
        loop {
            slint::platform::update_timers_and_animations();
            let events: Vec<_> = {
                let mut queue = self.queue.events.lock().unwrap();
                if queue.1 {
                    break;
                }
                queue.0.drain(..).collect()
            };
            for event in events {
                event();
            }
            // dispatched outside the overlay's borrow, clicks run app code that may use it
            let events = OVERLAY.with(|cell| cell.borrow().as_ref().unwrap().poll_events());
            let mut quit = false;
            for event in events {
                let x = f32::from_bits(event.data[0]);
                let y = f32::from_bits(event.data[1]);
                // mouse coordinates follow the flipped texture bounds, so they start at the top left like the window
                let point = LogicalPosition::new(x / SCALE, y / SCALE);
                match event.event_type {
                    EVENT_MOUSE_MOVE => {
                        pointer = point;
                        window.dispatch_event(WindowEvent::PointerMoved { position: point });
                    }
                    EVENT_MOUSE_BUTTON_DOWN => window.dispatch_event(WindowEvent::PointerPressed { position: point, button: PointerEventButton::Left }),
                    EVENT_MOUSE_BUTTON_UP => window.dispatch_event(WindowEvent::PointerReleased { position: point, button: PointerEventButton::Left }),
                    EVENT_FOCUS_LEAVE => window.dispatch_event(WindowEvent::PointerExited),
                    EVENT_SCROLL_SMOOTH => window.dispatch_event(WindowEvent::PointerScrolled { position: pointer, delta_x: x * SCROLL_SPEED, delta_y: y * SCROLL_SPEED }),
                    EVENT_OVERLAY_CLOSED => closing = true,
                    EVENT_QUIT => {
                        OVERLAY.with(|cell| cell.borrow().as_ref().unwrap().vr.acknowledge_quit_exiting());
                        quit = true;
                    }
                    _ => {}
                }
            }
            if quit {
                break;
            }
            // a close during an install or launch quits once it's done
            if closing && !crate::app::is_busy() {
                break;
            }
            OVERLAY.with(|cell| {
                let mut overlay = cell.borrow_mut();
                let overlay = overlay.as_mut().unwrap();
                if SHOW_REQUESTED.swap(false, Ordering::SeqCst) {
                    overlay.vr.show_dashboard(OVERLAY_KEY);
                }
                if first_frame || overlay.vr.is_overlay_visible(overlay.handle) {
                    if self.window.needs_redraw.take() {
                        overlay.render(&self.window.renderer, &self.window.pixels);
                    }
                }
                // the first frame is ready before the dashboard opens to it, also after an update restarts the installer
                if first_frame {
                    overlay.vr.show_dashboard(OVERLAY_KEY);
                    first_frame = false;
                }
            });
            let mut queue = self.queue.events.lock().unwrap();
            if queue.0.is_empty() && !queue.1 {
                let wait = slint::platform::duration_until_next_timer_update().map_or(FRAME_INTERVAL, |next| next.min(FRAME_INTERVAL));
                queue = self.queue.wake.wait_timeout(queue, wait).unwrap().0;
            }
            drop(queue);
        }
        OVERLAY.with(|cell| cell.borrow_mut().take().unwrap().vr.shutdown());
        Ok(())
    }
}

#[repr(C)]
struct VrEvent {
    event_type: u32,
    tracked_device_index: u32,
    event_age_seconds: f32,
    data: [u32; 12],
}

// Linux packs VREvent_t to 4 bytes, so its data starts at 12 and it's 60 bytes long
const _: () = assert!(std::mem::size_of::<VrEvent>() == 60);

const EVENT_MOUSE_MOVE: u32 = 300;
const EVENT_MOUSE_BUTTON_DOWN: u32 = 301;
const EVENT_MOUSE_BUTTON_UP: u32 = 302;
const EVENT_FOCUS_LEAVE: u32 = 304;
const EVENT_SCROLL_SMOOTH: u32 = 309;
const EVENT_OVERLAY_CLOSED: u32 = 534;
const EVENT_QUIT: u32 = 700;
const FLAG_SEND_SMOOTH_SCROLL: i32 = 131072;
const FLAG_ENABLE_CONTROL_BAR: i32 = 8388608;
const FLAG_ENABLE_CONTROL_BAR_CLOSE: i32 = 33554432;
const INPUT_METHOD_MOUSE: i32 = 1;

struct Overlay {
    vr: OpenVr,
    gl: Gl,
    handle: u64,
    texture: u32,
    texture_ready: bool,
}

impl Overlay {
    fn start() -> Result<Overlay> {
        let vr = OpenVr::init()?;
        let (handle, thumbnail) = vr.create_dashboard_overlay(OVERLAY_KEY, OVERLAY_NAME)?;
        let icon = std::env::current_exe()?.parent().unwrap().join("dashboard.png");
        std::fs::write(&icon, include_bytes!("../assets/app.png"))?;
        vr.check(vr.set_overlay_from_file(thumbnail, &icon))?;
        vr.check(vr.set_overlay_width_in_meters(handle, WIDTH_IN_METERS))?;
        vr.check(vr.set_overlay_input_method(handle, INPUT_METHOD_MOUSE))?;
        for flag in [FLAG_SEND_SMOOTH_SCROLL, FLAG_ENABLE_CONTROL_BAR, FLAG_ENABLE_CONTROL_BAR_CLOSE] {
            vr.check(vr.set_overlay_flag(handle, flag, true))?;
        }
        let size = texture_size();
        vr.check(vr.set_overlay_mouse_scale(handle, [size.width as f32, size.height as f32]))?;
        let gl = Gl::load()?;
        let texture = gl.create_context_and_texture()?;
        // the texture's first row is the frame's top, GL samples it as the bottom
        vr.check(vr.set_overlay_texture_bounds(handle, [0.0, 1.0, 1.0, 0.0]))?;
        Ok(Overlay { vr, gl, handle, texture, texture_ready: false })
    }

    fn poll_events(&self) -> Vec<VrEvent> {
        let mut events = Vec::new();
        let mut event: VrEvent = unsafe { std::mem::zeroed() };
        while self.vr.poll_next_overlay_event(self.handle, &mut event) {
            events.push(std::mem::replace(&mut event, unsafe { std::mem::zeroed() }));
        }
        events
    }

    // sends frames through one texture, SetOverlayRaw recreates it and flickers
    fn render(&mut self, renderer: &SkiaRenderer, pixels: &RefCell<Vec<u8>>) {
        if let Err(error) = renderer.render() {
            log::write(format!("overlay render failed: {error}"));
            return;
        }
        self.gl.upload(self.texture, !self.texture_ready, texture_size(), &pixels.borrow());
        self.texture_ready = true;
        let texture = Texture { handle: self.texture as usize as *mut c_void, texture_type: 1, color_space: 0 };
        if let Err(error) = self.vr.check(self.vr.set_overlay_texture(self.handle, &texture)) {
            log::error("overlay texture", &error);
        }
    }
}

#[repr(C)]
struct Texture {
    handle: *mut c_void,
    texture_type: i32,
    color_space: i32,
}

// function table indices of the interface versions below
const IVR_SYSTEM: &str = "FnTable:IVRSystem_026";
const IVR_APPLICATIONS: &str = "FnTable:IVRApplications_008";
const IVR_OVERLAY: &str = "FnTable:IVROverlay_028";
const SYSTEM_ACKNOWLEDGE_QUIT_EXITING: usize = 47;
const APPLICATIONS_ADD_MANIFEST: usize = 0;
const APPLICATIONS_REMOVE_MANIFEST: usize = 1;
const APPLICATIONS_LAUNCH_DASHBOARD_OVERLAY: usize = 9;
const APPLICATIONS_GET_PROCESS_ID: usize = 12;
const APPLICATIONS_GET_PROPERTY_STRING: usize = 14;
const APPLICATIONS_SET_AUTO_LAUNCH: usize = 17;
const OVERLAY_SET_FLAG: usize = 11;
const OVERLAY_SET_WIDTH_IN_METERS: usize = 22;
const OVERLAY_SET_TEXTURE_BOUNDS: usize = 30;
const OVERLAY_IS_VISIBLE: usize = 45;
const OVERLAY_POLL_NEXT_EVENT: usize = 48;
const OVERLAY_SET_INPUT_METHOD: usize = 50;
const OVERLAY_SET_MOUSE_SCALE: usize = 52;
const OVERLAY_SET_TEXTURE: usize = 60;
const OVERLAY_SET_FROM_FILE: usize = 63;
const OVERLAY_CREATE_DASHBOARD: usize = 67;
const OVERLAY_SHOW_DASHBOARD: usize = 72;
const APPLICATION_TYPE_OVERLAY: i32 = 2;
const APPLICATION_PROPERTY_BINARY_PATH: i32 = 13;
const APPLICATION_ERROR_UNKNOWN: i32 = 104;

// SteamVR's client through its C function tables
struct OpenVr {
    library: libloading::Library,
    system: *const *const c_void,
    applications: *const *const c_void,
    overlay: *const *const c_void,
}

fn c_string(text: &str) -> CString {
    CString::new(text).unwrap()
}

fn c_path(path: &Path) -> CString {
    CString::new(path.to_string_lossy().as_bytes()).unwrap()
}

macro_rules! vr_call {
    ($table:expr, $index:expr, fn($($arg:ty),*) -> $ret:ty, $($value:expr),*) => {{
        let function: unsafe extern "C" fn($($arg),*) -> $ret = unsafe { std::mem::transmute(*$table.add($index)) };
        unsafe { function($($value),*) }
    }};
}

impl OpenVr {
    fn init() -> Result<OpenVr> {
        // SteamVR ships no ARM64 client library, Steam's is on every Frame
        let path = Path::new(&platform::steam_root().unwrap()).join("steamrtarm64").join("libopenvr_api.so");
        let library = unsafe { libloading::Library::new(&path)? };
        let mut error = 0i32;
        unsafe {
            let init: libloading::Symbol<unsafe extern "C" fn(*mut i32, i32, *const c_char) -> u32> = library.get(b"VR_InitInternal2")?;
            init(&mut error, APPLICATION_TYPE_OVERLAY, std::ptr::null());
        }
        if error != 0 {
            bail!("SteamVR isn't running: error {error}");
        }
        let table = |name: &str| -> Result<*const *const c_void> {
            let mut error = 0i32;
            let name = c_string(name);
            let pointer = unsafe {
                let get: libloading::Symbol<unsafe extern "C" fn(*const c_char, *mut i32) -> *const c_void> = library.get(b"VR_GetGenericInterface")?;
                get(name.as_ptr(), &mut error)
            };
            if error != 0 || pointer.is_null() {
                bail!("SteamVR interface {name:?} unavailable: error {error}");
            }
            Ok(pointer as *const *const c_void)
        };
        let system = table(IVR_SYSTEM)?;
        let applications = table(IVR_APPLICATIONS)?;
        let overlay = table(IVR_OVERLAY)?;
        Ok(OpenVr { library, system, applications, overlay })
    }

    fn check(&self, error: i32) -> Result<()> {
        if error != 0 {
            return Err(anyhow!("SteamVR failed: error {error}"));
        }
        Ok(())
    }

    fn shutdown(self) {
        unsafe {
            let shutdown: libloading::Symbol<unsafe extern "C" fn()> = self.library.get(b"VR_ShutdownInternal").unwrap();
            shutdown();
        }
    }

    fn acknowledge_quit_exiting(&self) {
        vr_call!(self.system, SYSTEM_ACKNOWLEDGE_QUIT_EXITING, fn() -> (),);
    }

    fn add_application_manifest(&self, path: &Path) -> i32 {
        let path = c_path(path);
        vr_call!(self.applications, APPLICATIONS_ADD_MANIFEST, fn(*const c_char, bool) -> i32, path.as_ptr(), false)
    }

    fn remove_application_manifest(&self, path: &Path) -> i32 {
        let path = c_path(path);
        vr_call!(self.applications, APPLICATIONS_REMOVE_MANIFEST, fn(*const c_char) -> i32, path.as_ptr())
    }

    fn launch_dashboard_overlay(&self, key: &str) -> i32 {
        let key = c_string(key);
        vr_call!(self.applications, APPLICATIONS_LAUNCH_DASHBOARD_OVERLAY, fn(*const c_char) -> i32, key.as_ptr())
    }

    // none when the key isn't registered
    fn application_binary_path(&self, key: &str) -> Result<Option<PathBuf>> {
        let key = c_string(key);
        let mut buffer = vec![0u8; 4096];
        let mut error = 0i32;
        vr_call!(self.applications, APPLICATIONS_GET_PROPERTY_STRING, fn(*const c_char, i32, *mut c_char, u32, *mut i32) -> u32, key.as_ptr(), APPLICATION_PROPERTY_BINARY_PATH, buffer.as_mut_ptr() as *mut c_char, buffer.len() as u32, &mut error);
        if error == APPLICATION_ERROR_UNKNOWN {
            return Ok(None);
        }
        self.check(error)?;
        let path = std::ffi::CStr::from_bytes_until_nul(&buffer).unwrap();
        Ok(Some(PathBuf::from(path.to_string_lossy().into_owned())))
    }

    // 0 when it isn't running
    fn application_process_id(&self, key: &str) -> u32 {
        let key = c_string(key);
        vr_call!(self.applications, APPLICATIONS_GET_PROCESS_ID, fn(*const c_char) -> u32, key.as_ptr())
    }

    fn set_application_auto_launch(&self, key: &str, enabled: bool) -> i32 {
        let key = c_string(key);
        vr_call!(self.applications, APPLICATIONS_SET_AUTO_LAUNCH, fn(*const c_char, bool) -> i32, key.as_ptr(), enabled)
    }

    fn create_dashboard_overlay(&self, key: &str, name: &str) -> Result<(u64, u64)> {
        let (key, name) = (c_string(key), c_string(name));
        let (mut handle, mut thumbnail) = (0u64, 0u64);
        self.check(vr_call!(self.overlay, OVERLAY_CREATE_DASHBOARD, fn(*const c_char, *const c_char, *mut u64, *mut u64) -> i32, key.as_ptr(), name.as_ptr(), &mut handle, &mut thumbnail))?;
        Ok((handle, thumbnail))
    }

    fn set_overlay_from_file(&self, handle: u64, path: &Path) -> i32 {
        let path = c_path(path);
        vr_call!(self.overlay, OVERLAY_SET_FROM_FILE, fn(u64, *const c_char) -> i32, handle, path.as_ptr())
    }

    fn set_overlay_width_in_meters(&self, handle: u64, width: f32) -> i32 {
        vr_call!(self.overlay, OVERLAY_SET_WIDTH_IN_METERS, fn(u64, f32) -> i32, handle, width)
    }

    fn set_overlay_input_method(&self, handle: u64, method: i32) -> i32 {
        vr_call!(self.overlay, OVERLAY_SET_INPUT_METHOD, fn(u64, i32) -> i32, handle, method)
    }

    fn set_overlay_flag(&self, handle: u64, flag: i32, enabled: bool) -> i32 {
        vr_call!(self.overlay, OVERLAY_SET_FLAG, fn(u64, i32, bool) -> i32, handle, flag, enabled)
    }

    fn set_overlay_mouse_scale(&self, handle: u64, scale: [f32; 2]) -> i32 {
        vr_call!(self.overlay, OVERLAY_SET_MOUSE_SCALE, fn(u64, *const [f32; 2]) -> i32, handle, &scale)
    }

    // u min, v min, u max, v max
    fn set_overlay_texture_bounds(&self, handle: u64, bounds: [f32; 4]) -> i32 {
        vr_call!(self.overlay, OVERLAY_SET_TEXTURE_BOUNDS, fn(u64, *const [f32; 4]) -> i32, handle, &bounds)
    }

    fn set_overlay_texture(&self, handle: u64, texture: &Texture) -> i32 {
        vr_call!(self.overlay, OVERLAY_SET_TEXTURE, fn(u64, *const Texture) -> i32, handle, texture)
    }

    fn show_dashboard(&self, key: &str) {
        let key = c_string(key);
        vr_call!(self.overlay, OVERLAY_SHOW_DASHBOARD, fn(*const c_char) -> (), key.as_ptr());
    }

    fn is_overlay_visible(&self, handle: u64) -> bool {
        vr_call!(self.overlay, OVERLAY_IS_VISIBLE, fn(u64) -> bool, handle)
    }

    fn poll_next_overlay_event(&self, handle: u64, event: &mut VrEvent) -> bool {
        vr_call!(self.overlay, OVERLAY_POLL_NEXT_EVENT, fn(u64, *mut VrEvent, u32) -> bool, handle, event, std::mem::size_of::<VrEvent>() as u32)
    }
}

const PLATFORM_SURFACELESS_MESA: i32 = 0x31DD;
const OPENGL_API: i32 = 0x30A2;
const TEXTURE_2D: i32 = 0x0DE1;
const MIN_FILTER: i32 = 0x2801;
const MAG_FILTER: i32 = 0x2800;
const LINEAR: i32 = 0x2601;
const RGBA8: i32 = 0x8058;
const RGBA: i32 = 0x1908;
const UNSIGNED_BYTE: i32 = 0x1401;

// a surfaceless GL context on the UI thread, only to hold the overlay's texture
struct Gl {
    _egl: libloading::Library,
    gl: libloading::Library,
}

impl Gl {
    fn load() -> Result<Gl> {
        unsafe { Ok(Gl { _egl: libloading::Library::new("libEGL.so.1")?, gl: libloading::Library::new("libOpenGL.so.0")? }) }
    }

    fn create_context_and_texture(&self) -> Result<u32> {
        unsafe {
            let get_display: libloading::Symbol<unsafe extern "C" fn(i32, *mut c_void, *const isize) -> *mut c_void> = self._egl.get(b"eglGetPlatformDisplay")?;
            let initialize: libloading::Symbol<unsafe extern "C" fn(*mut c_void, *mut i32, *mut i32) -> u32> = self._egl.get(b"eglInitialize")?;
            let bind_api: libloading::Symbol<unsafe extern "C" fn(i32) -> u32> = self._egl.get(b"eglBindAPI")?;
            let create_context: libloading::Symbol<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *const i32) -> *mut c_void> = self._egl.get(b"eglCreateContext")?;
            let make_current: libloading::Symbol<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void) -> u32> = self._egl.get(b"eglMakeCurrent")?;
            let display = get_display(PLATFORM_SURFACELESS_MESA, std::ptr::null_mut(), std::ptr::null());
            let (mut major, mut minor) = (0, 0);
            if display.is_null() || initialize(display, &mut major, &mut minor) == 0 || bind_api(OPENGL_API) == 0 {
                bail!("EGL failed to start");
            }
            let context = create_context(display, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
            if context.is_null() || make_current(display, std::ptr::null_mut(), std::ptr::null_mut(), context) == 0 {
                bail!("EGL failed to create a context");
            }
            let gen_textures: libloading::Symbol<unsafe extern "C" fn(i32, *mut u32)> = self.gl.get(b"glGenTextures")?;
            let bind_texture: libloading::Symbol<unsafe extern "C" fn(i32, u32)> = self.gl.get(b"glBindTexture")?;
            let parameter: libloading::Symbol<unsafe extern "C" fn(i32, i32, i32)> = self.gl.get(b"glTexParameteri")?;
            let mut texture = 0;
            gen_textures(1, &mut texture);
            bind_texture(TEXTURE_2D, texture);
            parameter(TEXTURE_2D, MIN_FILTER, LINEAR);
            parameter(TEXTURE_2D, MAG_FILTER, LINEAR);
            Ok(texture)
        }
    }

    // the upload finishes before SteamVR reads the texture
    fn upload(&self, texture: u32, create: bool, size: PhysicalSize, pixels: &[u8]) {
        unsafe {
            let bind_texture: libloading::Symbol<unsafe extern "C" fn(i32, u32)> = self.gl.get(b"glBindTexture").unwrap();
            let image: libloading::Symbol<unsafe extern "C" fn(i32, i32, i32, i32, i32, i32, i32, i32, *const c_void)> = self.gl.get(b"glTexImage2D").unwrap();
            let sub_image: libloading::Symbol<unsafe extern "C" fn(i32, i32, i32, i32, i32, i32, i32, i32, *const c_void)> = self.gl.get(b"glTexSubImage2D").unwrap();
            let finish: libloading::Symbol<unsafe extern "C" fn()> = self.gl.get(b"glFinish").unwrap();
            bind_texture(TEXTURE_2D, texture);
            let start = pixels.as_ptr() as *const c_void;
            if create {
                image(TEXTURE_2D, 0, RGBA8, size.width as i32, size.height as i32, 0, RGBA, UNSIGNED_BYTE, start);
            } else {
                sub_image(TEXTURE_2D, 0, 0, 0, size.width as i32, size.height as i32, RGBA, UNSIGNED_BYTE, start);
            }
            finish();
        }
    }
}
