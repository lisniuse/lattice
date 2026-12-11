use crate::{
    FILTERS, SORTS,
    font::Role,
    layout::{Rect, px},
    menu::{self, Content, GridEditor, Placement},
    native::{self, Monitor},
    paint::{Glyph, INK, Surface, rgb},
    settings::Preferences,
    startup,
};
use std::{
    cell::RefCell,
    io,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::{
            BeginPaint, ClientToScreen, DT_LEFT, DT_RIGHT, EndPaint, InvalidateRect, PAINTSTRUCT,
            ScreenToClient,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

const CLASS: *const u16 = w!("DesktopGridPanel.Settings");
pub const TILE_BACKGROUND: usize = 30;
pub const SCREEN_TOP: usize = 31;
pub const STARTUP: usize = 32;
pub const TILE_BORDER: usize = 33;
pub const SHOW_ITEM_TYPE: usize = 34;
pub const ROUNDED_ICONS: usize = 35;
pub const SHOW_SHORTCUT_ARROW: usize = 36;
pub const SINGLE_CLICK_OPEN: usize = 37;
pub const DOUBLE_CLICK_OPEN: usize = 38;
pub const HIDE_AFTER_OPEN: usize = 39;
pub const SHOW_SEARCH: usize = 40;
const ACCENT: u32 = rgb(255, 192, 153);
const MUTED: u32 = rgb(192, 181, 178);
const LINE: u32 = rgb(67, 55, 63);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Control {
    Grid,
    Category,
    Sort,
    TileBackground,
    TileBorder,
    ItemType,
    Search,
    RoundedIcons,
    ShortcutArrow,
    OpenGesture,
    HideAfterOpen,
    ScreenTop,
    Startup,
    Close,
}

const BEHAVIOR_START: usize = 9;
const ROWS: [(Control, &str); 13] = [
    (Control::Grid, "网格尺寸"),
    (Control::Category, "默认分类"),
    (Control::Sort, "排序方式"),
    (Control::TileBackground, "显示格子背景"),
    (Control::TileBorder, "显示格子边框"),
    (Control::ItemType, "显示类型"),
    (Control::Search, "显示搜索框"),
    (Control::RoundedIcons, "圆角图标"),
    (Control::ShortcutArrow, "显示快捷方式箭头"),
    (Control::OpenGesture, "打开方式"),
    (Control::HideAfterOpen, "打开后自动隐藏面板"),
    (Control::ScreenTop, "移到屏幕顶部时展开"),
    (Control::Startup, "开机启动"),
];

struct Window {
    hwnd: HWND,
    panel: HWND,
    prefs: Preferences,
    startup: bool,
    notice: Option<String>,
    selected: Option<Control>,
    surface: Option<Surface>,
    surface_size: (i32, i32, u32),
    tint: u32,
}

thread_local! {
    static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
}

pub fn register(instance: HINSTANCE) -> io::Result<()> {
    let class = WNDCLASSW {
        hInstance: instance,
        hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
        lpszClassName: CLASS,
        lpfnWndProc: Some(window_proc),
        ..Default::default()
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn is_open() -> bool {
    WINDOW.with(|state| state.borrow().is_some())
}

pub fn show(panel: HWND, prefs: Preferences) {
    let existing = WINDOW.with(|state| state.borrow().as_ref().map(|window| window.hwnd));
    if let Some(window) = existing {
        unsafe { SetForegroundWindow(window) };
        return;
    }
    let monitor = Monitor::at(native::cursor());
    let work = monitor.work;
    let width = px(478, monitor.dpi).min(work.right - work.left);
    let height = px(121 + 43 * ROWS.len() as i32, monitor.dpi).min(work.bottom - work.top);
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS,
            w!("Lattice 设置"),
            WS_POPUP,
            work.left + (work.right - work.left - width) / 2,
            work.top + (work.bottom - work.top - height) / 2,
            width,
            height,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    };
    if hwnd.is_null() {
        unsafe {
            MessageBoxW(
                panel,
                w!("无法打开设置窗口"),
                w!("Lattice"),
                MB_OK | MB_ICONERROR,
            )
        };
        return;
    }
    WINDOW.with(|state| {
        state.replace(Some(Window {
            hwnd,
            panel,
            prefs,
            startup: startup::enabled(),
            notice: None,
            selected: None,
            surface: None,
            surface_size: (0, 0, 0),
            tint: native::backdrop(hwnd),
        }));
    });
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
}

pub fn sync(prefs: Preferences, notice: Option<&str>) {
    WINDOW.with(|state| {
        if let Some(window) = state.borrow_mut().as_mut() {
            window.prefs = prefs;
            window.startup = startup::enabled();
            window.notice = notice.map(str::to_owned);
            window.redraw();
        }
    });
}

pub fn close() {
    if let Some(window) = WINDOW.with(|state| state.replace(None)) {
        unsafe { DestroyWindow(window.hwnd) };
    }
}

impl Window {
    fn geometry(&self) -> (i32, i32, u32) {
        let mut client = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut client) };
        (
            client.right,
            client.bottom,
            unsafe { GetDpiForWindow(self.hwnd) }.max(1),
        )
    }

    fn controls(&self, width: i32, height: i32, dpi: u32) -> [(Control, Rect); ROWS.len() + 1] {
        let p = |value| px(value, dpi);
        let row = p(43).min(((height - p(121)) / ROWS.len() as i32).max(1));
        std::array::from_fn(|index| {
            if let Some(&(control, _)) = ROWS.get(index) {
                let y =
                    p(77) + row * index as i32 + if index >= BEHAVIOR_START { p(13) } else { 0 };
                (control, Rect::new(p(20), y, width - p(40), row))
            } else {
                (
                    Control::Close,
                    Rect::new(width - p(54), p(18), p(34), p(34)),
                )
            }
        })
    }

    fn redraw(&self) {
        unsafe { InvalidateRect(self.hwnd, null(), 0) };
    }

    fn paint(&mut self) {
        let mut paint = PAINTSTRUCT::default();
        let target = unsafe { BeginPaint(self.hwnd, &mut paint) };
        let (width, height, dpi) = self.geometry();
        if !target.is_null() && width > 0 && height > 0 {
            if self.surface_size != (width, height, dpi) || self.surface.is_none() {
                self.surface = Surface::new(target, width, height, dpi);
                self.surface_size = (width, height, dpi);
            }
            let controls = self.controls(width, height, dpi);
            let p = |value| px(value, dpi);
            if let Some(surface) = &mut self.surface {
                let grid = self.prefs.grid;
                let size = format!("{} × {}", grid.columns, grid.rows);
                let sort = format!(
                    "{} · {}",
                    SORTS[usize::from(self.prefs.sort)],
                    if self.prefs.descending {
                        "降序"
                    } else {
                        "升序"
                    }
                );
                surface.render(Some(self.tint), |canvas| {
                    canvas.rounded(Rect::new(0, 0, width, height), None, Some(LINE), 22);
                    canvas.text(
                        "Lattice 设置",
                        Rect::new(p(23), p(20), width - p(88), p(31)),
                        Role::Heading,
                        INK,
                        DT_LEFT,
                    );
                    let y = controls[BEHAVIOR_START].1.y - p(7);
                    canvas.rounded(
                        Rect::new(p(23), y, width - p(46), p(1)),
                        Some(LINE),
                        None,
                        0,
                    );
                    for ((control, label), (_, area)) in ROWS.into_iter().zip(controls) {
                        if self.selected == Some(control) {
                            canvas.rounded(area, Some(rgb(70, 51, 56)), None, 10);
                        }
                        canvas.text(
                            label,
                            Rect::new(area.x + p(12), area.y, area.w - p(185), area.h),
                            Role::Regular,
                            INK,
                            DT_LEFT,
                        );
                        let (value, checked) = match control {
                            Control::Grid => (size.as_str(), None),
                            Control::Category => (FILTERS[usize::from(self.prefs.filter)], None),
                            Control::Sort => (sort.as_str(), None),
                            Control::TileBackground => ("", Some(self.prefs.tile_background)),
                            Control::TileBorder => ("", Some(self.prefs.tile_border)),
                            Control::ItemType => ("", Some(self.prefs.show_item_type)),
                            Control::Search => ("", Some(self.prefs.show_search)),
                            Control::RoundedIcons => ("", Some(self.prefs.rounded_icons)),
                            Control::ShortcutArrow => ("", Some(self.prefs.show_shortcut_arrow)),
                            Control::OpenGesture => (
                                if self.prefs.single_click_open {
                                    "单击"
                                } else {
                                    "双击"
                                },
                                None,
                            ),
                            Control::HideAfterOpen => ("", Some(self.prefs.hide_after_open)),
                            Control::ScreenTop => ("", Some(self.prefs.screen_top)),
                            Control::Startup => ("", Some(self.startup)),
                            Control::Close => unreachable!(),
                        };
                        if let Some(checked) = checked {
                            let track = Rect::new(
                                area.right() - p(56),
                                area.y + (area.h - p(22)) / 2,
                                p(42),
                                p(22),
                            );
                            let fill = if checked {
                                rgb(134, 82, 66)
                            } else {
                                rgb(55, 48, 57)
                            };
                            canvas.rounded(track, Some(fill), Some(LINE), 22);
                            let thumb = track.x + p(if checked { 23 } else { 4 });
                            canvas.rounded(
                                Rect::new(thumb, track.y + p(4), p(14), p(14)),
                                Some(if checked { ACCENT } else { MUTED }),
                                None,
                                14,
                            );
                        } else {
                            canvas.text(
                                value,
                                Rect::new(area.right() - p(169), area.y, p(132), area.h),
                                Role::Regular,
                                MUTED,
                                DT_RIGHT,
                            );
                            canvas.icon(
                                Glyph::Down,
                                Rect::new(area.right() - p(33), area.y, p(22), area.h),
                                14,
                                235,
                            );
                        }
                    }
                    let close = controls[ROWS.len()].1;
                    if self.selected == Some(Control::Close) {
                        canvas.rounded(close, Some(rgb(70, 51, 56)), None, 10);
                    }
                    canvas.icon(Glyph::Close, close, 16, 245);
                    if let Some(notice) = &self.notice {
                        canvas.text(
                            notice,
                            Rect::new(p(24), height - p(30), width - p(48), p(23)),
                            Role::Small,
                            ACCENT,
                            DT_LEFT,
                        );
                    }
                });
                surface.present(target, paint.rcPaint);
            }
        }
        unsafe { EndPaint(self.hwnd, &paint) };
    }

    fn activate(&self, control: Control, area: Rect) -> bool {
        let content = match control {
            Control::Grid => Content::Grid(GridEditor::new(self.prefs.grid)),
            Control::Category => menu::category(self.prefs.filter),
            Control::Sort => menu::sort(self.prefs.sort, self.prefs.descending),
            Control::OpenGesture => Content::Choices(vec![
                menu::Entry::choice(SINGLE_CLICK_OPEN, "单击", self.prefs.single_click_open),
                menu::Entry::choice(DOUBLE_CLICK_OPEN, "双击", !self.prefs.single_click_open),
            ]),
            Control::TileBackground
            | Control::TileBorder
            | Control::ItemType
            | Control::Search
            | Control::RoundedIcons
            | Control::ShortcutArrow
            | Control::HideAfterOpen
            | Control::ScreenTop
            | Control::Startup => {
                let id = match control {
                    Control::TileBackground => TILE_BACKGROUND,
                    Control::TileBorder => TILE_BORDER,
                    Control::ItemType => SHOW_ITEM_TYPE,
                    Control::Search => SHOW_SEARCH,
                    Control::RoundedIcons => ROUNDED_ICONS,
                    Control::ShortcutArrow => SHOW_SHORTCUT_ARROW,
                    Control::HideAfterOpen => HIDE_AFTER_OPEN,
                    Control::ScreenTop => SCREEN_TOP,
                    _ => STARTUP,
                };
                unsafe { PostMessageW(self.panel, menu::SELECTED, id, 0) };
                return false;
            }
            Control::Close => return true,
        };
        let (_, _, dpi) = self.geometry();
        let mut anchor = POINT {
            x: area.right() - px(170, dpi),
            y: area.y,
        };
        unsafe { ClientToScreen(self.hwnd, &mut anchor) };
        menu::show(
            self.hwnd,
            Rect::new(anchor.x, anchor.y, px(156, dpi), area.h),
            Placement::End,
            content,
        );
        false
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_CLOSE => {
            menu::dismiss();
            close();
            return 0;
        }
        WM_ERASEBKGND => return 1,
        WM_NCHITTEST => {
            let (x, y) = crate::point(l);
            let mut point = POINT { x, y };
            let mut client = RECT::default();
            unsafe {
                ScreenToClient(hwnd, &mut point);
                GetClientRect(hwnd, &mut client);
            }
            let dpi = unsafe { GetDpiForWindow(hwnd) };
            if (0..px(61, dpi)).contains(&point.y)
                && (0..client.right - px(56, dpi)).contains(&point.x)
            {
                return HTCAPTION as isize;
            }
        }
        _ => {}
    }
    let handled = WINDOW.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else {
            return false;
        };
        let Some(window) = state.as_mut().filter(|window| window.hwnd == hwnd) else {
            return false;
        };
        match msg {
            WM_PAINT => window.paint(),
            WM_DPICHANGED => {
                let bounds = unsafe { &*(l as *const RECT) };
                unsafe {
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        bounds.left,
                        bounds.top,
                        bounds.right - bounds.left,
                        bounds.bottom - bounds.top,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    )
                };
                window.redraw();
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOMPOSITIONCHANGED => {
                window.tint = native::backdrop(hwnd);
                window.redraw();
            }
            menu::SELECTED => {
                unsafe { PostMessageW(window.panel, menu::SELECTED, w, l) };
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_KEYDOWN => {
                let (width, height, dpi) = window.geometry();
                let controls = window.controls(width, height, dpi);
                let (x, y) = crate::point(l);
                let key = w as u16;
                let mut action = None;
                match msg {
                    WM_MOUSEMOVE | WM_LBUTTONDOWN => {
                        let hit = controls.into_iter().find(|(_, area)| area.contains(x, y));
                        let selected = hit.map(|(control, _)| control);
                        if selected != window.selected {
                            window.selected = selected;
                            window.redraw();
                        }
                        if msg == WM_LBUTTONDOWN {
                            action = hit;
                        }
                    }
                    _ => match key {
                        VK_ESCAPE => {
                            unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                        }
                        VK_TAB | VK_UP | VK_DOWN => {
                            let reverse = key == VK_UP
                                || (key == VK_TAB
                                    && unsafe { GetKeyState(i32::from(VK_SHIFT)) } < 0);
                            let count = controls.len();
                            let selection = controls
                                .iter()
                                .position(|(control, _)| Some(*control) == window.selected);
                            let next = if reverse {
                                selection.map_or(count - 1, |index| (index + count - 1) % count)
                            } else {
                                selection.map_or(0, |index| (index + 1) % count)
                            };
                            window.selected = Some(controls[next].0);
                            window.redraw();
                        }
                        VK_RETURN | VK_SPACE => {
                            action = controls
                                .into_iter()
                                .find(|(control, _)| Some(*control) == window.selected)
                        }
                        _ => return false,
                    },
                }
                if let Some((control, area)) = action
                    && window.activate(control, area)
                {
                    unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                }
            }
            _ => return false,
        }
        true
    });
    if handled {
        0
    } else {
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }
}
