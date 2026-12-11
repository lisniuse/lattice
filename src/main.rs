#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod catalog;
mod font;
mod layout;
mod menu;
mod native;
mod paint;
mod search;
mod settings;
mod settings_window;
mod shell_menu;
mod startup;

use catalog::{Icon, Item, Kind, Snapshot, wide};
use layout::{Axis, GridSize, Layout, Rect, preferred_size, px};
use menu::{Content, Entry, GridEditor, Placement};
use native::{Monitor, Tooltip, cursor};
use settings::Preferences;
use std::{
    cell::{Cell, RefCell},
    cmp::Ordering,
    io,
    ptr::{null, null_mut},
    sync::mpsc,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{
            Com::*,
            LibraryLoader::GetModuleHandleW,
            SystemServices::MK_SHIFT,
            Threading::{
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CancelWaitableTimer, CreateMutexW,
                CreateWaitableTimerExW, INFINITE, SYNCHRONIZATION_SYNCHRONIZE, SetWaitableTimer,
                TIMER_MODIFY_STATE,
            },
        },
        UI::{
            Controls::WM_MOUSELEAVE, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*,
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const CLASS: *const u16 = w!("DesktopGridPanel.Native");
const TRAY: u32 = WM_APP + 1;
const UPDATED: u32 = WM_APP + 2;
const OPEN_PANEL: u32 = WM_APP + 3;
const REPOSITION: u32 = WM_APP + 4;
const SHOW_HOTKEY: i32 = 1;
const FILTERS: [&str; 4] = ["全部类别", "文件夹", "快捷方式", "文件"];
const SORTS: [&str; 3] = ["名称", "修改时间", "类型"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Category,
    Sort,
    Size,
    Search,
    Close,
    Previous,
    Next,
    Tile(usize),
}

struct Drag {
    axis: Axis,
    origin: i32,
    offset: i32,
}

const POPUP_TIMER: usize = 1;
const IDLE_MS: u32 = 65;
const FRAME_MS: i32 = 8;
const SLIDE_TIME: Duration = Duration::from_millis(215);
const FADE_TIME: Duration = Duration::from_millis(175);
const TOP_DWELL_TIME: Duration = Duration::from_secs(1);

#[derive(Default)]
enum TopTrigger {
    #[default]
    Idle,
    Waiting {
        edge: (i32, i32, i32),
        since: Instant,
    },
    Latched,
}

impl TopTrigger {
    fn observe(&mut self, edge: Option<(i32, i32, i32)>, now: Instant) -> bool {
        let Some(edge) = edge else {
            *self = Self::Idle;
            return false;
        };
        match self {
            Self::Latched => false,
            Self::Waiting {
                edge: previous,
                since,
            } if *previous == edge => {
                if now.duration_since(*since) < TOP_DWELL_TIME {
                    return false;
                }
                *self = Self::Latched;
                true
            }
            _ => {
                *self = Self::Waiting { edge, since: now };
                false
            }
        }
    }
}

struct PendingLaunch {
    name: String,
    completion: mpsc::Receiver<bool>,
}

#[derive(Clone, Copy)]
enum PopupPhase {
    Opening(Instant),
    Shown,
    Fading(Instant),
}

struct TopPopup {
    origin: POINT,
    screen: RECT,
    phase: PopupPhase,
    entered: bool,
    outside_since: Option<Instant>,
}

struct Panel {
    hwnd: HWND,
    prefs: Preferences,
    snapshot: Option<Snapshot>,
    refresh: mpsc::Sender<()>,
    updates: mpsc::Receiver<Snapshot>,
    ordered: Vec<usize>,
    search: Option<search::SearchBox>,
    query: String,
    page: usize,
    width: i32,
    height: i32,
    dpi: u32,
    x: i32,
    y: i32,
    hover: Option<Hit>,
    focus: Option<Hit>,
    tooltip: Tooltip,
    hover_since: Instant,
    tip_visible: bool,
    drag: Option<Drag>,
    tracking: bool,
    wheel_remainder: i32,
    h_wheel_remainder: i32,
    top_trigger: TopTrigger,
    top_popup: Option<TopPopup>,
    pending_launch: Option<PendingLaunch>,
    frame_timer: HANDLE,
    clicked_tile: Option<std::path::PathBuf>,
    tray_icon: Option<Icon>,
    tray_created: u32,
    tint: u32,
    surface: Option<paint::Surface>,
    surface_dirty: Cell<bool>,
    notice: Option<String>,
}

thread_local! {
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
}

impl Panel {
    fn new(hwnd: HWND) -> Self {
        let (refresh, updates) = catalog::worker(hwnd, UPDATED);
        Self {
            hwnd,
            prefs: Preferences::load(),
            snapshot: None,
            refresh,
            updates,
            ordered: Vec::new(),
            search: search::SearchBox::new(hwnd),
            query: String::new(),
            page: 0,
            width: 1,
            height: 1,
            dpi: 96,
            x: 0,
            y: 0,
            hover: None,
            focus: None,
            tooltip: Tooltip::new(hwnd),
            hover_since: Instant::now(),
            tip_visible: false,
            drag: None,
            tracking: false,
            wheel_remainder: 0,
            h_wheel_remainder: 0,
            top_trigger: TopTrigger::Idle,
            top_popup: None,
            pending_launch: None,
            frame_timer: null_mut(),
            clicked_tile: None,
            tray_icon: native::tray_icon(),
            tray_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
            tint: native::backdrop(hwnd),
            surface: None,
            surface_dirty: Cell::new(true),
            notice: None,
        }
    }

    fn layout(&self) -> Layout {
        Layout::new(
            self.width,
            self.height,
            self.dpi,
            self.prefs.grid,
            self.x,
            self.y,
            self.search_area().is_some(),
        )
    }

    fn search_area(&self) -> Option<Rect> {
        (self.prefs.show_search && self.search.is_some()).then(|| {
            Rect::new(
                self.px(20),
                self.px(117),
                (self.width - self.px(40)).max(0),
                self.px(33),
            )
        })
    }

    fn search_input_area(&self) -> Option<Rect> {
        let area = self.search_area()?;
        let left = self.px(32);
        Some(Rect::new(
            area.x + left,
            area.y + self.px(7),
            (area.w - left - self.px(10)).max(1),
            self.px(21),
        ))
    }

    fn place_search(&mut self) {
        let area = if self.fading() {
            None
        } else {
            self.search_input_area()
        };
        if let Some(search) = &mut self.search {
            search.place(area, self.dpi);
        }
    }

    fn search_changed(&mut self) {
        let Some(search) = &self.search else {
            return;
        };
        let text = search.text();
        if self.prefs.show_search && self.query != text {
            self.query = text;
            self.page = 0;
            self.reset_scroll();
            self.reindex();
            self.redraw();
        }
    }
    fn px(&self, units: i32) -> i32 {
        px(units, self.dpi)
    }
    fn slots(&self) -> usize {
        self.prefs.grid.capacity()
    }
    fn page_count(&self) -> usize {
        self.ordered.len().div_ceil(self.slots()).max(1)
    }
    fn page_items(&self) -> usize {
        (self.ordered.len() - self.page * self.slots()).min(self.slots())
    }

    fn item(&self, index: usize) -> Option<&Item> {
        let snapshot = self.snapshot.as_ref()?;
        let item = *self.ordered.get(self.page * self.slots() + index)?;
        snapshot.items.get(item)
    }

    fn redraw(&self) {
        self.surface_dirty.set(true);
        unsafe { InvalidateRect(self.hwnd, null(), 0) };
    }

    fn update_items(&mut self) {
        if let Some(snapshot) = self.updates.try_iter().last() {
            self.snapshot = Some(snapshot);
            self.reindex();
            self.set_hover(None);
            if matches!(self.focus, Some(Hit::Tile(index)) if index >= self.page_items()) {
                self.focus = None;
            }
            self.redraw();
        }
    }

    fn reindex(&mut self) {
        let Some(snapshot) = self.snapshot.as_ref() else {
            return;
        };
        let query = self.query.trim().to_lowercase();
        self.ordered = snapshot
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| {
                let matches = match self.prefs.filter {
                    1 => item.entry.kind == Kind::Folder,
                    2 => item.entry.kind == Kind::Shortcut,
                    3 => item.entry.kind == Kind::File,
                    _ => true,
                };
                (matches && (query.is_empty() || item.entry.name.to_lowercase().contains(&query)))
                    .then_some(i)
            })
            .collect();
        let names: Vec<_> = snapshot
            .items
            .iter()
            .map(|item| wide(&item.entry.name))
            .collect();
        let name_cmp = |left: usize, right: usize| {
            unsafe { StrCmpLogicalW(names[left].as_ptr(), names[right].as_ptr()) }.cmp(&0)
        };
        let sort = self.prefs.sort;
        let descending = self.prefs.descending;
        self.ordered.sort_unstable_by(|&left, &right| {
            let a = &snapshot.items[left].entry;
            let b = &snapshot.items[right].entry;
            let order = match sort {
                1 => a.modified.cmp(&b.modified),
                2 => a.kind.cmp(&b.kind).then_with(|| {
                    if a.kind == Kind::File {
                        a.extension.cmp(&b.extension)
                    } else {
                        Ordering::Equal
                    }
                }),
                _ => name_cmp(left, right),
            };
            let order = if descending { order.reverse() } else { order };
            order
                .then_with(|| name_cmp(left, right))
                .then_with(|| a.path.cmp(&b.path))
        });
        self.page = self.page.min(self.page_count() - 1);
    }

    fn fit(&mut self, monitor: &Monitor, position: WindowPosition) -> POINT {
        let inset = px(12, monitor.dpi);
        let area = monitor.work;
        let (width, height) =
            preferred_size(self.prefs.grid, monitor.dpi, self.search_area().is_some());
        self.width = width.min((area.right - area.left - 2 * inset).max(1));
        self.height = height.min((area.bottom - area.top - 2 * inset).max(1));
        let origin = position.origin(monitor, self.width, self.height, inset);
        self.dpi = monitor.dpi;
        self.tooltip.set_dpi(self.dpi);
        let layout = self.layout();
        (self.x, self.y) = (layout.x, layout.y);
        unsafe {
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                origin.x,
                origin.y,
                self.width,
                self.height,
                SWP_NOACTIVATE,
            )
        };
        self.place_search();
        self.redraw();
        origin
    }

    fn refit(&mut self) {
        if self.fading() {
            return;
        }
        let mut window = RECT::default();
        unsafe { GetWindowRect(self.hwnd, &mut window) };
        let center = POINT {
            x: (window.left + window.right) / 2,
            y: (window.top + window.bottom) / 2,
        };
        let monitor = Monitor::at(center);
        let position = if self.top_popup.is_some() {
            WindowPosition::TopCentered
        } else {
            WindowPosition::Existing(POINT {
                x: window.left,
                y: window.top,
            })
        };
        let origin = self.fit(&monitor, position);
        if let Some(popup) = &mut self.top_popup {
            popup.origin = origin;
            popup.screen = monitor.bounds;
        }
    }

    fn show(&mut self, activate: bool) {
        let monitor = Monitor::at(cursor());
        self.show_on(&monitor, WindowPosition::TopLeft, activate);
    }

    fn show_from_tray(&mut self) {
        menu::dismiss();
        let monitor = Monitor::at(native::tray_position(self.hwnd));
        self.show_on(&monitor, WindowPosition::Centered, true);
    }

    fn show_on(&mut self, monitor: &Monitor, position: WindowPosition, activate: bool) {
        self.pending_launch = None;
        self.top_trigger = TopTrigger::Idle;
        self.clear_top_popup();
        let animate = matches!(position, WindowPosition::TopCentered);
        let origin = self.fit(monitor, position);
        if animate {
            native::slide_from_top(
                self.hwnd,
                origin,
                self.width,
                self.height,
                monitor.bounds.top,
                self.px(48),
            );
        }
        unsafe {
            ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            if activate {
                SetForegroundWindow(self.hwnd);
            }
        }
        if animate {
            paint::paint(self);
            self.top_popup = Some(TopPopup {
                origin,
                screen: monitor.bounds,
                phase: PopupPhase::Opening(Instant::now()),
                entered: false,
                outside_since: None,
            });
            self.set_animating(true);
        }
        let _ = self.refresh.send(());
    }

    fn hide(&mut self) {
        menu::dismiss();
        shell_menu::dismiss();
        let point = cursor();
        self.top_trigger = if Monitor::at(point).at_top(point) {
            TopTrigger::Latched
        } else {
            TopTrigger::Idle
        };
        self.pending_launch = None;
        self.set_hover(None);
        self.focus = None;
        self.clicked_tile = None;
        self.stop_drag();
        self.surface = None;
        unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        self.clear_top_popup();
    }

    fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd) != 0 }
    }

    fn set_animating(&self, active: bool) {
        unsafe {
            if active {
                let due = -i64::from(FRAME_MS) * 10_000;
                if !self.frame_timer.is_null()
                    && SetWaitableTimer(self.frame_timer, &due, FRAME_MS, None, null(), 0) != 0
                {
                    KillTimer(self.hwnd, POPUP_TIMER);
                } else {
                    SetTimer(self.hwnd, POPUP_TIMER, 16, None);
                }
            } else {
                if !self.frame_timer.is_null() {
                    CancelWaitableTimer(self.frame_timer);
                }
                SetTimer(self.hwnd, POPUP_TIMER, IDLE_MS, None);
            }
        }
    }

    fn fading(&self) -> bool {
        self.top_popup
            .as_ref()
            .is_some_and(|popup| matches!(popup.phase, PopupPhase::Fading(_)))
    }

    fn clear_top_popup(&mut self) {
        let Some(popup) = self.top_popup.take() else {
            return;
        };
        if matches!(popup.phase, PopupPhase::Fading(_)) {
            self.restore_acrylic();
        }
        unsafe { SetWindowRgn(self.hwnd, null_mut(), 1) };
        self.set_animating(false);
    }

    fn restore_acrylic(&mut self) {
        native::layered(self.hwnd, false);
        self.tint = native::backdrop(self.hwnd);
        self.place_search();
        self.redraw();
    }

    fn tick_top_popup(&mut self, point: POINT, now: Instant) {
        let Some(popup) = &mut self.top_popup else {
            return;
        };
        let mut frame = RECT::default();
        unsafe { GetWindowRect(self.hwnd, &mut frame) };
        let inside = (frame.left..frame.right).contains(&point.x)
            && (frame.top.max(popup.screen.top)..frame.bottom).contains(&point.y);
        match popup.phase {
            PopupPhase::Opening(started) => {
                popup.entered |= inside;
                let progress = animation_progress(now - started, SLIDE_TIME);
                let offset =
                    (f64::from(px(48, self.dpi)) * (1.0 - progress).powi(2)).round() as i32;
                if frame.top != popup.origin.y - offset || progress == 1.0 {
                    native::slide_from_top(
                        self.hwnd,
                        popup.origin,
                        self.width,
                        self.height,
                        popup.screen.top,
                        offset,
                    );
                }
                if progress == 1.0 {
                    popup.phase = PopupPhase::Shown;
                    self.set_animating(false);
                }
            }
            PopupPhase::Shown => {
                popup.entered |= inside;
                let at_trigger = !popup.entered
                    && point.y == popup.screen.top
                    && (popup.screen.left..popup.screen.right).contains(&point.x);
                let capture = unsafe { GetCapture() };
                if inside
                    || at_trigger
                    || menu::is_open()
                    || capture == self.hwnd
                    || self
                        .search
                        .as_ref()
                        .is_some_and(|search| search.hwnd == capture)
                {
                    popup.outside_since = None;
                    return;
                }
                let delay = Duration::from_millis(if popup.entered { 75 } else { 420 });
                if now - *popup.outside_since.get_or_insert(now) < delay {
                    return;
                }
                popup.phase = PopupPhase::Fading(now);
                self.set_hover(None);
                self.clicked_tile = None;
                self.place_search();
                if !paint::prepare_fade(self) {
                    self.hide();
                    return;
                }
                native::layered(self.hwnd, true);
                if !paint::fade(self, 255) {
                    self.hide();
                    return;
                }
                self.set_animating(true);
            }
            PopupPhase::Fading(started) => {
                if inside {
                    popup.phase = PopupPhase::Shown;
                    popup.outside_since = None;
                    self.restore_acrylic();
                    self.set_animating(false);
                    return;
                }
                let progress = animation_progress(now - started, FADE_TIME);
                let opacity = (255.0 * (1.0 - progress)).round() as u8;
                if opacity == 0 || !paint::fade(self, opacity) {
                    self.hide();
                }
            }
        }
    }

    fn tick(&mut self) {
        if shell_menu::is_open() {
            return;
        }
        self.update_launch();
        if self.top_popup.is_some() {
            self.tick_top_popup(cursor(), Instant::now());
            if !self.visible() || self.fading() {
                return;
            }
        }
        if menu::is_open() {
            if matches!(self.top_trigger, TopTrigger::Waiting { .. }) {
                self.top_trigger = TopTrigger::Idle;
            }
            return;
        }
        if self.visible() {
            if self.tip_visible || self.hover_since.elapsed() < Duration::from_millis(620) {
                return;
            }
            if let Some(Hit::Tile(index)) = self.hover
                && let Some(item) = self.item(index)
            {
                let entry = &item.entry;
                let text = format!(
                    "{} · {}\n{}",
                    entry.name,
                    entry.label(),
                    entry.path.display()
                );
                let mut point = cursor();
                point.x += self.px(12);
                point.y += self.px(22);
                self.tooltip.show(&text, point);
                self.tip_visible = true;
            }
            return;
        }
        let point = cursor();
        let monitor = Monitor::at(point);
        if !monitor.at_top(point) {
            self.top_trigger = TopTrigger::Idle;
            return;
        }
        if matches!(self.top_trigger, TopTrigger::Latched) {
            return;
        }
        let bounds = monitor.bounds;
        let eligible =
            self.prefs.screen_top && !settings_window::is_open() && !monitor.fullscreen(self.hwnd);
        let edge = eligible.then_some((bounds.left, bounds.top, bounds.right));
        if self.top_trigger.observe(edge, Instant::now()) {
            self.show_on(&monitor, WindowPosition::TopCentered, false);
        }
    }

    fn controls(&self) -> [(Hit, Rect); 6] {
        let p = |value| self.px(value);
        let width = self.width;
        let grid = self.prefs.grid;
        let size_width = p(if grid.columns >= 100 || grid.rows >= 100 {
            129
        } else {
            85
        });
        let height = self.height;
        [
            (Hit::Category, Rect::new(p(20), p(76), p(90), p(33))),
            (Hit::Sort, Rect::new(p(117), p(76), p(114), p(33))),
            (
                Hit::Size,
                Rect::new(width - p(20) - size_width, p(76), size_width, p(33)),
            ),
            (Hit::Close, Rect::new(width - p(50), p(23), p(32), p(32))),
            (
                Hit::Previous,
                Rect::new(width - p(130), height - p(40), p(29), p(27)),
            ),
            (
                Hit::Next,
                Rect::new(width - p(48), height - p(40), p(29), p(27)),
            ),
        ]
    }

    fn enabled(&self, hit: Hit) -> bool {
        match hit {
            Hit::Previous => self.page > 0,
            Hit::Next => self.page + 1 < self.page_count(),
            _ => true,
        }
    }

    fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if let Some((hit, _)) = self
            .controls()
            .into_iter()
            .find(|(hit, area)| area.contains(x, y) && self.enabled(*hit))
        {
            return Some(hit);
        }
        self.layout()
            .hit_cell(x, y)
            .filter(|&index| index < self.page_items())
            .map(Hit::Tile)
    }

    fn set_hover(&mut self, hit: Option<Hit>) {
        if self.hover == hit {
            return;
        }
        self.tooltip.hide();
        self.tip_visible = false;
        self.hover = hit;
        self.hover_since = Instant::now();
        self.redraw();
    }

    fn motion(&mut self, x: i32, y: i32) {
        if let Some(popup) = &mut self.top_popup
            && (0..self.width).contains(&x)
            && (0..self.height).contains(&y)
        {
            popup.entered = true;
        }
        if let Some(drag) = &self.drag {
            if let Some(bar) = self.layout().bar(drag.axis) {
                let point = if drag.axis == Axis::Horizontal { x } else { y };
                self.scroll_to(
                    drag.axis,
                    drag.offset
                        .saturating_add(bar.scroll_delta(point - drag.origin)),
                );
            }
            return;
        }
        if !self.tracking {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            self.tracking = unsafe { TrackMouseEvent(&mut track) } != 0;
        }
        let hit = self.hit(x, y);
        let hand = hit.is_some()
            || [Axis::Horizontal, Axis::Vertical].into_iter().any(|axis| {
                self.layout()
                    .bar(axis)
                    .is_some_and(|bar| bar.thumb.contains(x, y))
            });
        unsafe {
            SetCursor(LoadCursorW(
                null_mut(),
                if hand { IDC_HAND } else { IDC_ARROW },
            ))
        };
        self.set_hover(hit);
    }

    fn scroll_to(&mut self, axis: Axis, amount: i32) {
        let old = (self.x, self.y);
        let layout = self.layout();
        match axis {
            Axis::Horizontal => self.x = amount.clamp(0, layout.content_w - layout.view.w),
            Axis::Vertical => self.y = amount.clamp(0, layout.content_h - layout.view.h),
        }
        if old != (self.x, self.y) {
            self.set_hover(None);
            self.redraw();
        }
    }

    fn wheel(&mut self, delta: i32, horizontal: bool) {
        let layout = self.layout();
        let axis = if horizontal || layout.bar(Axis::Vertical).is_none() {
            Axis::Horizontal
        } else {
            Axis::Vertical
        };
        if layout.bar(axis).is_none() {
            return;
        }
        let distance = self.px(98);
        let remainder = if axis == Axis::Horizontal {
            &mut self.h_wheel_remainder
        } else {
            &mut self.wheel_remainder
        };
        let movement = *remainder + delta * distance;
        *remainder = movement % 120;
        let offset = if axis == Axis::Horizontal {
            self.x
        } else {
            self.y
        };
        self.scroll_to(axis, offset + movement / 120);
    }

    fn click(&mut self, x: i32, y: i32) {
        self.clicked_tile = None;
        if self.fading() {
            return;
        }
        if self.search_area().is_some_and(|area| area.contains(x, y)) {
            self.focus_hit(Hit::Search);
            return;
        }
        unsafe { SetFocus(self.hwnd) };
        let layout = self.layout();
        for axis in [Axis::Horizontal, Axis::Vertical] {
            let Some(bar) = layout.bar(axis).filter(|bar| bar.track.contains(x, y)) else {
                continue;
            };
            let (origin, offset, page, thumb_pos) = if axis == Axis::Horizontal {
                (x, self.x, layout.view.w, bar.thumb.x)
            } else {
                (y, self.y, layout.view.h, bar.thumb.y)
            };
            if bar.thumb.contains(x, y) {
                self.drag = Some(Drag {
                    axis,
                    origin,
                    offset,
                });
                unsafe { SetCapture(self.hwnd) };
            } else {
                self.scroll_to(axis, offset + if origin < thumb_pos { -page } else { page });
            }
            return;
        }
        if let Some(hit) = self.hit(x, y) {
            if let Hit::Tile(index) = hit {
                self.focus = Some(hit);
                self.redraw();
                if self.prefs.single_click_open {
                    self.activate(hit);
                } else {
                    self.clicked_tile = self.item(index).map(|item| item.entry.path.clone());
                }
            } else {
                self.activate(hit);
            }
        } else if y < self.px(70) {
            let point = cursor();
            let packed = (point.x as u16 as u32) | ((point.y as u16 as u32) << 16);
            unsafe {
                PostMessageW(
                    self.hwnd,
                    WM_NCLBUTTONDOWN,
                    HTCAPTION as usize,
                    packed as isize,
                )
            };
        }
    }

    fn double_click(&mut self, x: i32, y: i32) {
        let first = self.clicked_tile.take();
        if !self.prefs.single_click_open
            && !self.fading()
            && let Some(Hit::Tile(index)) = self.hit(x, y)
            && let Some(path) = first
            && self.item(index).is_some_and(|item| item.entry.path == path)
        {
            self.activate(Hit::Tile(index));
        }
    }

    fn stop_drag(&mut self) {
        if self.drag.take().is_some() && unsafe { GetCapture() } == self.hwnd {
            unsafe { ReleaseCapture() };
        }
    }

    fn activate(&mut self, hit: Hit) {
        match hit {
            Hit::Close => self.hide(),
            Hit::Previous if self.page > 0 => self.change_page(self.page - 1),
            Hit::Next if self.page + 1 < self.page_count() => self.change_page(self.page + 1),
            Hit::Category | Hit::Sort | Hit::Size => self.open_menu(hit),
            Hit::Tile(index) => {
                if let Some(item) = self.item(index) {
                    self.launch_item(item.entry.path.clone(), item.entry.name.clone());
                }
            }
            _ => {}
        }
    }

    fn launch_item(&mut self, path: std::path::PathBuf, name: String) {
        match catalog::launch(path) {
            Ok(completion) => self.pending_launch = Some(PendingLaunch { name, completion }),
            Err(_) => self.launch_failed(&name),
        }
    }

    fn update_launch(&mut self) {
        let Some(pending) = &self.pending_launch else {
            return;
        };
        match pending.completion.try_recv() {
            Ok(true) => {
                self.pending_launch = None;
                self.launch_succeeded();
            }
            Ok(false) | Err(mpsc::TryRecvError::Disconnected) => {
                let pending = self.pending_launch.take().unwrap();
                self.launch_failed(&pending.name);
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    fn launch_succeeded(&mut self) {
        self.notice = None;
        if self.prefs.hide_after_open && self.visible() {
            self.hide();
        } else {
            self.redraw();
        }
    }

    fn launch_failed(&mut self, name: &str) {
        self.notice = Some(format!("无法打开 {name}"));
        let _ = self.refresh.send(());
        self.redraw();
    }

    fn reset_scroll(&mut self) {
        self.x = 0;
        self.y = 0;
        self.wheel_remainder = 0;
        self.h_wheel_remainder = 0;
        self.set_hover(None);
        self.focus = None;
        self.clicked_tile = None;
    }

    fn change_page(&mut self, page: usize) {
        self.page = page;
        self.reset_scroll();
        self.redraw();
    }

    fn save(&mut self, next: Preferences) {
        if next == self.prefs {
            return;
        }
        let old = self.prefs;
        self.prefs = next;
        if old.show_search && !next.show_search {
            self.query.clear();
            if let Some(search) = &self.search {
                search.clear();
            }
        }
        if next.grid != old.grid
            || next.filter != old.filter
            || next.sort != old.sort
            || next.descending != old.descending
            || next.show_search != old.show_search
        {
            self.page = 0;
            self.reset_scroll();
            self.reindex();
        }
        if (next.grid != old.grid || next.show_search != old.show_search) && self.visible() {
            self.refit();
        }
        self.notice = next.save().err().map(|_| "设置保存失败".into());
        settings_window::sync(next, self.notice.as_deref());
        self.redraw();
    }

    fn key(&mut self, key: u16) -> bool {
        match key {
            0x46 if self.search_area().is_some()
                && unsafe { GetKeyState(i32::from(VK_CONTROL)) } < 0 =>
            {
                self.focus_hit(Hit::Search);
            }
            VK_ESCAPE => self.hide(),
            VK_F5 => {
                self.notice = None;
                let _ = self.refresh.send(());
                self.redraw();
            }
            VK_PRIOR => self.activate(Hit::Previous),
            VK_NEXT => self.activate(Hit::Next),
            VK_RETURN | VK_SPACE => {
                if let Some(hit) = self.focus {
                    self.activate(hit);
                }
            }
            VK_TAB => {
                let mut order: Vec<_> = self
                    .controls()
                    .into_iter()
                    .map(|(hit, _)| hit)
                    .filter(|&hit| self.enabled(hit))
                    .collect();
                if self.search_area().is_some() {
                    order.insert(0, Hit::Search);
                }
                order.extend((0..self.page_items()).map(Hit::Tile));
                let reverse = unsafe { GetKeyState(VK_SHIFT as i32) } < 0;
                let len = order.len();
                let current = if self
                    .search
                    .as_ref()
                    .is_some_and(|search| unsafe { GetFocus() == search.hwnd })
                {
                    Some(Hit::Search)
                } else {
                    self.focus
                };
                let next = current
                    .and_then(|hit| order.iter().position(|&value| value == hit))
                    .map_or(if reverse { len - 1 } else { 0 }, |index| {
                        (index + if reverse { len - 1 } else { 1 }) % len
                    });
                self.focus_hit(order[next]);
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END => {
                let count = self.page_items();
                if count == 0 {
                    return true;
                }
                let index = if let Some(Hit::Tile(index)) = self.focus {
                    index
                } else {
                    0
                };
                let size = usize::from(self.prefs.grid.columns);
                let next = match key {
                    VK_LEFT => index.saturating_sub(1),
                    VK_RIGHT => (index + 1).min(count - 1),
                    VK_UP => index.saturating_sub(size),
                    VK_DOWN => (index + size).min(count - 1),
                    VK_END => count - 1,
                    _ => 0,
                };
                self.focus_hit(Hit::Tile(next));
            }
            _ => return false,
        }
        true
    }

    fn focus_hit(&mut self, hit: Hit) {
        if hit == Hit::Search {
            if let Some(search) = &self.search {
                search.focus();
            }
        } else if self
            .search
            .as_ref()
            .is_some_and(|search| unsafe { GetFocus() == search.hwnd })
        {
            unsafe { SetFocus(self.hwnd) };
        }
        self.focus = Some(hit);
        if let Hit::Tile(index) = hit {
            let layout = self.layout();
            let tile = layout.cell(index);
            let view = layout.view;
            let dx = if tile.x < view.x {
                tile.x - view.x
            } else {
                (tile.right() - view.right()).max(0)
            };
            let dy = if tile.y < view.y {
                tile.y - view.y
            } else {
                (tile.bottom() - view.bottom()).max(0)
            };
            self.scroll_to(Axis::Horizontal, self.x + dx);
            self.scroll_to(Axis::Vertical, self.y + dy);
        }
        self.redraw();
    }

    fn open_menu(&mut self, hit: Hit) {
        self.set_hover(None);
        let area = self
            .controls()
            .into_iter()
            .find(|(value, _)| *value == hit)
            .map(|(_, area)| area)
            .unwrap();
        let mut point = POINT {
            x: area.x,
            y: area.y,
        };
        unsafe { ClientToScreen(self.hwnd, &mut point) };
        let content = match hit {
            Hit::Category => menu::category(self.prefs.filter),
            Hit::Sort => menu::sort(self.prefs.sort, self.prefs.descending),
            Hit::Size => Content::Grid(GridEditor::new(self.prefs.grid)),
            _ => return,
        };
        let placement = if hit == Hit::Size {
            Placement::End
        } else {
            Placement::Start
        };
        menu::show(
            self.hwnd,
            Rect::new(point.x, point.y, area.w, area.h),
            placement,
            content,
        );
    }

    fn apply_menu(&mut self, id: usize, data: LPARAM) {
        let mut next = self.prefs;
        match id {
            10..=13 => next.filter = (id - 10) as u8,
            20..=22 => next.sort = (id - 20) as u8,
            24..=25 => next.descending = id == 25,
            menu::GRID_APPLIED => next.grid = GridSize::new(data as u16, (data >> 16) as u16),
            settings_window::TILE_BACKGROUND => next.tile_background = !next.tile_background,
            settings_window::TILE_BORDER => next.tile_border = !next.tile_border,
            settings_window::SHOW_ITEM_TYPE => next.show_item_type = !next.show_item_type,
            settings_window::SHOW_SEARCH => next.show_search = !next.show_search,
            settings_window::ROUNDED_ICONS => next.rounded_icons = !next.rounded_icons,
            settings_window::SHOW_SHORTCUT_ARROW => {
                next.show_shortcut_arrow = !next.show_shortcut_arrow
            }
            settings_window::SINGLE_CLICK_OPEN => next.single_click_open = true,
            settings_window::DOUBLE_CLICK_OPEN => next.single_click_open = false,
            settings_window::HIDE_AFTER_OPEN => next.hide_after_open = !next.hide_after_open,
            settings_window::SCREEN_TOP => {
                self.top_trigger = TopTrigger::Idle;
                next.screen_top = !next.screen_top;
            }
            settings_window::STARTUP => {
                let error = startup::set_enabled(!startup::enabled()).err();
                let notice = error
                    .as_ref()
                    .map(|error| format!("无法更改开机启动设置：{error}"));
                return settings_window::sync(self.prefs, notice.as_deref());
            }
            _ => return self.context_action(id),
        }
        self.save(next);
    }

    fn tray(&self, operation: u32) {
        let icon = self.tray_icon.as_ref().map_or_else(
            || unsafe { LoadIconW(null_mut(), IDI_APPLICATION) },
            Icon::handle,
        );
        native::notify_tray(self.hwnd, TRAY, operation, icon);
    }

    fn show_context_menu(&mut self, point: POINT) {
        self.set_hover(None);
        let entries = vec![
            Entry::choice(
                1,
                if self.visible() {
                    "隐藏面板"
                } else {
                    "显示面板"
                },
                false,
            ),
            Entry::choice(5, "打开桌面文件夹", false),
            Entry::choice(2, "刷新桌面", false),
            Entry::choice(3, "设置", false),
            Entry::Divider,
            Entry::choice(4, "退出", false),
        ];
        menu::show(
            self.hwnd,
            Rect::new(point.x, point.y, 0, 0),
            Placement::Context,
            Content::Choices(entries),
        );
    }

    fn context_action(&mut self, id: usize) {
        match id {
            1 if self.visible() => self.hide(),
            1 => self.show_from_tray(),
            2 => {
                self.notice = None;
                let _ = self.refresh.send(());
                self.redraw();
            }
            3 => {
                self.hide();
                settings_window::show(self.hwnd, self.prefs);
            }
            4 => {
                unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
            }
            5 => {
                if catalog::open_desktop().is_ok() {
                    self.launch_succeeded();
                } else {
                    self.launch_failed("桌面文件夹");
                }
            }
            _ => {}
        }
    }
}

enum WindowPosition {
    TopLeft,
    TopCentered,
    Centered,
    Existing(POINT),
}

fn animation_progress(elapsed: Duration, duration: Duration) -> f64 {
    (elapsed.as_secs_f64() / duration.as_secs_f64()).min(1.0)
}

impl WindowPosition {
    fn origin(self, monitor: &Monitor, width: i32, height: i32, inset: i32) -> POINT {
        let work = monitor.work;
        let bounds = monitor.bounds;
        let centered_x = bounds.left + (bounds.right - bounds.left - width) / 2;
        let anchor = match self {
            Self::TopLeft => POINT {
                x: work.left + inset,
                y: work.top + inset,
            },
            Self::TopCentered => {
                return POINT {
                    x: centered_x,
                    y: bounds.top,
                };
            }
            Self::Centered => POINT {
                x: centered_x,
                y: bounds.top + (bounds.bottom - bounds.top - height) / 2,
            },
            Self::Existing(point) => point,
        };
        POINT {
            x: anchor
                .x
                .clamp(work.left, (work.right - width).max(work.left)),
            y: anchor
                .y
                .clamp(work.top, (work.bottom - height).max(work.top)),
        }
    }
}

fn point(param: LPARAM) -> (i32, i32) {
    (param as i16 as i32, (param >> 16) as i16 as i32)
}

fn panel_context_menu(window: HWND, location: LPARAM) {
    if shell_menu::is_open() {
        return;
    }
    let target = PANEL.with(|cell| {
        let mut state = cell.try_borrow_mut().ok()?;
        let panel = state.as_mut().filter(|panel| !panel.fading())?;
        let (anchor, hit) = if location == -1 {
            if let Some(Hit::Tile(index)) = panel.focus {
                let area = panel.layout().cell(index);
                let mut anchor = POINT {
                    x: area.x + area.w / 2,
                    y: area.y + area.h / 2,
                };
                unsafe { ClientToScreen(window, &mut anchor) };
                (anchor, panel.focus)
            } else {
                (cursor(), None)
            }
        } else {
            let (x, y) = point(location);
            let anchor = POINT { x, y };
            let mut local = anchor;
            unsafe { ScreenToClient(window, &mut local) };
            (anchor, panel.hit(local.x, local.y))
        };
        if let Some(Hit::Tile(index)) = hit
            && let Some(item) = panel.item(index)
        {
            let path = item.entry.path.clone();
            panel.set_hover(None);
            return Some((anchor, path));
        }
        panel.show_context_menu(anchor);
        None
    });
    if let Some((anchor, path)) = target {
        menu::dismiss();
        // The native menu runs a nested message loop, so the panel must not stay borrowed.
        if shell_menu::show(window, anchor, &path).is_err() {
            PANEL.with(|cell| {
                if let Some(panel) = cell.borrow_mut().as_mut() {
                    panel.notice = Some("无法打开项目的右键菜单".into());
                    let _ = panel.refresh.send(());
                    panel.redraw();
                }
            });
        }
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if let Some(result) = shell_menu::handle_message(message, w, l) {
        return result;
    }
    if message == WM_CONTEXTMENU {
        panel_context_menu(window, l);
        return 0;
    }
    if message == WM_ERASEBKGND {
        return 1;
    }
    if message == WM_CTLCOLOREDIT
        && let Some(brush) = search::colors(window, l as HWND, w as HDC)
    {
        return brush;
    }
    if message == WM_CLOSE {
        menu::dismiss();
        shell_menu::dismiss();
        settings_window::close();
        unsafe { DestroyWindow(window) };
        return 0;
    }
    if message == WM_DESTROY {
        native::notify_tray(window, TRAY, NIM_DELETE, null_mut());
        unsafe {
            UnregisterHotKey(window, SHOW_HOTKEY);
            PostQuitMessage(0);
        }
        return 0;
    }
    let handled = PANEL.with(|cell| {
        let Ok(mut state) = cell.try_borrow_mut() else {
            return false;
        };
        let Some(panel) = state.as_mut() else {
            return false;
        };
        match message {
            WM_PAINT => paint::paint(panel),
            WM_TIMER if w == POPUP_TIMER => panel.tick(),
            WM_HOTKEY if w == SHOW_HOTKEY as usize => {
                menu::dismiss();
                shell_menu::dismiss();
                let monitor = Monitor::at(cursor());
                panel.show_on(&monitor, WindowPosition::Centered, true);
            }
            UPDATED => panel.update_items(),
            menu::SELECTED => panel.apply_menu(w, l),
            OPEN_PANEL => {
                if !panel.visible() {
                    panel.show(true);
                } else {
                    unsafe { SetForegroundWindow(window) };
                }
            }
            REPOSITION | WM_DISPLAYCHANGE => {
                if panel.visible() {
                    panel.refit();
                }
            }
            WM_DPICHANGED => {
                if panel.dpi != w as u16 as u32 {
                    unsafe { PostMessageW(window, REPOSITION, 0, 0) };
                }
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOMPOSITIONCHANGED => {
                panel.tint = native::backdrop(window);
                let _ = panel.refresh.send(());
                panel.redraw();
            }
            TRAY => match l as u16 as u32 {
                WM_LBUTTONDBLCLK => panel.show_from_tray(),
                WM_CONTEXTMENU => panel.show_context_menu(cursor()),
                _ => {}
            },
            WM_MOUSEMOVE => {
                let (x, y) = point(l);
                panel.motion(x, y);
            }
            WM_MOUSELEAVE => {
                panel.tracking = false;
                panel.set_hover(None);
            }
            WM_LBUTTONDOWN => {
                let (x, y) = point(l);
                panel.click(x, y);
            }
            WM_LBUTTONDBLCLK => {
                let (x, y) = point(l);
                panel.double_click(x, y);
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED => panel.stop_drag(),
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let horizontal = message == WM_MOUSEHWHEEL || w as u16 as u32 & MK_SHIFT != 0;
                let delta = (w >> 16) as i16 as i32;
                panel.wheel(
                    if message == WM_MOUSEHWHEEL {
                        delta
                    } else {
                        -delta
                    },
                    horizontal,
                );
            }
            WM_KEYDOWN => return panel.key(w as u16),
            WM_COMMAND
                if (w >> 16) as u32 == EN_CHANGE
                    && panel
                        .search
                        .as_ref()
                        .is_some_and(|search| l == search.hwnd as LPARAM) =>
            {
                panel.search_changed();
            }
            WM_KILLFOCUS => {
                panel.focus = None;
                panel.redraw();
            }
            _ if message == panel.tray_created => panel.tray(NIM_ADD),
            _ => return false,
        }
        true
    });
    if handled {
        0
    } else {
        unsafe { DefWindowProcW(window, message, w, l) }
    }
}

fn run() -> io::Result<()> {
    let from_startup = std::env::args_os().skip(1).any(|arg| arg == startup::ARG);
    unsafe {
        let mutex = CreateMutexW(null(), 0, w!("Local\\DesktopGridPanel.Instance"));
        if mutex.is_null() {
            return Err(io::Error::last_os_error());
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if !from_startup {
                let window = FindWindowW(CLASS, null());
                if !window.is_null() {
                    PostMessageW(window, OPEN_PANEL, 0, 0);
                }
            }
            CloseHandle(mutex);
            return Ok(());
        }
        let initialized = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32) >= 0;
        let result = message_loop(from_startup);
        if initialized {
            CoUninitialize();
        }
        CloseHandle(mutex);
        result
    }
}

fn message_loop(from_startup: bool) -> io::Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(null());
        menu::register(instance)?;
        settings_window::register(instance)?;
        let class = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error());
        }
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            CLASS,
            w!("Lattice"),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
        let frame_timer = CreateWaitableTimerExW(
            null(),
            null(),
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            SYNCHRONIZATION_SYNCHRONIZE | TIMER_MODIFY_STATE,
        );
        let mut panel = Panel::new(window);
        panel.frame_timer = frame_timer;
        if startup::migrate_executable().is_err() {
            panel.notice = Some("无法更新开机启动路径".into());
        }
        if RegisterHotKey(
            window,
            SHOW_HOTKEY,
            MOD_WIN | MOD_NOREPEAT,
            u32::from(VK_OEM_6),
        ) == 0
        {
            panel.notice = Some("无法注册快捷键 Win + ]".into());
        }
        PANEL.with(|cell| {
            let mut state = cell.borrow_mut();
            let panel = state.insert(panel);
            panel.tray(NIM_ADD);
            if from_startup {
                panel.top_trigger = TopTrigger::Latched;
            } else {
                panel.show(true);
            }
        });
        SetTimer(window, POPUP_TIMER, IDLE_MS, None);
        let mut message = MSG::default();
        let timer_count = u32::from(!frame_timer.is_null());
        let result = loop {
            match MsgWaitForMultipleObjectsEx(
                timer_count,
                &frame_timer,
                INFINITE,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            ) {
                WAIT_FAILED => break Err(io::Error::last_os_error()),
                WAIT_OBJECT_0 if timer_count != 0 => {
                    PANEL.with(|cell| {
                        if let Some(panel) = cell.borrow_mut().as_mut() {
                            panel.tick_top_popup(cursor(), Instant::now());
                        }
                    });
                }
                _ => {}
            }
            if PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if message.message == WM_QUIT {
                    break Ok(());
                }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        };
        PANEL.with(|cell| cell.replace(None));
        if !frame_timer.is_null() {
            CloseHandle(frame_timer);
        }
        result
    }
}

