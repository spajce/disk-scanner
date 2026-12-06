//! Shell integration: reveal a path in the file manager, move items to the
//! trash, ask a yes/no question and follow the system appearance.
//!
//! Every entry point here has one implementation per platform in this file, so
//! the app calls the same names on Windows, macOS and Linux.

use std::process::Command;

#[cfg(windows)]
use windows_sys::Win32::UI::Shell::{
    SHFileOperationW, SHFILEOPSTRUCTW, FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION,
    FOF_NOERRORUI, FOF_SILENT,
};

/// True when Windows is set to light mode for apps
/// (`HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize` →
/// `AppsUseLightTheme`). Unreadable keys fall back to the dark default.
#[cfg(windows)]
pub fn system_prefers_light() -> bool {
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD,
    };

    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let value: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();

    let mut data: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    let mut kind: u32 = 0;
    // SAFETY: the two strings are NUL-terminated UTF-16 buffers that outlive the
    // call, and `data`/`size` describe a writable u32 for a DWORD query.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            &mut kind,
            &mut data as *mut u32 as *mut core::ffi::c_void,
            &mut size,
        )
    };
    status == 0 && data != 0
}

/// The appearance is asked of the desktop through a helper process, and the app
/// re-checks it every few seconds, so an answer is reused for a moment instead
/// of spawning one every time.
#[cfg(unix)]
fn cached_probe(probe: impl FnOnce() -> bool) -> bool {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    static LAST: OnceLock<Mutex<Option<(Instant, bool)>>> = OnceLock::new();
    let cache = LAST.get_or_init(|| Mutex::new(None));
    let Ok(mut slot) = cache.lock() else {
        // A poisoned lock only means another thread panicked here; the answer
        // itself is still available by asking again.
        return probe();
    };
    if let Some((at, value)) = *slot {
        if at.elapsed() < Duration::from_secs(10) {
            return value;
        }
    }
    let value = probe();
    *slot = Some((Instant::now(), value));
    value
}

/// True in light mode: `AppleInterfaceStyle` exists only while dark mode is on,
/// so its absence is the light answer. A machine where the key cannot be read
/// keeps the light default a stock desktop starts in.
#[cfg(target_os = "macos")]
pub fn system_prefers_light() -> bool {
    cached_probe(|| {
        Command::new("defaults")
            .args(["read", "-g", "AppleInterfaceStyle"])
            .output()
            .map(|output| {
                let text = String::from_utf8_lossy(&output.stdout).to_lowercase();
                !(output.status.success() && text.contains("dark"))
            })
            .unwrap_or(true)
    })
}

/// True in light mode: GNOME publishes the answer as a colour scheme, and a
/// theme whose name says "dark" settles it on desktops that do not.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn system_prefers_light() -> bool {
    cached_probe(|| {
        let read = |key: &str| -> Option<String> {
            let output = Command::new("gsettings")
                .args(["get", "org.gnome.desktop.interface", key])
                .output()
                .ok()?;
            if !output.status.success() {
                return None;
            }
            Some(String::from_utf8_lossy(&output.stdout).to_lowercase())
        };

        if let Some(scheme) = read("color-scheme") {
            if scheme.contains("dark") {
                return false;
            }
            if scheme.contains("light") || scheme.contains("default") {
                return true;
            }
        }
        match read("gtk-theme") {
            Some(theme) => !theme.contains("dark"),
            None => true,
        }
    })
}

/// Reveal `path` in Explorer: a folder opens itself, a file is selected inside
/// its parent. `is_dir` comes from the scan rather than the filesystem so a
/// folder that vanished since the scan still opens where the user expects.
#[cfg(windows)]
pub fn reveal(path: &str, is_dir: bool) {
    let status = if is_dir {
        Command::new("explorer.exe").arg(path).spawn()
    } else {
        Command::new("explorer.exe")
            .arg(format!("/select,{path}"))
            .spawn()
    };
    if let Err(error) = status {
        eprintln!("could not open Explorer: {error}");
    }
}

/// Reveal `path` in the desktop file manager: macOS selects the item inside its
/// parent with `open -R`, Linux opens the folder with `xdg-open`.
#[cfg(unix)]
pub fn reveal(path: &str, is_dir: bool) {
    // Finder's own command: `open` on a folder opens it, `open -R` selects the
    // item instead.
    #[cfg(target_os = "macos")]
    let (program, args): (&str, Vec<String>) = (
        "open",
        if is_dir {
            vec![path.to_string()]
        } else {
            vec!["-R".to_string(), path.to_string()]
        },
    );
    // Linux file managers have no "select" verb, so a file's parent opens.
    #[cfg(not(target_os = "macos"))]
    let (program, args): (&str, Vec<String>) = (
        "xdg-open",
        {
            let target = if is_dir {
                std::path::PathBuf::from(path)
            } else {
                std::path::Path::new(path)
                    .parent()
                    .map(|parent| parent.to_path_buf())
                    .unwrap_or_else(|| std::path::PathBuf::from(path))
            };
            vec![target.to_string_lossy().into_owned()]
        },
    );

    if let Err(error) = Command::new(program).args(&args).spawn() {
        eprintln!("could not open the file manager: {error}");
    }
}

/// What the navigation pane calls the machine. Windows has used "This PC"
/// since 8; macOS keeps the older and more familiar "This Mac".
#[cfg(windows)]
pub const VOLUMES_LABEL: &str = "THIS PC";
#[cfg(not(windows))]
pub const VOLUMES_LABEL: &str = "THIS MAC";

/// The desktop's word for its trash, for the labels that name it.
pub fn trash_name() -> &'static str {
    if cfg!(windows) {
        "Recycle Bin"
    } else if cfg!(target_os = "macos") {
        "Trash"
    } else {
        "trash"
    }
}

/// The desktop's file manager, for the "Reveal in …" label.
pub fn file_manager_name() -> &'static str {
    if cfg!(windows) {
        "Explorer"
    } else if cfg!(target_os = "macos") {
        "Finder"
    } else {
        "file manager"
    }
}

/// Open `url` in the user's browser: the release page, when the update card
/// offers one.
#[cfg(windows)]
pub fn open_url(url: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let open: Vec<u16> = "open\0".encode_utf16().collect();
    let url: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: both strings are NUL-terminated UTF-16 buffers that outlive the
    // call; the returned handle is only checked against "did it open".
    let handle = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            open.as_ptr(),
            url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if handle as isize <= 32 {
        eprintln!("could not open the browser (ShellExecuteW returned {handle:?})");
    }
}

#[cfg(unix)]
pub fn open_url(url: &str) {
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(not(target_os = "macos"))]
    let program = "xdg-open";

    if let Err(error) = Command::new(program).arg(url).spawn() {
        eprintln!("could not open the browser: {error}");
    }
}

/// Handle of the window that owns the current keyboard focus, used as the owner
/// of the confirmation box so it stays attached to this app.
#[cfg(windows)]
pub fn active_window() -> isize {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;

    unsafe { GetActiveWindow() as isize }
}

