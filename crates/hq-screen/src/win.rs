//! Windows: GDI for pictures, `SendInput` for the pointer and keys, UI Automation for names
//! (`win_ui.rs`). It works only in a signed-in person's own session, so it is run there by
//! `hq-screen`, never by a service.
//!
//! What Windows itself keeps out, HQ cannot do either: the lock screen and the "allow this app to
//! make changes" prompt are a separate desktop, and a window running as administrator takes no
//! clicks or keys from a program that does not. Each is said plainly instead of failing quietly.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once};

use image::RgbImage;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HGLOBAL, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GdiFlush, GetDC, GetMonitorInfoW,
    HDC, HGDIOBJ, HMONITOR, MONITORINFO, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Power::{
    ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, GetUserObjectInformationW,
    OpenInputDesktop, UOI_NAME,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, MapVirtualKeyW,
    SendInput, VIRTUAL_KEY, VkKeyScanW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, EnumWindows, GA_ROOT, GWL_EXSTYLE,
    GetAncestor, GetCursorInfo, GetCursorPos, GetForegroundWindow, GetIconInfo, GetSystemMetrics,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, ICONINFO, IsIconic,
    IsWindowVisible, MONITORINFOF_PRIMARY, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_SWAPBUTTON,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SetCursorPos, SetForegroundWindow, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WindowFromPoint,
};
use windows::core::{BOOL, PWSTR};

use crate::{Button, Display, Element, Fail, Key, Modifier, Screen, private};

/// Seconds between telling Windows a person is here, while somebody looks.
const AWAKE_SECS: u64 = 30;
/// What the wheel counts for one notch.
const NOTCH: i32 = 120;
const CF_UNICODETEXT: u32 = 13;

const VK_SHIFT: u16 = 0x10;
const VK_CONTROL: u16 = 0x11;
const VK_MENU: u16 = 0x12;
const VK_LWIN: u16 = 0x5B;

const LOCKED: &str = "Windows is showing its lock screen or a permission prompt, which no program \
     can see or control. Ask the owner to unlock the PC or answer the prompt.";
const ADMIN: &str = "that window runs as administrator, and Windows does not let HQ click or type \
     into it. Ask the owner to do that part.";

#[derive(Default)]
pub(crate) struct Win {
    handles: Vec<crate::win_ui::Handle>,
}

fn failed(what: &str) -> Fail {
    ("screen_failed", format!("Windows did not let HQ {what}"))
}

/// Without this, a scaled display reports made-up sizes and every click lands off.
fn dpi_aware() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: the value is one of the system's constants; a second setting only returns an error.
        let _ =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    });
}

/// Services run in session 0, which has no screen anyone sees.
fn in_a_persons_session() -> bool {
    let mut session = 0u32;
    // SAFETY: `session` is a place for one number.
    let read = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
    read.is_ok() && session != 0
}

/// Whether the desktop taking input is the person's own, not the lock screen or a prompt.
fn desktop_is_theirs() -> bool {
    // SAFETY: opens the input desktop to read its name, and closes it.
    unsafe {
        let Ok(desktop) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS)
        else {
            return false;
        };
        let mut name = [0u16; 64];
        let read = GetUserObjectInformationW(
            HANDLE(desktop.0),
            UOI_NAME,
            Some(name.as_mut_ptr().cast::<c_void>()),
            (name.len() * 2) as u32,
            None,
        );
        let _ = CloseDesktop(desktop);
        let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
        read.is_ok() && String::from_utf16_lossy(&name[..end]).eq_ignore_ascii_case("default")
    }
}

fn token_elevated(process: HANDLE) -> Option<bool> {
    let mut token = HANDLE::default();
    let mut elevation = TOKEN_ELEVATION::default();
    let mut size = 0u32;
    // SAFETY: `token` and `elevation` are places of the sizes passed; the token is closed.
    unsafe {
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let read = GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast::<c_void>()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        );
        let _ = CloseHandle(token);
        read.ok()?;
    }
    Some(elevation.TokenIsElevated != 0)
}

