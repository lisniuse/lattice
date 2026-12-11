use crate::{
    catalog::{Icon, wide},
    font,
    layout::{Rect, px},
};
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::{Dwm::*, Gdi::*},
        System::{
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            Registry::*,
        },
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            Controls::*,
            HiDpi::*,
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
    core::{s, w},
};

pub fn rect(area: Rect) -> RECT {
    RECT {
        left: area.x,
        top: area.y,
        right: area.right(),
        bottom: area.bottom(),
    }
}

pub fn cursor() -> POINT {
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) };
    point
}

pub fn slide_from_top(window: HWND, origin: POINT, width: i32, height: i32, top: i32, offset: i32) {
    let y = origin.y - offset;
    unsafe {
        SetWindowPos(
            window,
            null_mut(),
            origin.x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
        );
        let clipped = (top - y).clamp(0, height);
        if clipped == 0 {
            SetWindowRgn(window, null_mut(), 1);
            return;
        }
        let region = CreateRectRgn(0, clipped, width, height);
        if !region.is_null() && SetWindowRgn(window, region, 1) == 0 {
            DeleteObject(region);
        }
    }
}

pub fn layered(window: HWND, enabled: bool) {
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let flag = WS_EX_LAYERED as isize;
        let next = if enabled { style | flag } else { style & !flag };
        if next != style {
            SetWindowLongPtrW(window, GWL_EXSTYLE, next);
        }
    }
}

pub fn tray_position(window: HWND) -> POINT {
    let icon = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: window,
        uID: 1,
        ..Default::default()
    };
    let mut bounds = RECT::default();
    if unsafe { Shell_NotifyIconGetRect(&icon, &mut bounds) } >= 0 && bounds.left < bounds.right {
        POINT {
            x: bounds.left + (bounds.right - bounds.left) / 2,
            y: bounds.top + (bounds.bottom - bounds.top) / 2,
        }
    } else {
        cursor()
    }
}

pub struct Monitor {
    pub bounds: RECT,
    pub work: RECT,
    pub dpi: u32,
}
impl Monitor {
    pub fn at(point: POINT) -> Self {
        unsafe {
            let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let mut dpi = 96;
            let mut vertical = 96;
            GetMonitorInfoW(monitor, &mut info);
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical);
            Self {
                bounds: info.rcMonitor,
                work: info.rcWork,
                dpi: dpi.max(96),
            }
        }
    }
    pub fn at_top(&self, point: POINT) -> bool {
        point.y == self.bounds.top && (self.bounds.left..self.bounds.right).contains(&point.x)
    }
    pub fn fullscreen(&self, owner: HWND) -> bool {
        unsafe {
            let foreground = GetForegroundWindow();
            if foreground.is_null()
                || foreground == owner
                || foreground == GetShellWindow()
                || foreground == GetDesktopWindow()
            {
                return false;
            }
            let mut bounds = RECT::default();
            if DwmGetWindowAttribute(
                foreground,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&raw mut bounds).cast(),
                size_of::<RECT>() as u32,
            ) < 0
                && GetWindowRect(foreground, &mut bounds) == 0
            {
                return false;
            }
            bounds.left <= self.bounds.left
                && bounds.right >= self.bounds.right
                && bounds.top <= self.bounds.top
                && bounds.bottom >= self.bounds.bottom
        }
    }
}

#[repr(C)]
struct Accent {
    state: u32,
    flags: u32,
    color: u32,
    animation: u32,
}
#[repr(C)]
struct Attribute {
    kind: u32,
    data: *const c_void,
    bytes: usize,
}

fn set_acrylic(window: HWND, enabled: bool) -> bool {
    unsafe {
        let Some(address) = GetProcAddress(
            GetModuleHandleW(w!("user32.dll")),
            s!("SetWindowCompositionAttribute"),
        ) else {
            return false;
        };
        let call: unsafe extern "system" fn(HWND, *const Attribute) -> i32 =
            std::mem::transmute(address);
        let accent = Accent {
            state: if enabled { 4 } else { 0 },
            flags: 0,
            color: 0x952C2323,
            animation: 0,
        };
        let attribute = Attribute {
            kind: 19,
            data: (&raw const accent).cast(),
            bytes: size_of::<Accent>(),
        };
        call(window, &attribute) != 0
    }
}

fn transparency_enabled() -> bool {
    let mut value: u32 = 1;
    let mut bytes = size_of_val(&value) as u32;
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut value).cast(),
            &mut bytes,
        );
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            (&raw mut contrast).cast(),
            0,
        );
    }
    value != 0 && contrast.dwFlags & HCF_HIGHCONTRASTON == 0
}