/// A shell dialog on Unix is its own process, so no owner handle is needed.
#[cfg(unix)]
pub fn active_window() -> isize {
    0
}

/// `Date modified` for one path as the file manager prints it: the local clock
/// in 12-hour form (`3/26/2025 10:49 pm`), together with the raw timestamp so
/// the list can sort on the real value instead of the text.
///
/// Both halves are read on a worker thread; a path that vanished since the scan
/// simply has no date.
pub fn modified(path: &str) -> Option<(std::time::SystemTime, String)> {
    let stamp = std::fs::metadata(path).ok()?.modified().ok()?;
    let label = format_local(stamp)?;
    Some((stamp, label))
}

/// A timestamp in the same `3/26/2025 10:49 pm` form, for dates that came from
/// the scan itself rather than from a file the list just opened.
pub fn format_timestamp(stamp: std::time::SystemTime) -> Option<String> {
    format_local(stamp)
}

/// One timestamp split into the parts of the machine's own clock.
///
/// The Stats calendar groups scans by the day the user actually scanned, and
/// the hour-of-day chart by their local hour, so those views cannot work from
/// UTC. The zone and its daylight-saving rules are applied by the platform,
/// the same way the Details table's timestamps are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    /// 0 is Sunday, matching both `SYSTEMTIME` and `tm`.
    pub weekday: u32,
}

#[cfg(windows)]
pub fn local_parts(stamp: std::time::SystemTime) -> Option<LocalTime> {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

    let since = stamp
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    // 100 ns ticks between 1601-01-01 (FILETIME epoch) and 1970-01-01.
    let ticks =
        (since.as_secs() + 11_644_473_600) * 10_000_000 + u64::from(since.subsec_nanos()) / 100;
    let file_time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let empty = SYSTEMTIME {
        wYear: 0,
        wMonth: 0,
        wDayOfWeek: 0,
        wDay: 0,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    let (mut utc, mut local) = (empty, empty);
    // SAFETY: both structures are stack values that outlive the calls, and a
    // null time-zone pointer means "the current zone".
    unsafe {
        if FileTimeToSystemTime(&file_time, &mut utc) == 0 {
            return None;
        }
        if SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0 {
            return None;
        }
    }

    Some(LocalTime {
        year: local.wYear as i32,
        month: local.wMonth as u32,
        day: local.wDay as u32,
        hour: local.wHour as u32,
        minute: local.wMinute as u32,
        weekday: local.wDayOfWeek as u32,
    })
}

#[cfg(unix)]
pub fn local_parts(stamp: std::time::SystemTime) -> Option<LocalTime> {
    let seconds = stamp.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: `tm` is a stack value written by `localtime_r`, and the input is
    // a plain integer.
    if unsafe { libc::localtime_r(&seconds, &mut tm) }.is_null() {
        return None;
    }
    Some(LocalTime {
        year: tm.tm_year + 1900,
        month: (tm.tm_mon + 1) as u32,
        day: tm.tm_mday as u32,
        hour: tm.tm_hour as u32,
        minute: tm.tm_min as u32,
        weekday: tm.tm_wday as u32,
    })
}

/// UTC → the machine's current time zone, then month/day/year and a 12-hour
/// clock.
fn format_local(stamp: std::time::SystemTime) -> Option<String> {
    let local = local_parts(stamp)?;
    let hour = match local.hour % 12 {
        0 => 12,
        other => other,
    };
    let suffix = if local.hour < 12 { "am" } else { "pm" };
    Some(format!(
        "{}/{}/{} {}:{:02} {}",
        local.month, local.day, local.year, hour, local.minute, suffix
    ))
}

#[cfg(windows)]
static ICON_TARGET: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// The app's own top-level window, for native dialogs and shell menus that want
/// to be owned by it. Zero when Windows has not shown it yet.
#[cfg(windows)]
pub fn main_window() -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::EnumWindows;

    // SAFETY: the callback only reads the window's process id and visibility and
    // stores into an atomic.
    unsafe {
        ICON_TARGET.store(0, std::sync::atomic::Ordering::SeqCst);
        EnumWindows(Some(find_own_window), 0);
        ICON_TARGET.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[cfg(unix)]
pub fn main_window() -> isize {
    0
}

#[cfg(windows)]
unsafe extern "system" fn find_own_window(
    hwnd: windows_sys::Win32::Foundation::HWND,
    _param: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::BOOL {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsWindowVisible};

    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == std::process::id() && IsWindowVisible(hwnd) != 0 {
        ICON_TARGET.store(hwnd as isize, std::sync::atomic::Ordering::SeqCst);
        return 0;
    }
    1
}

/// Give the top-level window the sunburst icon embedded by `build.rs`.
///
/// GPUI never sets `WM_SETICON`, so without this the taskbar and alt-tab fall
/// back to the generic application icon.
#[cfg(windows)]
pub fn apply_window_icon() {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, LoadImageW, SendMessageW, ICON_BIG, ICON_SMALL, IMAGE_ICON,
        LR_DEFAULTCOLOR, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, WM_SETICON,
    };

    let handle = main_window();
    if handle == 0 {
        return;
    }
    // SAFETY: the Win32 handles are checked for null before use; resource id 1
    // is the icon in `app.rc`.
    unsafe {
        let hwnd = handle as windows_sys::Win32::Foundation::HWND;
        let module = GetModuleHandleW(std::ptr::null());
        let id = 1 as *const u16;

        let big = LoadImageW(
            module,
            id,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXICON),
            GetSystemMetrics(SM_CYICON),
            LR_DEFAULTCOLOR,
        );
        let small = LoadImageW(
            module,
            id,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        );
        if !big.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, big as isize);
        }
        if !small.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, small as isize);
        }
    }
}

/// The sunburst mark drawn at 512 px, embedded so a binary that is not inside
/// a `.app` still has an icon to show.
#[cfg(target_os = "macos")]
const MAC_ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

/// Give the Dock the sunburst icon.
///
/// A bundled app is given its icon by `Info.plist` and `AppIcon.icns`, but the
/// binary can also be started straight out of the release archive or by
/// `cargo run`, and macOS then draws the generic application icon. Handing
/// `NSApplication` an image fixes every case, bundle or not.
#[cfg(target_os = "macos")]
// The `objc` crate is old enough that its macros expand to `cfg(cargo-clippy)`
// checks that current rustc warns about; the expansion is not ours to edit.
#[allow(unexpected_cfgs)]
pub fn apply_window_icon() {
    use objc::runtime::Object;
    use objc::{class, msg_send, sel, sel_impl};
    use std::ffi::c_void;

    // SAFETY: the two Foundation objects are created here and released with
    // `autorelease` so they live for the call; every message is sent to an
    // object that a successful reply created, and the class lookups are for
    // AppKit/Foundation classes that are linked into the process.
    unsafe {
        let data: *mut Object = msg_send![
            class!(NSData),
            dataWithBytes: MAC_ICON_PNG.as_ptr() as *const c_void
            length: MAC_ICON_PNG.len()
        ];
        if data.is_null() {
            return;
        }
        let image: *mut Object = msg_send![class!(NSImage), alloc];
        let image: *mut Object = msg_send![image, initWithData: data];
        if image.is_null() {
            return;
        }
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, setApplicationIconImage: image];
        let _: *mut Object = msg_send![image, autorelease];
    }
}