fn main() {
    if let Err(error) = run() {
        let text = wide(format!("无法启动 Lattice：{error}"));
        unsafe {
            MessageBoxW(
                null_mut(),
                text.as_ptr(),
                w!("Lattice"),
                MB_OK | MB_ICONERROR,
            )
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_edge_requires_one_second_on_the_same_display() {
        let start = Instant::now();
        let first = Some((0, 0, 1920));
        let second = Some((1920, 0, 3840));
        let mut trigger = TopTrigger::default();
        assert!(!trigger.observe(first, start));
        assert!(!trigger.observe(first, start + Duration::from_millis(999)));
        assert!(!trigger.observe(None, start + Duration::from_secs(1)));
        assert!(!trigger.observe(first, start + Duration::from_secs(2)));
        assert!(!trigger.observe(second, start + Duration::from_millis(2_500)));
        assert!(!trigger.observe(second, start + Duration::from_millis(3_499)));
        assert!(trigger.observe(second, start + Duration::from_millis(3_500)));
        assert!(!trigger.observe(second, start + Duration::from_secs(5)));
    }

    #[test]
    fn top_edge_and_tray_place_the_panel_on_the_selected_display() {
        let monitor = Monitor {
            bounds: RECT {
                left: -1920,
                top: 100,
                right: 0,
                bottom: 1180,
            },
            work: RECT {
                left: -1920,
                top: 140,
                right: 0,
                bottom: 1180,
            },
            dpi: 96,
        };
        assert!(monitor.at_top(POINT { x: -1200, y: 100 }));
        assert!(!monitor.at_top(POINT { x: -1920, y: 400 }));
        let top = WindowPosition::TopCentered.origin(&monitor, 500, 420, 12);
        let center = WindowPosition::Centered.origin(&monitor, 500, 420, 12);
        assert_eq!((top.x, top.y), (-1210, 100));
        assert_eq!((center.x, center.y), (-1210, 430));
    }

    fn test_window() -> HWND {
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        assert!(!hwnd.is_null());
        hwnd
    }

    #[test]
    fn search_focus_repaint_keeps_the_dark_background() {
        let hwnd = test_window();
        let edit = search::SearchBox::new(hwnd).unwrap();
        unsafe {
            let display = GetDC(hwnd);
            let dc = CreateCompatibleDC(display);
            let bitmap = CreateCompatibleBitmap(display, 1, 1);
            ReleaseDC(hwnd, display);
            let old = SelectObject(dc, bitmap);
            let brush = PANEL.with(|state| {
                let _borrow = state.borrow_mut();
                window_proc(hwnd, WM_CTLCOLOREDIT, dc as WPARAM, edit.hwnd as LPARAM)
            });
            assert_eq!(brush, GetStockObject(DC_BRUSH) as LRESULT);
            assert_eq!(GetTextColor(dc), paint::INK);
            assert_eq!(GetBkColor(dc), paint::SEARCH_FILL);
            FillRect(
                dc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: 1,
                    bottom: 1,
                },
                brush as HBRUSH,
            );
            assert_eq!(GetPixel(dc, 0, 0), paint::SEARCH_FILL);
            DeleteObject(SelectObject(dc, old));
            DeleteDC(dc);
            DestroyWindow(hwnd);
        }
    }

    #[test]
    fn search_filters_names_and_resets_pagination() {
        let hwnd = test_window();
        let mut panel = Panel::new(hwnd);
        panel.prefs = Preferences {
            grid: GridSize::new(3, 3),
            ..Preferences::default()
        };
        let entries = [
            ("工作 Report.docx", Kind::File),
            ("工作 Reports", Kind::Folder),
            ("个人笔记.txt", Kind::File),
        ];
        panel.snapshot = Some(Snapshot {
            items: entries
                .into_iter()
                .cycle()
                .take(12)
                .map(|(name, kind)| Item {
                    entry: catalog::Entry {
                        path: name.into(),
                        name: name.into(),
                        kind,
                        extension: String::new(),
                        modified: None,
                    },
                    icons: Default::default(),
                    icons_without_arrow: Default::default(),
                })
                .collect(),
            unavailable: false,
        });
        panel.reindex();
        panel.change_page(1);
        let edit = panel.search.as_ref().unwrap().hwnd;
        unsafe { SetWindowTextW(edit, w!(" 工作 rEpOrT ")) };
        panel.search_changed();
        assert_eq!((panel.page, panel.ordered.len()), (0, 8));
        panel.prefs.filter = 1;
        panel.reindex();
        assert_eq!(panel.ordered.len(), 4);
        assert_eq!(panel.item(0).unwrap().entry.name, "工作 Reports");
        unsafe { SetWindowTextW(edit, w!("缺少的项目")) };
        panel.search_changed();
        assert_eq!(panel.page_items(), 0);
        panel.search.as_ref().unwrap().clear();
        panel.search_changed();
        assert_eq!(panel.page_items(), 4);

        unsafe { DestroyWindow(hwnd) };
    }

    #[test]
    fn pending_launch_leaves_the_panel_responsive() {
        let hwnd = test_window();
        let mut panel = Panel::new(hwnd);
        panel.show(false);
        let (result, completion) = mpsc::channel();
        panel.pending_launch = Some(PendingLaunch {
            name: "Test item".into(),
            completion,
        });

        panel.tick();
        assert!(panel.visible());
        panel.activate(Hit::Close);
        assert!(!panel.visible());
        panel.show(false);
        assert!(result.send(true).is_err());
        panel.tick();
        assert!(panel.visible());

        panel.hide();
        drop(panel);
        unsafe { DestroyWindow(hwnd) };
    }

    #[test]
    fn successful_launch_obeys_the_hide_preference() {
        let hwnd = test_window();
        let mut panel = Panel::new(hwnd);
        for hide in [false, true] {
            panel.show(false);
            panel.prefs.hide_after_open = hide;
            let (result, completion) = mpsc::channel();
            panel.pending_launch = Some(PendingLaunch {
                name: "Test item".into(),
                completion,
            });
            result.send(true).unwrap();
            panel.update_launch();
            assert_eq!(panel.visible(), !hide);
            assert!(panel.pending_launch.is_none());
        }
        drop(panel);
        unsafe { DestroyWindow(hwnd) };
    }

    #[test]
    fn top_popup_slides_in_and_fades_after_pointer_leaves() {
        let hwnd = test_window();
        let mut panel = Panel::new(hwnd);
        panel.prefs.grid = GridSize::new(3, 3);
        panel.show_on(&Monitor::at(cursor()), WindowPosition::TopCentered, false);
        let popup = panel.top_popup.as_ref().unwrap();
        let PopupPhase::Opening(started) = popup.phase else {
            panic!("expected slide animation");
        };
        let origin = popup.origin;
        assert_eq!(origin.y, popup.screen.top);
        let inside = POINT {
            x: origin.x + 20,
            y: origin.y + 20,
        };
        let outside = POINT {
            x: origin.x - 1,
            y: inside.y,
        };
        let mut frame = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut frame) };
        assert!(frame.top < origin.y);
        let opened = started + SLIDE_TIME;
        panel.tick_top_popup(inside, opened);
        unsafe { GetWindowRect(hwnd, &mut frame) };
        assert_eq!(frame.top, origin.y);

        let left = opened + Duration::from_millis(20);
        panel.tick_top_popup(outside, left);
        let faded = left + Duration::from_millis(100);
        panel.tick_top_popup(outside, faded);
        assert!(panel.fading());
        panel.tick_top_popup(outside, faded + FADE_TIME / 2);
        assert!(panel.visible() && panel.fading());
        panel.tick_top_popup(inside, faded + FADE_TIME / 2);
        assert!(panel.visible() && !panel.fading());

        let left_again = faded + FADE_TIME;
        panel.tick_top_popup(outside, left_again);
        let faded_again = left_again + Duration::from_millis(100);
        panel.tick_top_popup(outside, faded_again);
        panel.tick_top_popup(outside, faded_again + FADE_TIME);
        assert!(!panel.visible() && panel.top_popup.is_none());
        drop(panel);
        unsafe { DestroyWindow(hwnd) };
    }

    #[test]
    fn desktop_item_uses_the_configured_click_gesture() {
        let hwnd = test_window();
        let mut panel = Panel::new(hwnd);
        panel.prefs = Preferences {
            grid: GridSize::new(3, 3),
            ..Preferences::default()
        };
        let name = format!("desktop-grid-test-{}", std::process::id());
        let path = std::env::temp_dir().join(&name).join("missing.exe");
        assert!(!path.exists());
        panel.snapshot = Some(Snapshot {
            items: vec![Item {
                entry: catalog::Entry {
                    path,
                    name,
                    kind: Kind::File,
                    extension: "EXE".into(),
                    modified: None,
                },
                icons: Default::default(),
                icons_without_arrow: Default::default(),
            }],
            unavailable: false,
        });
        panel.reindex();
        panel.fit(&Monitor::at(cursor()), WindowPosition::Centered);
        let layout = panel.layout();
        let tile = layout.cell(0);
        let empty = layout.cell(1);
        let (x, y) = (tile.x + tile.w / 2, tile.y + tile.h / 2);
        panel.click(x, y);
        assert_eq!(panel.focus, Some(Hit::Tile(0)));
        assert!(panel.pending_launch.is_none());
        panel.double_click(empty.x + empty.w / 2, y);
        assert!(panel.pending_launch.is_none());
        panel.click(x, y);
        panel.double_click(x, y);
        assert!(panel.pending_launch.is_some());
        let deadline = Instant::now() + Duration::from_secs(3);
        while panel.pending_launch.is_some() && Instant::now() < deadline {
            panel.update_launch();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(panel.notice.is_some());

        panel.prefs.single_click_open = true;
        panel.click(x, y);
        assert!(panel.pending_launch.is_some());
        assert!(panel.clicked_tile.is_none());
        drop(panel);
        unsafe { DestroyWindow(hwnd) };
    }
}