fn process_of(window: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `pid` is a place for one number; a window that is gone leaves it zero.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

/// Whether this window runs as administrator and HQ does not.
fn above_us(window: HWND) -> bool {
    // SAFETY: the current process's handle needs no closing.
    let ours = token_elevated(unsafe { GetCurrentProcess() });
    if ours == Some(true) || window.is_invalid() {
        return false;
    }
    let pid = process_of(window);
    if pid == 0 {
        return false;
    }
    // SAFETY: the handle is closed below.
    let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
    else {
        return true;
    };
    let theirs = token_elevated(process);
    // SAFETY: opened just above, closed once.
    let _ = unsafe { CloseHandle(process) };
    // Its token is closed to us when it is above us.
    theirs.unwrap_or(true)
}

/// The program a process runs, without folder or `.exe`.
fn program_of(pid: u32) -> String {
    // SAFETY: the handle is closed below, and the buffer's length is passed with it.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let read = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        if read.is_err() {
            return String::new();
        }
        let path = String::from_utf16_lossy(&path[..(len as usize).min(path.len())]);
        let file = path.rsplit('\\').next().unwrap_or_default();
        match file.len().checked_sub(4) {
            Some(cut) if file.is_char_boundary(cut) && file[cut..].eq_ignore_ascii_case(".exe") => {
                file[..cut].to_string()
            }
            _ => file.to_string(),
        }
    }
}

fn title_of(window: HWND) -> String {
    let mut title = [0u16; 256];
    // SAFETY: the call is given the buffer with its length.
    let len = unsafe { GetWindowTextW(window, &mut title) };
    String::from_utf16_lossy(&title[..usize::try_from(len).unwrap_or(0).min(title.len())])
}

fn attribute<T: Default>(
    window: HWND,
    which: windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE,
) -> Option<T> {
    let mut out = T::default();
    // SAFETY: each caller names the plain type that attribute fills, and its size is passed.
    unsafe {
        DwmGetWindowAttribute(
            window,
            which,
            (&raw mut out).cast::<c_void>(),
            size_of::<T>() as u32,
        )
        .ok()?;
    }
    Some(out)
}

/// One window as the private-app rules see it. `None` for one that is not on the screen.
fn window(of: HWND, front: HWND) -> Option<private::Window> {
    // SAFETY: questions about a window handle; one that closed meanwhile answers with nothing.
    unsafe {
        if !IsWindowVisible(of).as_bool() || IsIconic(of).as_bool() {
            return None;
        }
    }
    // On another virtual desktop, or a suspended app: there but not drawn.
    if attribute::<u32>(of, DWMWA_CLOAKED).is_some_and(|c| c != 0) {
        return None;
    }
    let rect = match attribute::<RECT>(of, DWMWA_EXTENDED_FRAME_BOUNDS) {
        Some(rect) => rect,
        None => {
            let mut rect = RECT::default();
            // SAFETY: `rect` is a place for one rectangle.
            unsafe { GetWindowRect(of, &mut rect) }.ok()?;
            rect
        }
    };
    let width = u32::try_from(rect.right - rect.left)
        .ok()
        .filter(|w| *w > 0)?;
    let height = u32::try_from(rect.bottom - rect.top)
        .ok()
        .filter(|h| *h > 0)?;
    let mut app = program_of(process_of(of));
    // Store apps all sit in one host program: the window's name says which.
    if app.eq_ignore_ascii_case("ApplicationFrameHost") {
        app = title_of(of);
    }
    // SAFETY: reads one value of the window.
    let style = unsafe { GetWindowLongPtrW(of, GWL_EXSTYLE) } as u32;
    let see_through =
        WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0;
    Some(private::Window {
        app,
        x: rect.left,
        y: rect.top,
        width,
        height,
        solid: style & see_through == 0,
        focused: of == front,
        // A window that lets clicks through is an overlay, often as big as the screen.
        covers: style & WS_EX_TRANSPARENT.0 == 0,
        id: of.0 as u64,
        pid: process_of(of),
    })
}