/// Linux takes the icon from the desktop entry that `app_id` matches, so a
/// window icon of its own would only be a second source of truth.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn apply_window_icon() {}

/// Ask a yes/no question in a native Windows message box.
///
/// Runs on a background thread so the UI keeps painting while it is open; the
/// default button is **No**, and closing the box answers No.
#[cfg(windows)]
pub fn confirm(owner: isize, title: &str, text: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO, IDYES,
    };

    let to_wide = |value: &str| -> Vec<u16> {
        value
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<u16>>()
    };
    let text = to_wide(text);
    let title = to_wide(title);

    // SAFETY: both strings are NUL-terminated UTF-16 and outlive the call; the
    // owner handle is a plain window handle owned by this process.

    let answer = unsafe {
        MessageBoxW(
            owner as *mut core::ffi::c_void,
            text.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };

    answer == IDYES
}

/// Move `path` to the Recycle Bin. Returns a human readable error on failure.
#[cfg(windows)]
pub fn recycle(path: &str) -> Result<(), String> {
    let target = std::path::Path::new(path);
    if target.parent().is_none() {
        return Err("refusing to delete a drive root".to_string());
    }
    if !target.exists() {
        return Err(format!("{} no longer exists", path));
    }

    // `pFrom` is a double-NUL terminated list of paths.
    let mut from: Vec<u16> = path.encode_utf16().collect();
    from.push(0);
    from.push(0);

    let mut operation = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE as u32,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };

    let code = unsafe { SHFileOperationW(&mut operation) };
    if operation.fAnyOperationsAborted != 0 {
        return Err("delete was cancelled".to_string());
    }
    if code != 0 {
        return Err(format!("could not move to the Recycle Bin (error {code})"));
    }
    Ok(())
}

/// A tiny hidden window, created on the calling thread, so that thread can own
/// a popup menu.
///
/// `TrackPopupMenuEx` only services a menu through a window that belongs to the
/// thread showing it, and the frame belongs to the main thread. This hands a
/// worker thread a window of its own; it is never shown.
///
/// The window procedure also relays the menu messages the shell needs while a
/// menu is open. Cascade submenus (`Send to`, `Open with`, every application
/// submenu) are filled in on demand through `IContextMenu3::HandleMenuMsg2`,
/// and the only window that receives those messages is the menu's owner.
#[cfg(windows)]
mod menu_owner {
    use std::cell::RefCell;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, WM_DRAWITEM,
        WM_INITMENUPOPUP, WM_MEASUREITEM, WNDCLASSW, WS_POPUP,
    };

    /// `IContextMenu3::HandleMenuMsg2`. Returns a `HRESULT`; `S_OK` means the
    /// shell has already answered the message.
    pub type HandleMenuMsg2 =
        unsafe extern "system" fn(*mut core::ffi::c_void, u32, usize, isize, *mut isize) -> i32;

    thread_local! {
        static OWNER: RefCell<Option<HWND>> = const { RefCell::new(None) };
        static HOOK: RefCell<Option<(*mut core::ffi::c_void, HandleMenuMsg2)>> =
            const { RefCell::new(None) };
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        message: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        // These three arrive only on the owner while a menu is up. Handing them
        // to the shell is what fills a submenu in and sizes its items; without
        // it a cascade opens empty and its rows do nothing.
        if matches!(message, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM) {
            if let Some((object, handle)) = HOOK.with(|slot| *slot.borrow()) {
                let mut result: isize = 0;
                if handle(object, message, wparam, lparam, &mut result) == 0 {
                    return result;
                }
            }
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }

    /// Let the owner window route menu messages to `object` until [`unhook`].
    pub fn hook(object: *mut core::ffi::c_void, handle: HandleMenuMsg2) {
        HOOK.with(|slot| *slot.borrow_mut() = Some((object, handle)));
    }

    pub fn unhook() {
        HOOK.with(|slot| *slot.borrow_mut() = None);
    }

    /// Destroy this thread's owner window. The handle lives in a thread-local
    /// and the menu runs on a short-lived thread, so without this every menu
    /// would leak one hidden window.
    pub fn release() {
        let handle = OWNER.with(|slot| slot.borrow_mut().take());
        if let Some(handle) = handle {
            unsafe { DestroyWindow(handle) };
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// The owner window for this thread, created on first use.
    pub fn get() -> HWND {
        OWNER.with(|slot| {
            let mut slot = slot.borrow_mut();
            if let Some(handle) = *slot {
                return handle;
            }
            let class_name = wide("DiskScannerMenuOwner");
            let module = unsafe { GetModuleHandleW(std::ptr::null()) };
            let class = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: module,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
            };
            unsafe { RegisterClassW(&class) };
            let handle = unsafe {
                CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    class_name.as_ptr(),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    module,
                    std::ptr::null(),
                )
            };
            *slot = Some(handle);
            handle
        })
    }
}

