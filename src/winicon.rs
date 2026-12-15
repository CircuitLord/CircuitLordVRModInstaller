//! 窗口图标：Slint 只挂了小图标，任务栏右键菜单用的大图标需要自己补。

/// 枚举本进程的顶层窗口，找到主窗口后从 exe 的 ID 1 资源挂上大/小图标。
///
/// 不依赖窗口标题（标题会随语言变化），只认进程 ID + 有标题的顶层窗口。
#[cfg(windows)]
pub fn apply() {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR,
        LoadImageW, SendMessageW, WM_SETICON,
    };

    unsafe extern "system" fn find(
        hwnd: *mut core::ffi::c_void,
        lparam: isize,
    ) -> i32 {
        let slot = lparam as *mut *mut core::ffi::c_void;
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == GetCurrentProcessId() {
            let mut title = [0u16; 4];
            let len = windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW(
                hwnd,
                title.as_mut_ptr(),
                title.len() as i32,
            );
            if len > 0 {
                *slot = hwnd;
                return 0;
            }
        }
        1
    }

    let mut target: *mut core::ffi::c_void = std::ptr::null_mut();
    unsafe {
        EnumWindows(Some(find), &mut target as *mut _ as isize);
    }
    if target.is_null() {
        crate::log::write("winicon: no window found");
        return;
    }

    unsafe {
        // 必须传本 exe 的模块句柄；传 null 会去系统模块里找，必然取不到
        let hinst = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
        // 名字传 1 即 MAKEINTRESOURCE(1)，对应 build.rs 里的数字资源 ID
        let load = |size: i32| LoadImageW(hinst, 1usize as _, IMAGE_ICON, size, size, LR_DEFAULTCOLOR);
        let big = load(48);
        let small = load(16);
        if !big.is_null() {
            SendMessageW(target, WM_SETICON, ICON_BIG as usize, big as isize);
        }
        if !small.is_null() {
            SendMessageW(target, WM_SETICON, ICON_SMALL as usize, small as isize);
        }
        crate::log::write(format!(
            "winicon: hwnd={target:p} big={} small={}",
            !big.is_null(),
            !small.is_null()
        ));
    }
}

#[cfg(not(windows))]
pub fn apply() {}