pub fn backdrop(window: HWND) -> u32 {
    fn attribute(window: HWND, attribute: i32, value: i32) -> bool {
        unsafe {
            DwmSetWindowAttribute(window, attribute as u32, (&raw const value).cast(), 4) >= 0
        }
    }
    attribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
    attribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
    attribute(window, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_NONE);
    if !transparency_enabled() {
        set_acrylic(window, false);
        return 255;
    }
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    if unsafe { DwmExtendFrameIntoClientArea(window, &margins) } < 0 {
        return 255;
    }
    if set_acrylic(window, true) {
        return 0;
    }
    if attribute(window, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW) {
        44
    } else {
        255
    }
}

pub fn tray_icon() -> Option<Icon> {
    let mut colors = [0u32; 32 * 32];
    let mut mask = [0u8; 32 * 4];
    for y in 0..32 {
        for x in 0..32 {
            let dx = (2 * x) as i32 - 31;
            let dy = (2 * y) as i32 - 31;
            if dx * dx + dy * dy > 31 * 31 {
                mask[y * 4 + x / 8] |= 0x80 >> (x % 8);
            } else {
                let square = |p| (7..15).contains(&p) || (17..25).contains(&p);
                colors[y * 32 + x] = if square(x) && square(y) {
                    0xFFFFC099
                } else {
                    0xFF2A2228
                };
            }
        }
    }
    Icon::new(unsafe {
        CreateIcon(
            GetModuleHandleW(null()),
            32,
            32,
            1,
            32,
            mask.as_ptr(),
            colors.as_ptr().cast(),
        )
    })
}

pub fn notify_tray(window: HWND, message: u32, operation: u32, icon: HICON) {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP | NIF_ICON,
        uCallbackMessage: message,
        hIcon: icon,
        ..Default::default()
    };
    for (out, label) in data.szTip.iter_mut().zip(wide("Lattice")) {
        *out = label;
    }
    unsafe {
        if Shell_NotifyIconW(operation, &data) != 0 && operation == NIM_ADD {
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_SETVERSION, &data);
        }
    }
}

pub struct Tooltip {
    owner: HWND,
    window: HWND,
    text: Vec<u16>,
    font: HFONT,
    dpi: u32,
}
impl Tooltip {
    pub fn new(owner: HWND) -> Self {
        unsafe { InitCommonControls() };
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST,
                TOOLTIPS_CLASSW,
                null(),
                WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP,
                0,
                0,
                0,
                0,
                owner,
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        let mut tooltip = Self {
            owner,
            window,
            text: vec![0],
            font: null_mut(),
            dpi: 0,
        };
        if !window.is_null() {
            let info = tooltip.info();
            unsafe {
                SendMessageW(window, TTM_ADDTOOLW, 0, (&raw const info) as isize);
            }
        }
        tooltip
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        if self.window.is_null() || self.dpi == dpi {
            return;
        }
        let font = font::create(px(15, dpi), 400, CLEARTYPE_QUALITY);
        if font.is_null() {
            return;
        }
        unsafe {
            SendMessageW(self.window, WM_SETFONT, font as usize, 1);
            SendMessageW(self.window, TTM_SETMAXTIPWIDTH, 0, px(520, dpi) as isize);
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
        }
        self.font = font;
        self.dpi = dpi;
    }
    fn info(&mut self) -> TTTOOLINFOW {
        TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_TRACK | TTF_ABSOLUTE,
            hwnd: self.owner,
            uId: 1,
            lpszText: self.text.as_mut_ptr(),
            ..Default::default()
        }
    }
    pub fn show(&mut self, text: &str, point: POINT) {
        if self.window.is_null() {
            return;
        }
        self.text = wide(text);
        let info = self.info();
        let position = (point.x as u16 as u32) | ((point.y as u16 as u32) << 16);
        unsafe {
            SendMessageW(
                self.window,
                TTM_UPDATETIPTEXTW,
                0,
                (&raw const info) as isize,
            );
            SendMessageW(self.window, TTM_TRACKPOSITION, 0, position as isize);
            SendMessageW(
                self.window,
                TTM_TRACKACTIVATE,
                1,
                (&raw const info) as isize,
            );
        }
    }
    pub fn hide(&mut self) {
        if self.window.is_null() {
            return;
        }
        let info = self.info();
        unsafe {
            SendMessageW(
                self.window,
                TTM_TRACKACTIVATE,
                0,
                (&raw const info) as isize,
            )
        };
    }
}

impl Drop for Tooltip {
    fn drop(&mut self) {
        if !self.font.is_null() {
            unsafe { DeleteObject(self.font) };
        }
    }
}