/// Show the Windows shell's own context menu for `path`, the way Explorer does.
///
/// The menu is built by the shell (`IContextMenu`), so it carries the verbs the
/// machine actually has — Open, Open with, Properties, Send to, Delete, and any
/// application that registered one. It blocks while it is open, so call it from
/// a background thread; the choice is carried out by the shell itself.
///
/// Returns whether a verb was invoked, so the caller can refresh what it shows.
/// `open` is cleared the moment the popup closes, which is before any verb runs,
/// so a press that lands while the verb works is treated as a new request.
#[cfg(windows)]
pub fn context_menu(path: &str, open: &std::sync::atomic::AtomicBool) -> bool {
    use windows_sys::Win32::Foundation::{HWND, POINT};
    use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows_sys::Win32::UI::Shell::{
        SHBindToParent, SHParseDisplayName, CMINVOKECOMMANDINFOEX, CMF_NORMAL,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreatePopupMenu, DestroyMenu, GetCursorPos, PostMessageW, SetForegroundWindow,
        TrackPopupMenuEx, SW_SHOWNORMAL, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_NULL,
    };

    /// `CMIC_MASK_UNICODE`: the `W` fields of the invoke structure are used.
    const CMIC_MASK_UNICODE: u32 = 0x0000_4000;

    // {000214E6-0000-0000-C000-000000000046}: IShellFolder.
    const IID_ISHELLFOLDER: windows_sys::core::GUID =
        windows_sys::core::GUID::from_u128(0x0002_14e6_0000_0000_c000_0000_0000_0046);
    // {000214E4-0000-0000-C000-000000000046}: IContextMenu.
    const IID_ICONTEXTMENU: windows_sys::core::GUID =
        windows_sys::core::GUID::from_u128(0x0002_14e4_0000_0000_c000_0000_0000_0046);
    // {BCFCE0A0-EC17-11D0-8D10-00A0C90F2719}: IContextMenu3.
    const IID_ICONTEXTMENU3: windows_sys::core::GUID =
        windows_sys::core::GUID::from_u128(0xbcfc_e0a0_ec17_11d0_8d10_00a0_c90f_2719);

    type Release = unsafe extern "system" fn(*mut core::ffi::c_void) -> u32;
    type QueryInterface = unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *const windows_sys::core::GUID,
        *mut *mut core::ffi::c_void,
    ) -> i32;
    type GetUIObjectOf = unsafe extern "system" fn(
        *mut core::ffi::c_void,
        HWND,
        u32,
        *const *mut ITEMIDLIST,
        *const windows_sys::core::GUID,
        *mut u32,
        *mut *mut core::ffi::c_void,
    ) -> i32;
    type QueryContextMenu =
        unsafe extern "system" fn(*mut core::ffi::c_void, *mut core::ffi::c_void, u32, u32, u32, u32)
            -> i32;
    type InvokeCommand =
        unsafe extern "system" fn(*mut core::ffi::c_void, *const CMINVOKECOMMANDINFOEX) -> i32;

    /// A COM object's virtual function slot. Callers pass the index of a method
    /// whose signature they know; the pointer is only read, never stored.
    unsafe fn slot<T: Copy>(object: *mut core::ffi::c_void, index: usize) -> Option<T> {
        if object.is_null() {
            return None;
        }
        // SAFETY: every COM object starts with a pointer to its vtable, and the
        // indices used below are the documented ones for these interfaces.
        let table = *(object as *mut *const usize);
        if table.is_null() {
            return None;
        }
        let entry = *table.add(index);
        if entry == 0 {
            return None;
        }
        Some(std::mem::transmute_copy(&entry))
    }

    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    // The worker thread needs a window of its own to own the popup; the frame
    // belongs to the thread that paints it.
    let owner = menu_owner::get();
    let frame_hwnd = main_window() as HWND;

    // SAFETY: everything handed to COM outlives the call that uses it, and each
    // interface is released before the apartment is closed. Shell menus are
    // documented to run on an STA thread, which the background thread becomes.
    unsafe {
        if CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            menu_owner::release();
            return false;
        }

        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        let mut attributes = 0u32;
        if SHParseDisplayName(
            wide.as_ptr(),
            std::ptr::null_mut(),
            &mut pidl,
            0,
            &mut attributes,
        ) < 0
        {
            menu_owner::release();
            CoUninitialize();
            return false;
        }

        let mut parent: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut child: *mut ITEMIDLIST = std::ptr::null_mut();
        let bound = SHBindToParent(pidl, &IID_ISHELLFOLDER, &mut parent, &mut child) >= 0;

        let mut menu_object: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut shown = false;
        if bound {
            if let Some(get_ui_object) = slot::<GetUIObjectOf>(parent, 10) {
                let created = get_ui_object(
                    parent,
                    owner,
                    1,
                    &child,
                    &IID_ICONTEXTMENU,
                    std::ptr::null_mut(),
                    &mut menu_object,
                ) >= 0;
                if created {
                    // Submenus are filled in on demand through IContextMenu3
                    // while the menu is up; without it a cascade renders empty
                    // and its rows do nothing.
                    let mut hook_object: *mut core::ffi::c_void = std::ptr::null_mut();
                    let handle_menu =
                        slot::<QueryInterface>(menu_object, 0).and_then(|query_interface| {
                            if query_interface(menu_object, &IID_ICONTEXTMENU3, &mut hook_object)
                                >= 0
                            {
                                slot::<menu_owner::HandleMenuMsg2>(hook_object, 7)
                            } else {
                                None
                            }
                        });
                    if let Some(handle) = handle_menu {
                        menu_owner::hook(hook_object, handle);
                    }

                    let menu = CreatePopupMenu();
                    let query = slot::<QueryContextMenu>(menu_object, 3);
                    let invoke = slot::<InvokeCommand>(menu_object, 4);
                    if !menu.is_null() {
                        if let (Some(query), Some(invoke)) = (query, invoke) {
                            // Ids 1.. are ours; the shell fills the menu in.
                            let filled = query(menu_object, menu, 0, 1, 0x7fff, CMF_NORMAL);
                            if filled >= 0 {
                                let mut point = POINT { x: 0, y: 0 };
                                GetCursorPos(&mut point);
                                // A popup only takes its first click and only
                                // dismisses on an outside click when its owner
                                // is the foreground window. The WM_NULL after
                                // it is the documented hand-back.
                                SetForegroundWindow(owner);
                                let command = TrackPopupMenuEx(
                                    menu,
                                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                                    point.x,
                                    point.y,
                                    owner,
                                    std::ptr::null(),
                                );
                                PostMessageW(owner, WM_NULL, 0, 0);
                                // The popup is gone as soon as the call
                                // returns, so say so now: the flag must not
                                // outlive the menu by however long a verb and
                                // its message pump take.
                                open.store(false, std::sync::atomic::Ordering::SeqCst);
                                // Hand the foreground back to the window the
                                // user was working in, instead of leaving it on
                                // this hidden owner that is about to die.
                                if !frame_hwnd.is_null() {
                                    SetForegroundWindow(frame_hwnd);
                                }
                                shown = command > 0;
                                if command > 0 {
                                    // The return value is the id the shell gave
                                    // the verb; the offset is what it expects.
                                    let ordinal = (command - 1) as usize;
                                    let mut info: CMINVOKECOMMANDINFOEX =
                                        std::mem::zeroed();
                                    info.cbSize = std::mem::size_of::<CMINVOKECOMMANDINFOEX>()
                                        as u32;
                                    info.fMask = CMIC_MASK_UNICODE;
                                    info.hwnd = frame_hwnd;
                                    info.lpVerb = ordinal as *const u8;
                                    info.lpVerbW = ordinal as *const u16;
                                    info.nShow = SW_SHOWNORMAL;
                                    info.ptInvoke = point;
                                    invoke(menu_object, &info);
                                    // Some verbs hand work back to the thread
                                    // that invoked them, so the apartment has
                                    // to keep pumping for a moment instead of
                                    // being closed under them.
                                    pump_for(std::time::Duration::from_millis(600));
                                }
                            }
                        }
                        DestroyMenu(menu);
                    }
                    menu_owner::unhook();
                    if let Some(release) = slot::<Release>(hook_object, 2) {
                        release(hook_object);
                    }
                    if let Some(release) = slot::<Release>(menu_object, 2) {
                        release(menu_object);
                    }
                }
            }
            if let Some(release) = slot::<Release>(parent, 2) {
                release(parent);
            }
        }
        windows_sys::Win32::UI::Shell::ILFree(pidl);
        menu_owner::release();
        CoUninitialize();
        shown
    }
}

/// Run `window`'s messages for a bounded time after a verb was invoked.
///
/// Some shell verbs hand work back to the thread that invoked them (the
/// properties sheet is the usual one). The thread would otherwise close its
/// apartment and exit before that work can run. Dispatching blocks while a
/// modal dialog opened here is up, so the pump ends with the dialog.
#[cfg(windows)]
unsafe fn pump_for(window: std::time::Duration) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    };

    let deadline = std::time::Instant::now() + window;
    let mut message: MSG = std::mem::zeroed();
    while std::time::Instant::now() < deadline {
        if PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) == 0 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            continue;
        }
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
}