unsafe extern "system" fn each_window(of: HWND, out: LPARAM) -> BOOL {
    // SAFETY: `out` is the vector the caller of `EnumWindows` passed, alive for the whole call.
    let out = unsafe { &mut *(out.0 as *mut Vec<HWND>) };
    out.push(of);
    true.into()
}

/// The top windows, front to back.
pub(crate) fn top_windows() -> Result<Vec<HWND>, Fail> {
    let mut all: Vec<HWND> = Vec::new();
    // SAFETY: the callback only pushes into `all`, which outlives the call.
    unsafe { EnumWindows(Some(each_window), LPARAM(&raw mut all as isize)) }
        .map_err(|_| failed("list the windows"))?;
    Ok(all)
}

unsafe extern "system" fn each_monitor(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    out: LPARAM,
) -> BOOL {
    // SAFETY: `out` is the vector the caller of `EnumDisplayMonitors` passed, alive for the call.
    let out = unsafe { &mut *(out.0 as *mut Vec<Display>) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` says its own size.
    if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        let r = info.rcMonitor;
        out.push(Display {
            index: out.len(),
            x: r.left,
            y: r.top,
            width: (r.right - r.left).max(0) as u32,
            height: (r.bottom - r.top).max(0) as u32,
            main: info.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    }
    true.into()
}

fn send(inputs: &[INPUT]) -> Result<(), Fail> {
    // SAFETY: the list and the size of one entry are passed.
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    match sent as usize == inputs.len() {
        true => Ok(()),
        false => Err(failed("send input")),
    }
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn keyboard(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// A key by its virtual code, with the scan code some programs read instead.
fn virtual_key(vk: u16, down: bool) -> INPUT {
    // SAFETY: a lookup with no pointers.
    let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as u16;
    // The navigation keys and the Windows key are the "extended" ones.
    let mut flags = match vk {
        0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0x5C => KEYEVENTF_EXTENDEDKEY,
        _ => KEYBD_EVENT_FLAGS(0),
    };
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    keyboard(vk, scan, flags)
}

/// A character as itself, whatever the keyboard layout.
fn unit(code: u16, down: bool) -> INPUT {
    let up = match down {
        true => KEYBD_EVENT_FLAGS(0),
        false => KEYEVENTF_KEYUP,
    };
    keyboard(0, code, KEYEVENTF_UNICODE | up)
}

fn named_key(key: Key) -> Option<u16> {
    Some(match key {
        Key::Return => 0x0D,
        Key::Tab => 0x09,
        Key::Escape => 0x1B,
        Key::Backspace => 0x08,
        Key::Delete => 0x2E,
        Key::Space => 0x20,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::End => 0x23,
        Key::Home => 0x24,
        Key::Left => 0x25,
        Key::Up => 0x26,
        Key::Right => 0x27,
        Key::Down => 0x28,
        Key::Function(n) => 0x70 + u16::from(n.checked_sub(1)?),
        // A phone's keys, refused before they get here.
        Key::Char(_) | Key::Back | Key::HomeScreen | Key::Recents | Key::Wake | Key::Lock => {
            return None;
        }
    })
}

/// Draws the pointer onto the picture: a copy of the screen leaves it out.
fn draw_pointer(on: HDC, display: &Display) {
    let mut info = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` says its own size; the bitmaps `GetIconInfo` hands over are freed here.
    unsafe {
        if GetCursorInfo(&mut info).is_err() || info.flags.0 & CURSOR_SHOWING.0 == 0 {
            return;
        }
        let mut icon = ICONINFO::default();
        if GetIconInfo(info.hCursor.into(), &mut icon).is_err() {
            return;
        }
        let _ = DrawIconEx(
            on,
            info.ptScreenPos.x - display.x - icon.xHotspot as i32,
            info.ptScreenPos.y - display.y - icon.yHotspot as i32,
            info.hCursor.into(),
            0,
            0,
            0,
            None,
            DI_NORMAL,
        );
        let _ = DeleteObject(HGDIOBJ(icon.hbmMask.0));
        let _ = DeleteObject(HGDIOBJ(icon.hbmColor.0));
    }
}

/// One copy of the display into memory, as bytes in blue, green, red, unused order.
fn copy_screen(display: &Display, screen: HDC) -> Option<Vec<u8>> {
    let (w, h) = (
        i32::try_from(display.width).ok()?,
        i32::try_from(display.height).ok()?,
    );
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            // Negative: rows from the top.
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let len = (display.width as usize)
        .checked_mul(display.height as usize)?
        .checked_mul(4)?;
    // SAFETY: the bitmap is `w` by `h` at four bytes a dot, so `bits` holds `len` bytes until the
    // bitmap is deleted; everything made here is freed before returning.
    unsafe {
        let memory = CreateCompatibleDC(Some(screen));
        if memory.is_invalid() {
            return None;
        }
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let Ok(bitmap) = bitmap else {
            let _ = DeleteDC(memory);
            return None;
        };
        let old = SelectObject(memory, HGDIOBJ(bitmap.0));
        let copied = BitBlt(
            memory,
            0,
            0,
            w,
            h,
            Some(screen),
            display.x,
            display.y,
            SRCCOPY | CAPTUREBLT,
        );
        if copied.is_ok() {
            draw_pointer(memory, display);
        }
        let _ = GdiFlush();
        let out = (copied.is_ok() && !bits.is_null())
            .then(|| std::slice::from_raw_parts(bits.cast::<u8>(), len).to_vec());
        SelectObject(memory, old);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(memory);
        out
    }
}

impl Screen for Win {
    fn platform(&self) -> &'static str {
        "windows"
    }

    fn displays(&mut self) -> Result<Vec<Display>, Fail> {
        dpi_aware();
        if !in_a_persons_session() {
            return Ok(Vec::new());
        }
        let mut out: Vec<Display> = Vec::new();
        // SAFETY: the callback only pushes into `out`, which outlives the call.
        let listed = unsafe {
            EnumDisplayMonitors(
                None,
                None,
                Some(each_monitor),
                LPARAM(&raw mut out as isize),
            )
        };
        match listed.as_bool() {
            true => Ok(out),
            false => Err(failed("list the displays")),
        }
    }

    fn no_display(&mut self) -> String {
        match in_a_persons_session() {
            false => "The HQ screen program is not running in the signed-in person's session, so \
                      it has no screen. On that PC, signed in, run `hq-screen install` in \
                      PowerShell."
                .into(),
            true => "Windows reports no display on this PC.".into(),
        }
    }

    fn missing(&mut self) -> Vec<&'static str> {
        Vec::new()
    }

    fn may(&mut self, _: Option<&crate::Action>) -> Result<(), Fail> {
        match desktop_is_theirs() {
            true => Ok(()),
            false => Err(("screen_denied", LOCKED.to_string())),
        }
    }

    fn capture(&mut self, display: &Display) -> Result<RgbImage, Fail> {
        dpi_aware();
        let broke = || ("capture_failed", "could not take the picture".to_string());
        // SAFETY: the whole screen's device context, released below.
        let screen = unsafe { GetDC(None) };
        if screen.is_invalid() {
            return Err(broke());
        }
        let pixels = copy_screen(display, screen);
        // SAFETY: taken just above, released once.
        unsafe { ReleaseDC(None, screen) };
        let pixels = pixels.ok_or_else(broke)?;
        let mut rgb = Vec::with_capacity(pixels.len() / 4 * 3);
        for px in pixels.as_chunks::<4>().0 {
            rgb.extend_from_slice(&[px[2], px[1], px[0]]);
        }
        RgbImage::from_raw(display.width, display.height, rgb).ok_or_else(broke)
    }

    fn bring(&mut self, _: &str, window: Option<&private::Window>) -> Result<(), Fail> {
        let Some(window) = window else {
            return Err((
                "unsupported",
                "HQ cannot open an app on this computer".into(),
            ));
        };
        let handle = HWND(window.id as usize as *mut core::ffi::c_void);
        // SAFETY: a handle that has closed answers `false`.
        match unsafe { SetForegroundWindow(handle) }.as_bool() {
            true => Ok(()),
            false => Err(failed("bring that app to the front")),
        }
    }

    fn windows(&mut self) -> Result<Vec<private::Window>, Fail> {
        dpi_aware();
        // SAFETY: no arguments; the handle is only compared.
        let front = unsafe { GetForegroundWindow() };
        Ok(top_windows()?
            .into_iter()
            .filter_map(|w| window(w, front))
            .collect())
    }

    fn pointer_at(&mut self) -> Option<(i32, i32)> {
        let mut at = POINT::default();
        // SAFETY: `at` is a place for one point.
        unsafe { GetCursorPos(&mut at) }.ok()?;
        Some((at.x, at.y))
    }

    fn watch(&mut self) -> Option<&'static Mutex<crate::takeover::Watch>> {
        Some(&crate::takeover::COMPUTER)
    }

    fn pointer(&mut self, at: (i32, i32), _held: Option<Button>) -> Result<(), Fail> {
        // SAFETY: lookups with no pointers.
        let (left, top, width, height) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        // Input counts the whole desktop as 0 to 65535.
        let part = |at: i32, size: i32| {
            (i64::from(at) * 65535 / i64::from((size - 1).max(1))).clamp(0, 65535) as i32
        };
        send(&[mouse(
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
            part(at.0 - left, width),
            part(at.1 - top, height),
            0,
        )])?;
        // The rounding above can be a dot off.
        // SAFETY: two numbers.
        unsafe { SetCursorPos(at.0, at.1) }.map_err(|_| failed("move the pointer"))
    }

    fn button(
        &mut self,
        at: (i32, i32),
        button: Button,
        down: bool,
        _count: u8,
    ) -> Result<(), Fail> {
        if down {
            let point = POINT { x: at.0, y: at.1 };
            // SAFETY: a point by value, and the window found is only asked about.
            let under = unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) };
            if above_us(under) {
                return Err(("screen_denied", ADMIN.to_string()));
            }
        }
        // Left and right mean the person's, also where they have swapped them.
        // SAFETY: a lookup with no pointers.
        let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
        let button = match (button, swapped) {
            (Button::Left, true) => Button::Right,
            (Button::Right, true) => Button::Left,
            (other, _) => other,
        };
        let flags = match (button, down) {
            (Button::Left, true) => MOUSEEVENTF_LEFTDOWN,
            (Button::Left, false) => MOUSEEVENTF_LEFTUP,
            (Button::Right, true) => MOUSEEVENTF_RIGHTDOWN,
            (Button::Right, false) => MOUSEEVENTF_RIGHTUP,
            (Button::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
            (Button::Middle, false) => MOUSEEVENTF_MIDDLEUP,
        };
        send(&[mouse(flags, 0, 0, 0)])
    }

    fn scroll(&mut self, _at: (i32, i32), dx: i32, dy: i32) -> Result<(), Fail> {
        // The wheel counts away from the person as up, and tilting right as right.
        for _ in 0..dy.unsigned_abs() {
            send(&[mouse(MOUSEEVENTF_WHEEL, 0, 0, -dy.signum() * NOTCH)])?;
        }
        for _ in 0..dx.unsigned_abs() {
            send(&[mouse(MOUSEEVENTF_HWHEEL, 0, 0, dx.signum() * NOTCH)])?;
        }
        Ok(())
    }

    fn modifier(&mut self, modifier: Modifier, down: bool) -> Result<(), Fail> {
        let vk = match modifier {
            Modifier::Cmd => VK_LWIN,
            Modifier::Ctrl => VK_CONTROL,
            Modifier::Alt => VK_MENU,
            Modifier::Shift => VK_SHIFT,
        };
        send(&[virtual_key(vk, down)])
    }

    fn key(&mut self, key: Key, down: bool) -> Result<(), Fail> {
        // SAFETY: no arguments; the handle is only asked about.
        if down && above_us(unsafe { GetForegroundWindow() }) {
            return Err(("screen_denied", ADMIN.to_string()));
        }
        if let Some(vk) = named_key(key) {
            return send(&[virtual_key(vk, down)]);
        }
        let Key::Char(c) = key else {
            return Err(failed("press that key"));
        };
        let mut units = [0u16; 2];
        let units = c.encode_utf16(&mut units);
        // SAFETY: a lookup with no pointers.
        let found = match units.len() {
            1 => unsafe { VkKeyScanW(units[0]) },
            _ => -1,
        };
        // The high byte is what must be held: 1 is Shift, more is a key this layout hides.
        if found == -1 || (found >> 8) & !1 != 0 {
            let inputs: Vec<INPUT> = units.iter().map(|u| unit(*u, down)).collect();
            return send(&inputs);
        }
        let vk = (found & 0xff) as u16;
        let shift = (found >> 8) & 1 != 0;
        match (shift, down) {
            (false, _) => send(&[virtual_key(vk, down)]),
            (true, true) => send(&[virtual_key(VK_SHIFT, true), virtual_key(vk, true)]),
            (true, false) => send(&[virtual_key(vk, false), virtual_key(VK_SHIFT, false)]),
        }
    }

    fn text(&mut self, text: &str) -> Result<(), Fail> {
        // SAFETY: no arguments; the handle is only asked about.
        if above_us(unsafe { GetForegroundWindow() }) {
            return Err(("screen_denied", ADMIN.to_string()));
        }
        for c in text.chars() {
            let mut units = [0u16; 2];
            let units = c.encode_utf16(&mut units);
            let inputs: Vec<INPUT> = [true, false]
                .into_iter()
                .flat_map(|down| units.iter().map(move |u| unit(*u, down)))
                .collect();
            send(&inputs)?;
            self.pause(2);
        }
        Ok(())
    }

    fn can_copy(&self) -> bool {
        true
    }

    fn copied(&mut self) -> Result<String, Fail> {
        // SAFETY: the clipboard is closed on every path, and the text is read within the size
        // Windows reports for its block.
        unsafe {
            OpenClipboard(None).map_err(|_| failed("read what was copied"))?;
            let text = match GetClipboardData(CF_UNICODETEXT) {
                Ok(handle) => {
                    let block = HGLOBAL(handle.0);
                    let start = GlobalLock(block).cast::<u16>();
                    if start.is_null() {
                        String::new()
                    } else {
                        let all = std::slice::from_raw_parts(start, GlobalSize(block) / 2);
                        let end = all.iter().position(|c| *c == 0).unwrap_or(all.len());
                        let text = String::from_utf16_lossy(&all[..end]);
                        let _ = GlobalUnlock(block);
                        text
                    }
                }
                // Nothing has been copied, or it is not text.
                Err(_) => String::new(),
            };
            let _ = CloseClipboard();
            Ok(text)
        }
    }

    fn elements(&mut self, _: &Display) -> Result<Vec<Element>, Fail> {
        dpi_aware();
        let (elements, handles) = crate::win_ui::read()?.into_iter().unzip();
        self.handles = handles;
        Ok(elements)
    }

    fn press(&mut self, index: usize, _: &Element) -> Result<bool, Fail> {
        // SAFETY: no arguments; the handle is only asked about.
        if above_us(unsafe { GetForegroundWindow() }) {
            return Err(("screen_denied", ADMIN.to_string()));
        }
        Ok(self.handles.get(index).is_some_and(crate::win_ui::press))
    }

    fn fill(&mut self, index: usize, _: &Element, text: &str) -> Result<bool, Fail> {
        // SAFETY: no arguments; the handle is only asked about.
        if above_us(unsafe { GetForegroundWindow() }) {
            return Err(("screen_denied", ADMIN.to_string()));
        }
        Ok(self
            .handles
            .get(index)
            .is_some_and(|h| crate::win_ui::fill(h, text)))
    }

    fn wake(&mut self) {
        static LAST: AtomicU64 = AtomicU64::new(0);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        if now.saturating_sub(LAST.load(Ordering::Relaxed)) < AWAKE_SECS {
            return;
        }
        LAST.store(now, Ordering::Relaxed);
        // SAFETY: flags by value.
        unsafe { SetThreadExecutionState(ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED) };
        // A move by nothing turns a dark display on and leaves the pointer where it is.
        let _ = send(&[mouse(MOUSEEVENTF_MOVE, 0, 0, 0)]);
    }
}