/// The shell's context menu, as each desktop offers it.
///
/// Windows hands the item to the shell itself; macOS has no such call, so the
/// standard verbs are rebuilt as a real `NSMenu` (see [`macos_menu`]); Linux
/// has no cross-desktop equivalent and keeps the app's own two-row card.
///
/// Blocks while the menu is open, so call it from a background thread. Returns
/// whether the filesystem was changed, so the caller knows to walk again.
#[cfg(target_os = "macos")]
pub fn context_menu(path: &str, open: &std::sync::atomic::AtomicBool) -> bool {
    macos_menu::show(path, open)
}

/// Linux has no shell-wide item menu to ask for; the app keeps its own.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn context_menu(_path: &str, _open: &std::sync::atomic::AtomicBool) -> bool {
    false
}

/// Finder's own right-click menu cannot be borrowed: the entries third-party
/// apps add to it live in Finder Sync extensions, which the system only loads
/// inside a signed bundle, so there is no `IContextMenu` equivalent to call.
///
/// What is reachable are the standard file verbs, and those are rebuilt here
/// as a genuine `NSMenu`: Open, Open With (the applications LaunchServices says
/// can open the item), Show in Finder, Copy Path and Move to Trash. AppKit
/// tracks it, so it behaves like any other Mac menu — keyboard navigation,
/// submenus, dismissal by Esc — instead of the hand-drawn card the app paints
/// for itself where no such menu exists.
#[cfg(target_os = "macos")]
mod macos_menu {
    // The `objc` macros expand to `cfg(cargo-clippy)` checks that current
    // rustc warns about; the expansion is not ours to edit.
    #![allow(unexpected_cfgs)]

    use objc::runtime::{Class, Object, Sel};
    use objc::{class, msg_send, sel, sel_impl};
    use std::cell::Cell;
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::{mpsc, OnceLock};

    /// Every value LaunchServices accepts in the role mask.
    const LS_ROLES_ALL: u32 = 0xFFFF_FFFF;

    /// At most this many applications go under "Open With"; a machine with
    /// fifty handlers would otherwise push the rest of the menu off the screen.
    const MAX_OPEN_WITH: usize = 12;

    /// What a row asks for. The work is done on the calling thread once AppKit
    /// has finished tracking, so the menu itself only carries numbers.
    pub(super) enum Choice {
        Open,
        OpenWith(String),
        Reveal,
        CopyPath,
        Trash,
    }

    /// One row of the menu. `tag`s index `Menu::choices`, and are unique across
    /// submenus too, because a click reports only the tag.
    pub(super) enum Row {
        Separator,
        Item { title: String, tag: usize },
        Sub { title: String, items: Vec<(String, usize)> },
    }

    pub struct Menu {
        rows: Vec<Row>,
        choices: Vec<Choice>,
        /// Set from AppKit's action; -1 means the menu was dismissed.
        tag: AtomicIsize,
        /// Wakes the calling thread once the menu has closed.
        tx: mpsc::Sender<isize>,
    }

    // The menu AppKit is tracking right now. The click is delivered
    // synchronously, on the main thread, between the popup opening and closing,
    // so the menu it belongs to is always the one running there.
    thread_local! {
        static ACTIVE: Cell<*const Menu> = const { Cell::new(std::ptr::null()) };
    }

    /// `NSPoint`: two doubles, the layout AppKit expects by value.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: f64,
        y: f64,
    }

    #[link(name = "System")]
    extern "C" {
        /// The main dispatch queue, a single global in libdispatch.
        static _dispatch_main_q: u8;
        fn dispatch_async_f(
            queue: *mut c_void,
            context: *mut c_void,
            work: extern "C" fn(*mut c_void),
        );
    }

    #[link(name = "CoreServices", kind = "framework")]
    extern "C" {
        /// The applications that claim `url`; a CFArray of CFURLs the caller
        /// owns and must release.
        fn LSCopyApplicationURLsForURL(url: *const c_void, roles: u32) -> *const c_void;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(value: *const c_void);
    }

    /// Show the menu for `path` at the pointer and carry out what was chosen.
    pub fn show(path: &str, open: &std::sync::atomic::AtomicBool) -> bool {
        let (rows, choices) = build(path);
        let (tx, rx) = mpsc::channel();
        let menu = Menu {
            rows,
            choices,
            tag: AtomicIsize::new(-1),
            tx,
        };

        // The menu has to run on the main thread — AppKit tracks it in a nested
        // run loop there — while this thread waits: the pointer that goes to
        // `enter` stays valid because nothing returns until the menu is gone.
        let context = &menu as *const Menu as *mut c_void;
        // SAFETY: the queue and the callback are libdispatch's own; the context
        // outlives the call as explained above.
        unsafe {
            dispatch_async_f(
                &_dispatch_main_q as *const u8 as *mut c_void,
                context,
                enter,
            );
        }

        let chosen = rx.recv().unwrap_or(-1);
        // Cleared as soon as the menu is gone, before the verb runs, so a press
        // that lands while it works counts as a new request.
        open.store(false, Ordering::SeqCst);

        let Some(choice) = usize::try_from(chosen)
            .ok()
            .and_then(|index| menu.choices.get(index))
        else {
            return false;
        };
        perform(choice, path)
    }

    /// Carry out one row of the menu.
    ///
    /// Split from the popup so the verbs can be exercised without a pointer:
    /// everything except `Open` and `Reveal` — which start other applications —
    /// is drivable from a test. Returns whether the disk changed, which is what
    /// makes the window walk the folder again.
    pub(super) fn perform(choice: &Choice, path: &str) -> bool {
        match choice {
            Choice::Open => {
                if let Err(error) = std::process::Command::new("open").arg(path).spawn() {
                    eprintln!("could not open {path}: {error}");
                }
                false
            }
            Choice::OpenWith(application) => {
                let started = std::process::Command::new("open")
                    .args(["-a", application, path])
                    .spawn();
                if let Err(error) = started {
                    eprintln!("could not open {path} with {application}: {error}");
                }
                false
            }
            Choice::Reveal => {
                let is_dir = std::fs::metadata(path)
                    .map(|meta| meta.is_dir())
                    .unwrap_or(false);
                super::reveal(path, is_dir);
                false
            }
            Choice::CopyPath => {
                copy_path(path);
                false
            }
            Choice::Trash => {
                trash(path);
                true
            }
        }
    }

    /// The rows for `path`, and the choice each tag stands for.
    pub(super) fn build(path: &str) -> (Vec<Row>, Vec<Choice>) {
        let mut rows = Vec::new();
        let mut choices = Vec::new();
        let push = |rows: &mut Vec<Row>, choices: &mut Vec<Choice>, title: &str, choice: Choice| {
            let tag = choices.len();
            choices.push(choice);
            rows.push(Row::Item {
                title: title.to_string(),
                tag,
            });
        };

        push(&mut rows, &mut choices, "Open", Choice::Open);

        let applications = applications_for(path);
        if !applications.is_empty() {
            let mut items = Vec::new();
            // The same application can be registered from two locations; one
            // row per name is what a reader expects, so the first wins.
            let mut named: Vec<String> = Vec::new();
            for application in applications {
                let tag = choices.len();
                // The row shows the application's name; the choice keeps the
                // bundle path, which is what `open -a` needs.
                let title = std::path::Path::new(&application)
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_else(|| application.clone());
                if named.iter().any(|seen| seen == &title) {
                    continue;
                }
                named.push(title.clone());
                choices.push(Choice::OpenWith(application));
                items.push((title, tag));
            }
            rows.push(Row::Sub {
                title: "Open With".to_string(),
                items,
            });
        }

        rows.push(Row::Separator);
        let is_dir = std::fs::metadata(path).map(|meta| meta.is_dir()).unwrap_or(false);
        let reveal = if is_dir { "Open in Finder" } else { "Show in Finder" };
        push(&mut rows, &mut choices, reveal, Choice::Reveal);
        push(&mut rows, &mut choices, "Copy Path", Choice::CopyPath);

        // A volume root has no parent to trash it into, and the app refuses
        // that everywhere else too.
        if std::path::Path::new(path).parent().is_some() {
            rows.push(Row::Separator);
            push(&mut rows, &mut choices, "Move to Trash", Choice::Trash);
        }

        (rows, choices)
    }

    /// The applications LaunchServices says can open `path`, by bundle path.
    pub(super) fn applications_for(path: &str) -> Vec<String> {
        // SAFETY: both calls are LaunchServices/Foundation queries; the array
        // returned is owned here and released below.
        unsafe {
            let url: *mut Object = msg_send![class!(NSURL), fileURLWithPath: ns_string(path)];
            if url.is_null() {
                return Vec::new();
            }
            let apps = LSCopyApplicationURLsForURL(url as *const c_void, LS_ROLES_ALL) as *mut Object;
            if apps.is_null() {
                return Vec::new();
            }
            // A CFArray of CFURLs is toll-free bridged with NSArray/NSURL, so
            // the Objective-C messages below read it directly.
            let count: usize = msg_send![apps, count];
            let mut out: Vec<String> = Vec::new();
            for index in 0..count.min(MAX_OPEN_WITH * 2) {
                let app: *mut Object = msg_send![apps, objectAtIndex: index];
                let app_path_obj: *mut Object = msg_send![app, path];
                let app_path = nsstring_to_string(app_path_obj);
                if app_path.is_empty() || out.contains(&app_path) {
                    continue;
                }
                out.push(app_path);
                if out.len() >= MAX_OPEN_WITH {
                    break;
                }
            }
            CFRelease(apps as *const c_void);
            out
        }
    }

    /// Runs on the main thread: make the menu, hand it to AppKit, report back.
    extern "C" fn enter(context: *mut c_void) {
        // SAFETY: `show` keeps the menu alive until this thread answers.
        let menu = unsafe { &*(context as *const Menu) };
        // SAFETY: this is the main thread, which has a run loop to drain it.
        unsafe {
            let pool: *mut Object = msg_send![class!(NSAutoreleasePool), new];
            let chosen = menu.track();
            let _ = menu.tx.send(chosen);
            let _: () = msg_send![pool, drain];
        }
    }

    impl Menu {
        /// Build and run the AppKit menu; returns the tag chosen, or -1.
        ///
        /// # Safety
        /// Must run on the main thread.
        unsafe fn track(&self) -> isize {
            let menu: *mut Object = msg_send![class!(NSMenu), new];
            if menu.is_null() {
                return -1;
            }
            let _: *mut Object = msg_send![menu, autorelease];

            let target: *mut Object = msg_send![target_class(), new];
            let _: *mut Object = msg_send![target, autorelease];
            ACTIVE.with(|slot| slot.set(self as *const Menu));

            for row in &self.rows {
                match row {
                    Row::Separator => {
                        let separator: *mut Object = msg_send![class!(NSMenuItem), separatorItem];
                        let _: () = msg_send![menu, addItem: separator];
                    }
                    Row::Item { title, tag } => {
                        let item = self.item(title, *tag, target);
                        let _: () = msg_send![menu, addItem: item];
                    }
                    Row::Sub { title, items } => {
                        let submenu: *mut Object = msg_send![class!(NSMenu), new];
                        let _: *mut Object = msg_send![submenu, autorelease];
                        let _: () = msg_send![submenu, setTitle: ns_string(title)];
                        for (item_title, tag) in items {
                            let item = self.item(item_title, *tag, target);
                            let _: () = msg_send![submenu, addItem: item];
                        }
                        let holder: *mut Object = msg_send![class!(NSMenuItem), new];
                        let _: *mut Object = msg_send![holder, autorelease];
                        let _: () = msg_send![holder, setTitle: ns_string(title)];
                        let _: () = msg_send![holder, setSubmenu: submenu];
                        let _: () = msg_send![menu, addItem: holder];
                    }
                }
            }

            let point: Point = msg_send![class!(NSEvent), mouseLocation];
            // `inView: nil` puts the menu at a screen coordinate, which is what
            // `mouseLocation` reports, so it opens under the pointer.
            let _: bool = msg_send![
                menu,
                popUpMenuPositioningItem: std::ptr::null_mut::<Object>()
                atLocation: point
                inView: std::ptr::null_mut::<Object>()
            ];

            ACTIVE.with(|slot| slot.set(std::ptr::null()));
            self.tag.load(Ordering::SeqCst)
        }

        /// One clickable row, wired to the target's single action.
        ///
        /// # Safety
        /// Main thread, with an autorelease pool in place.
        unsafe fn item(&self, title: &str, tag: usize, target: *mut Object) -> *mut Object {
            let item: *mut Object = msg_send![class!(NSMenuItem), new];
            let _: *mut Object = msg_send![item, autorelease];
            let _: () = msg_send![item, setTitle: ns_string(title)];
            let _: () = msg_send![item, setAction: sel!(dsItemChosen:)];
            let _: () = msg_send![item, setTarget: target];
            let _: () = msg_send![item, setTag: tag as isize];
            item
        }
    }

    /// The class AppKit sends the click to. Declared once, on first use.
    fn target_class() -> &'static Class {
        static CLASS: OnceLock<&'static Class> = OnceLock::new();
        CLASS.get_or_init(|| {
            let mut decl = objc::declare::ClassDecl::new("DSContextMenuTarget", class!(NSObject))
                .expect("DSContextMenuTarget is declared once");
            extern "C" fn chosen(_: &Object, _: Sel, sender: *mut Object) {
                // SAFETY: `sender` is the menu item AppKit handed us.
                let tag: isize = unsafe { msg_send![sender, tag] };
                ACTIVE.with(|slot| {
                    let menu = slot.get();
                    if !menu.is_null() {
                        // SAFETY: set while the menu is tracking, cleared after.
                        unsafe { (*menu).tag.store(tag, Ordering::SeqCst) };
                    }
                });
            }
            // The `objc` macros expand to `cfg(cargo-clippy)` checks that
            // current rustc warns about; the expansion is not ours to edit.
            #[allow(unexpected_cfgs)]
            unsafe {
                decl.add_method(
                    sel!(dsItemChosen:),
                    chosen as extern "C" fn(&Object, Sel, *mut Object),
                );
            }
            decl.register()
        })
    }

    /// An `NSString` from a Rust string. The class copies the bytes, so the
    /// temporary `CString` can go out of scope.
    fn ns_string(text: &str) -> *mut Object {
        let Ok(text) = CString::new(text) else {
            return std::ptr::null_mut();
        };
        // SAFETY: the pointer is NUL-terminated and only read during the call.
        unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
    }

    /// The bytes of an `NSString` as a Rust string.
    ///
    /// # Safety
    /// `text` must be an `NSString` or null.
    unsafe fn nsstring_to_string(text: *mut Object) -> String {
        if text.is_null() {
            return String::new();
        }
        let bytes: *const c_char = msg_send![text, UTF8String];
        if bytes.is_null() {
            return String::new();
        }
        CStr::from_ptr(bytes).to_string_lossy().into_owned()
    }

    /// Put `text` on the clipboard.
    fn copy_path(text: &str) {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let Ok(mut child) = Command::new("pbcopy")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
        else {
            return;
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        let _ = child.wait();
    }

    /// Move `path` to the Trash, the way Finder does — the item stays
    /// recoverable with *Put Back*.
    fn trash(path: &str) {
        if let Err(error) = super::trash_with_file_manager(path) {
            eprintln!("{error}");
        }
    }
}

/// Ask a yes/no question in a native dialog before anything is deleted.
///
/// macOS answers through `osascript`; Linux through whichever of the two
/// common dialog tools is installed. With no dialog available the answer is
/// No — refusing is better than deleting without asking.
#[cfg(unix)]
pub fn confirm(_owner: isize, title: &str, text: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "display dialog \"{text}\" with title \"{title}\" buttons {{\"No\", \"Yes\"}} default button \"No\"",
            text = escape_apple_script(text),
            title = escape_apple_script(title),
        );
        let Ok(output) = Command::new("osascript").args(["-e", &script]).output() else {
            return false;
        };
        return output.status.success()
            && String::from_utf8_lossy(&output.stdout).contains("button returned:Yes");
    }

    #[cfg(not(target_os = "macos"))]
    {
        let attempts: [(&str, Vec<&str>); 2] = [
            (
                "zenity",
                vec![
                    "--question",
                    "--no-wrap",
                    "--title",
                    title,
                    "--text",
                    text,
                ],
            ),
            ("kdialog", vec!["--title", title, "--yesno", text]),
        ];
        for (program, args) in attempts {
            match Command::new(program).args(&args).status() {
                Ok(status) => return status.success(),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return false,
            }
        }
        false
    }
}

/// Move `path` to the Trash through `NSFileManager`.
///
/// This is the move Finder makes, so the item keeps the *Put Back* entry that
/// restores it, and it needs no automation permission — the AppleScript route
/// this replaces asked to control Finder the first time the app deleted
/// anything.
#[cfg(target_os = "macos")]
fn trash_with_file_manager(path: &str) -> Result<(), String> {
    use objc::runtime::Object;
    use objc::{class, msg_send, sel, sel_impl};

    let c_path = std::ffi::CString::new(path).map_err(|error| error.to_string())?;
    // SAFETY: the strings are NUL-terminated for the call, both objects are
    // created here, and `error` is only read when the move reported failure.
    #[allow(unexpected_cfgs)]
    unsafe {
        let ns_path: *mut Object =
            msg_send![class!(NSString), stringWithUTF8String: c_path.as_ptr()];
        let url: *mut Object = msg_send![class!(NSURL), fileURLWithPath: ns_path];
        if url.is_null() {
            return Err(format!("{path} could not be turned into a file URL"));
        }
        let manager: *mut Object = msg_send![class!(NSFileManager), defaultManager];
        let mut error: *mut Object = std::ptr::null_mut();
        let moved: bool = msg_send![
            manager,
            trashItemAtURL: url
            resultingItemURL: std::ptr::null_mut::<Object>()
            error: &mut error
        ];
        if moved {
            return Ok(());
        }
        Err(error_text(error).unwrap_or_else(|| "could not move the item to the Trash".to_string()))
    }
}

/// The sentence inside an `NSError`, for messages that say what went wrong.
///
/// # Safety
/// `error` must be an `NSError` or null.
#[cfg(target_os = "macos")]
unsafe fn error_text(error: *mut objc::runtime::Object) -> Option<String> {
    use objc::runtime::Object;
    use objc::{msg_send, sel, sel_impl};

    if error.is_null() {
        return None;
    }
    #[allow(unexpected_cfgs)]
    unsafe {
        let description: *mut Object = msg_send![error, localizedDescription];
        if description.is_null() {
            return None;
        }
        let bytes: *const std::os::raw::c_char = msg_send![description, UTF8String];
        if bytes.is_null() {
            return None;
        }
        Some(std::ffi::CStr::from_ptr(bytes).to_string_lossy().into_owned())
    }
}

/// Move `path` to the desktop trash.
///
/// The glib and trash-cli tools pick the trash of the volume the item lives on;
/// without either, the freedesktop layout under the data directory is used,
/// which covers the home volume.
#[cfg(unix)]
pub fn recycle(path: &str) -> Result<(), String> {
    let target = std::path::Path::new(path);
    if target.parent().is_none() {
        return Err("refusing to delete a volume root".to_string());
    }
    if !target.exists() {
        return Err(format!("{path} no longer exists"));
    }

    #[cfg(target_os = "macos")]
    {
        return trash_with_file_manager(path);
    }

    #[cfg(not(target_os = "macos"))]
    {
        for program in ["gio", "trash-put"] {
            let mut command = Command::new(program);
            if program == "gio" {
                command.arg("trash");
            }
            match command.arg(path).status() {
                Ok(status) if status.success() => return Ok(()),
                Ok(_) => {
                    return Err(format!("{program} could not move the item to the trash"));
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(format!("could not run {program}: {error}")),
            }
        }
        trash_to_data_dir(path)
    }
}

/// `"...` and `\` are the two characters AppleScript string literals care
/// about, so the paths and titles handed to `osascript` are escaped first.
#[cfg(target_os = "macos")]
fn escape_apple_script(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// The freedesktop trash: `files/` holds the item, `info/` a small
/// `.trashinfo` recording where it came from so the desktop can restore it.
#[cfg(all(unix, not(target_os = "macos")))]
fn trash_to_data_dir(path: &str) -> Result<(), String> {
    let source = std::path::Path::new(path);
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|home| std::path::PathBuf::from(home).join(".local").join("share"))
        })
        .ok_or("no data directory to keep a trash in")?;
    let files = data.join("Trash").join("files");
    let info = data.join("Trash").join("info");
    for dir in [&files, &info] {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }

    let name = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or("refusing to delete a volume root")?;
    // Two items can share a name; the spec allows `.2`, `.3` suffixes.
    let mut candidate = name.clone();
    let mut counter = 1;
    while files.join(&candidate).exists() || info.join(format!("{candidate}.trashinfo")).exists() {
        counter += 1;
        candidate = format!("{name}.{counter}");
    }
    let moved = files.join(&candidate);
    std::fs::rename(source, &moved)
        .map_err(|error| format!("could not move the item to the trash: {error}"))?;

    let entry = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode(source),
        timestamp_utc()
    );
    if let Err(error) = std::fs::write(info.join(format!("{candidate}.trashinfo")), entry) {
        // Put the item back rather than leave a trash entry nothing can restore.
        let _ = std::fs::rename(&moved, source);
        return Err(format!("could not record the deletion: {error}"));
    }
    Ok(())
}

/// Percent-encode a path the way `.trashinfo` expects: everything outside the
/// URL-unreserved set becomes `%XX`.
#[cfg(all(unix, not(target_os = "macos")))]
fn percent_encode(path: &std::path::Path) -> String {
    use std::os::unix::ffi::OsStrExt;

    let mut out = String::new();
    for &byte in path.as_os_str().as_bytes() {
        let plain = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/');
        if plain {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `YYYY-MM-DDThh:mm:ss` in UTC, which is what `DeletionDate` carries.
#[cfg(all(unix, not(target_os = "macos")))]
fn timestamp_utc() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    let (days, rest) = ((seconds / 86_400) as i64, seconds % 86_400);
    // Days since 1970-01-01 → calendar date, without pulling in a date crate.
    let shifted = days + 719_468;
    let era = if shifted >= 0 { shifted } else { shifted - 146_096 } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_position = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_position + 2) / 5 + 1;
    let month = if month_position < 10 {
        month_position + 3
    } else {
        month_position - 9
    };
    let year = year_of_era + era * 400 + if month <= 2 { 1 } else { 0 };
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
        rest / 3_600,
        (rest % 3_600) / 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recycles_a_file_and_refuses_a_drive_root() {
        let dir = std::env::temp_dir().join(format!("disk-scanner-sys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let file = dir.join("recycle-me.txt");
        std::fs::write(&file, b"bye").expect("write fixture");

        recycle(file.to_str().expect("utf8 path")).expect("recycle should succeed");
        assert!(!file.exists(), "file should be out of the working tree");

        let _ = std::fs::remove_dir(&dir);
        #[cfg(windows)]
        assert!(recycle("C:\\").is_err(), "a drive root must be rejected");
        #[cfg(unix)]
        assert!(recycle("/").is_err(), "a volume root must be rejected");
    }

    /// The menu macOS shows has to carry the verbs a right click is expected to
    /// offer, and the trash has to be one of them — but never for a volume root.
    #[test]
    #[cfg(target_os = "macos")]
    fn the_menu_carries_the_standard_file_verbs() {
        let dir = std::env::temp_dir().join(format!("disk-scanner-menu-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let file = dir.join("notes.txt");
        std::fs::write(&file, b"hello").expect("write fixture");
        let path = file.to_str().expect("utf8 path");

        let (rows, choices) = macos_menu::build(path);
        let titles: Vec<String> = rows
            .iter()
            .map(|row| match row {
                macos_menu::Row::Separator => "—".to_string(),
                macos_menu::Row::Item { title, .. } => title.clone(),
                macos_menu::Row::Sub { title, .. } => format!("{title} ▸"),
            })
            .collect();
        assert_eq!(titles.first().map(String::as_str), Some("Open"));
        assert!(
            titles.iter().any(|title| title == "Show in Finder"),
            "a file is selected in Finder, not opened: {titles:?}"
        );
        assert!(titles.iter().any(|title| title == "Copy Path"), "{titles:?}");
        assert!(
            titles.iter().any(|title| title == "Move to Trash"),
            "{titles:?}"
        );
        assert!(
            choices
                .iter()
                .any(|choice| matches!(choice, macos_menu::Choice::Reveal)),
            "the reveal row has to be wired to something"
        );

        // A folder opens in Finder rather than being selected inside it.
        let folder_rows = macos_menu::build(dir.to_str().expect("utf8 path")).0;
        assert!(
            folder_rows.iter().any(|row| matches!(
                row,
                macos_menu::Row::Item { title, .. } if title == "Open in Finder"
            )),
            "a folder gets the Open in Finder wording"
        );

        // A volume root offers no delete, matching `recycle`'s refusal.
        let (root_rows, root_choices) = macos_menu::build("/");
        assert!(
            !root_choices
                .iter()
                .any(|choice| matches!(choice, macos_menu::Choice::Trash)),
            "a volume root must not be offered a trash"
        );
        assert!(
            !root_rows.iter().any(|row| matches!(
                row,
                macos_menu::Row::Item { title, .. } if title == "Move to Trash"
            )),
            "and the row must be gone too"
        );

        std::fs::remove_file(&file).ok();
        let _ = std::fs::remove_dir(&dir);
    }

    /// LaunchServices has to be able to name at least one application for a
    /// plain text file, or "Open With" would be an empty submenu.
    #[test]
    #[cfg(target_os = "macos")]
    fn open_with_finds_an_application() {
        let dir = std::env::temp_dir().join(format!("disk-scanner-openwith-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let file = dir.join("notes.txt");
        std::fs::write(&file, b"hello").expect("write fixture");

        let applications = macos_menu::applications_for(file.to_str().expect("utf8 path"));
        assert!(
            applications.iter().any(|path| path.ends_with(".app")),
            "expected an application bundle, got {applications:?}"
        );

        std::fs::remove_file(&file).ok();
        let _ = std::fs::remove_dir(&dir);
    }

    /// The rows have to reach the verbs they name: this drives the same
    /// function the menu calls once a row is picked, with no pointer involved.
    #[test]
    #[cfg(target_os = "macos")]
    fn the_rows_carry_out_their_verb() {
        let dir = std::env::temp_dir().join(format!("disk-scanner-verbs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let file = dir.join("copy-me.txt");
        std::fs::write(&file, b"hello").expect("write fixture");
        let path = file.to_str().expect("utf8 path");

        // Copy Path lands on the clipboard.
        assert!(
            !macos_menu::perform(&macos_menu::Choice::CopyPath, path),
            "copying a path does not change the disk"
        );
        let clipboard = std::process::Command::new("pbpaste")
            .output()
            .expect("pbpaste should run");
        assert_eq!(
            String::from_utf8_lossy(&clipboard.stdout),
            path,
            "the clipboard should hold the row's path"
        );

        // Move to Trash takes the file out of the folder and asks for a walk.
        let trashed = std::fs::copy(&file, dir.join("trash-me.txt")).is_ok();
        if trashed {
            let target = dir.join("trash-me.txt");
            let target_path = target.to_str().expect("utf8 path").to_string();
            assert!(
                macos_menu::perform(&macos_menu::Choice::Trash, &target_path),
                "a delete changes the disk, so the window has to walk again"
            );
            assert!(!target.exists(), "the file should be in the Trash");
        }

        std::fs::remove_file(&file).ok();
        let _ = std::fs::remove_dir(&dir);
    }
}
