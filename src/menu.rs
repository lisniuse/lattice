use crate::{
    font::Role,
    layout::{GridSize, MIN_SIZE, Rect, px},
    native::{self, Monitor},
    paint::{Canvas, Glyph, INK, Surface, rgb},
};
use std::{
    cell::RefCell,
    io,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

const CLASS: *const u16 = w!("DesktopGridPanel.Menu");
pub const SELECTED: u32 = WM_APP + 5;
pub const GRID_APPLIED: usize = 100;
const BACKGROUND: u32 = rgb(39, 33, 41);
const BORDER: u32 = rgb(107, 81, 87);
const SELECTED_ROW: u32 = rgb(78, 55, 59);
const SECONDARY: u32 = rgb(187, 170, 175);
const PEACH: u32 = rgb(255, 192, 153);

pub enum Entry {
    Choice {
        id: usize,
        label: &'static str,
        checked: bool,
    },
    Divider,
}
impl Entry {
    pub fn choice(id: usize, label: &'static str, checked: bool) -> Self {
        Self::Choice { id, label, checked }
    }
}

pub enum Content {
    Choices(Vec<Entry>),
    Grid(GridEditor),
}

pub enum Placement {
    Start,
    End,
    Context,
}

pub fn category(filter: u8) -> Content {
    Content::Choices(
        crate::FILTERS
            .into_iter()
            .enumerate()
            .map(|(index, label)| Entry::choice(10 + index, label, index == usize::from(filter)))
            .collect(),
    )
}

pub fn sort(sort: u8, descending: bool) -> Content {
    let mut entries: Vec<_> = crate::SORTS
        .into_iter()
        .enumerate()
        .map(|(index, label)| Entry::choice(20 + index, label, index == usize::from(sort)))
        .collect();
    entries.extend([
        Entry::Divider,
        Entry::choice(24, "升序", !descending),
        Entry::choice(25, "降序", descending),
    ]);
    Content::Choices(entries)
}

pub struct GridEditor {
    fields: [String; 2],
    active: usize,
    replace: bool,
    show_error: bool,
}

impl GridEditor {
    pub fn new(size: GridSize) -> Self {
        Self {
            fields: [size.columns.to_string(), size.rows.to_string()],
            active: 0,
            replace: true,
            show_error: false,
        }
    }

    fn size(&self) -> Option<GridSize> {
        let columns: u16 = self.fields[0].parse().ok()?;
        let rows: u16 = self.fields[1].parse().ok()?;
        (columns >= MIN_SIZE && rows >= MIN_SIZE).then(|| GridSize::new(columns, rows))
    }

    fn input(&mut self, character: char) {
        if !character.is_ascii_digit() && character != '\u{8}' {
            return;
        }
        let text = &mut self.fields[self.active];
        if self.replace {
            text.clear();
            self.replace = false;
        }
        if character == '\u{8}' {
            text.pop();
        } else if text.len() < 5 {
            text.push(character);
        }
        self.show_error = false;
    }

    fn step(&mut self, field: usize, increment: bool) {
        let value = self.fields[field]
            .parse::<u16>()
            .unwrap_or(MIN_SIZE)
            .max(MIN_SIZE);
        let next = if increment {
            value.saturating_add(1)
        } else {
            value.saturating_sub(1).max(MIN_SIZE)
        };
        self.fields[field] = next.to_string();
        self.active = field;
        self.replace = true;
        self.show_error = false;
    }
}

struct Menu {
    window: HWND,
    owner: HWND,
    width: i32,
    height: i32,
    dpi: u32,
    row: i32,
    content: Content,
    picked: Option<usize>,
    hover: Option<(i32, i32)>,
    surface: Option<Surface>,
    tint: Option<u32>,
}

thread_local! {
    static OPEN: RefCell<Option<Menu>> = const { RefCell::new(None) };
}

pub fn register(instance: HINSTANCE) -> io::Result<()> {
    let class = WNDCLASSW {
        style: CS_DROPSHADOW,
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
    OPEN.with(|state| state.try_borrow().is_ok_and(|menu| menu.is_some()))
}

pub fn dismiss() {
    finish(None, false);
}

pub fn show(owner: HWND, anchor: Rect, placement: Placement, content: Content) {
    dismiss();
    let monitor = Monitor::at(POINT {
        x: anchor.x + anchor.w / 2,
        y: anchor.y + anchor.h / 2,
    });
    let p = |value| px(value, monitor.dpi);
    let work = monitor.work;
    let work_w = work.right - work.left;
    let work_h = work.bottom - work.top;
    if work_w < 1 || work_h < 1 {
        return;
    }
    let (width, row, height, picked) = match &content {
        Content::Choices(entries) => {
            let regular = entries
                .iter()
                .filter(|entry| matches!(entry, Entry::Choice { .. }))
                .count() as i32;
            let divider = (entries.len() as i32 - regular) * p(9);
            let row = p(34).min(((work_h - p(16) - divider) / regular.max(1)).max(1));
            let picked = entries
                .iter()
                .position(|entry| matches!(entry, Entry::Choice { checked: true, .. }));
            (
                p(if matches!(placement, Placement::Context) {
                    238
                } else {
                    176
                }),
                row,
                row * regular + divider + p(14),
                picked,
            )
        }
        Content::Grid(_) => (p(250), p(36), p(160), None),
    };
    let width = width.min(work_w);
    let height = height.min(work_h);
    let (x, y) = popup_position(anchor, &placement, work, width, height, p(5));
    let window = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            CLASS,
            w!("Lattice 菜单"),
            WS_POPUP,
            x,
            y,
            width,
            height,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    };
    if window.is_null() {
        return;
    }
    OPEN.with(|state| {
        state.replace(Some(Menu {
            window,
            owner,
            width,
            height,
            dpi: monitor.dpi,
            row,
            content,
            picked,
            hover: None,
            surface: None,
            tint: matches!(placement, Placement::Context).then(|| native::backdrop(window)),
        }));
    });
    unsafe {
        let region = CreateRoundRectRgn(0, 0, width, height, p(17), p(17));
        if !region.is_null() && SetWindowRgn(window, region, 0) == 0 {
            DeleteObject(region);
        }
        SetWindowPos(window, HWND_TOPMOST, x, y, width, height, SWP_SHOWWINDOW);
        SetForegroundWindow(window);
        SetFocus(window);
        SetCapture(window);
        InvalidateRect(window, null(), 0);
    }
}

fn popup_position(
    anchor: Rect,
    placement: &Placement,
    work: RECT,
    width: i32,
    height: i32,
    gap: i32,
) -> (i32, i32) {
    let x = if matches!(placement, Placement::End) {
        anchor.right() - width
    } else {
        anchor.x
    };
    let below = anchor.bottom() + gap;
    let above = anchor.y - gap - height;
    let y = if matches!(placement, Placement::Context) && above >= work.top
        || below + height > work.bottom && above >= work.top
    {
        above
    } else {
        below
    };
    (
        x.clamp(work.left, work.right - width),
        y.clamp(work.top, work.bottom - height),
    )
}

fn finish(action: Option<(usize, LPARAM)>, restore: bool) {
    let Some(menu) = OPEN.with(|state| state.replace(None)) else {
        return;
    };
    unsafe {
        if GetCapture() == menu.window {
            ReleaseCapture();
        }
        DestroyWindow(menu.window);
        if restore && IsWindowVisible(menu.owner) != 0 {
            SetForegroundWindow(menu.owner);
            SetFocus(menu.owner);
        }
        if let Some((id, data)) = action {
            PostMessageW(menu.owner, SELECTED, id, data);
        }
    }
}

enum ResultOfInput {
    Keep,
    Dismiss,
    Submit(usize, LPARAM),
}

impl Menu {
    fn redraw(&self) {
        unsafe { InvalidateRect(self.window, null(), 0) };
    }

    fn choice_rows<'a>(&'a self, entries: &'a [Entry]) -> impl Iterator<Item = Rect> + 'a {
        let edge = px(7, self.dpi);
        let divider = px(9, self.dpi);
        let row = self.row;
        entries.iter().scan(edge, move |y, entry| {
            let height = if matches!(entry, Entry::Divider) {
                divider
            } else {
                row
            };
            let area = Rect::new(edge, *y, self.width - 2 * edge, height);
            *y += height;
            Some(area)
        })
    }

    fn editor_controls(&self) -> ([[Rect; 3]; 2], Rect) {
        let p = |value| px(value, self.dpi);
        let controls = [0, 1].map(|index| {
            let y = p(11) + index * self.row;
            let right = self.width - p(11);
            [
                Rect::new(right - p(130), y, p(29), p(30)),
                Rect::new(right - p(97), y, p(64), p(30)),
                Rect::new(right - p(29), y, p(29), p(30)),
            ]
        });
        (
            controls,
            Rect::new(p(11), self.height - p(45), self.width - p(22), p(33)),
        )
    }

    fn paint(&mut self) {
        let mut paint = PAINTSTRUCT::default();
        let dc = unsafe { BeginPaint(self.window, &mut paint) };
        if !dc.is_null() {
            let mut surface = self
                .surface
                .take()
                .or_else(|| Surface::new(dc, self.width, self.height, self.dpi));
            if let Some(surface) = &mut surface {
                surface.render(self.tint, |canvas| self.draw(canvas));
                surface.present(dc, paint.rcPaint);
            }
            self.surface = surface;
        }
        unsafe {
            EndPaint(self.window, &paint);
        }
    }

    fn draw(&self, canvas: &Canvas<'_>) {
        let p = |value| px(value, self.dpi);
        let highlight = |area: Rect| self.hover.is_some_and(|(x, y)| area.contains(x, y));
        canvas.rounded(
            Rect::new(0, 0, self.width, self.height),
            self.tint.is_none().then_some(BACKGROUND),
            Some(BORDER),
            17,
        );
        match &self.content {
            Content::Choices(entries) => {
                for (index, (entry, area)) in
                    entries.iter().zip(self.choice_rows(entries)).enumerate()
                {
                    match entry {
                        Entry::Divider => canvas.rounded(
                            Rect::new(area.x + p(8), area.y + area.h / 2, area.w - p(16), 1),
                            Some(BORDER),
                            None,
                            0,
                        ),
                        Entry::Choice { label, checked, .. } => {
                            if self.picked == Some(index) {
                                canvas.rounded(area, Some(SELECTED_ROW), None, 12);
                            }
                            if *checked {
                                canvas.icon(
                                    Glyph::Check,
                                    Rect::new(area.x + p(4), area.y, p(24), area.h),
                                    p(17),
                                    255,
                                );
                            }
                            canvas.text(
                                label,
                                Rect::new(area.x + p(32), area.y, area.w - p(41), area.h),
                                Role::Regular,
                                INK,
                                DT_LEFT,
                            );
                        }
                    }
                }
            }
            Content::Grid(editor) => {
                let (controls, button) = self.editor_controls();
                for (index, [minus, input, plus]) in controls.into_iter().enumerate() {
                    let label = if index == 0 {
                        "列数 (X)"
                    } else {
                        "行数 (Y)"
                    };
                    canvas.text(
                        label,
                        Rect::new(p(12), input.y, p(96), input.h),
                        Role::Regular,
                        INK,
                        DT_LEFT,
                    );
                    for (icon, area) in [(Glyph::Minus, minus), (Glyph::Plus, plus)] {
                        canvas.rounded(
                            area,
                            Some(if highlight(area) {
                                SELECTED_ROW
                            } else {
                                rgb(52, 44, 52)
                            }),
                            Some(BORDER),
                            9,
                        );
                        canvas.icon(icon, area, p(15), 255);
                    }
                    let active = editor.active == index;
                    canvas.rounded(
                        input,
                        Some(if active && editor.replace {
                            SELECTED_ROW
                        } else {
                            rgb(28, 25, 31)
                        }),
                        Some(if active { PEACH } else { BORDER }),
                        9,
                    );
                    canvas.text(&editor.fields[index], input, Role::Regular, INK, DT_CENTER);
                }
                let (hint, color) = if editor.show_error {
                    ("请输入 3 到 65535 的整数", PEACH)
                } else {
                    ("列数与行数最少为 3", SECONDARY)
                };
                canvas.text(
                    hint,
                    Rect::new(p(12), p(83), self.width - p(24), p(23)),
                    Role::Small,
                    color,
                    DT_LEFT,
                );
                canvas.rounded(
                    button,
                    Some(if highlight(button) {
                        PEACH
                    } else {
                        rgb(238, 166, 127)
                    }),
                    None,
                    10,
                );
                canvas.text("应用", button, Role::Regular, rgb(36, 25, 29), DT_CENTER);
            }
        }
    }

    fn motion(&mut self, x: i32, y: i32) {
        let picked =
            match &self.content {
                Content::Choices(entries) => entries
                    .iter()
                    .zip(self.choice_rows(entries))
                    .position(|(entry, area)| {
                        matches!(entry, Entry::Choice { .. }) && area.contains(x, y)
                    }),
                Content::Grid(_) => None,
            };
        if self.picked != picked || matches!(self.content, Content::Grid(_)) {
            self.picked = picked;
            self.hover = Some((x, y));
            self.redraw();
        }
    }

    fn press(&mut self, x: i32, y: i32) -> ResultOfInput {
        if !Rect::new(0, 0, self.width, self.height).contains(x, y) {
            return ResultOfInput::Dismiss;
        }
        let (controls, button) = self.editor_controls();
        match &mut self.content {
            Content::Grid(editor) => {
                for (index, [minus, field, plus]) in controls.into_iter().enumerate() {
                    if minus.contains(x, y) || plus.contains(x, y) {
                        editor.step(index, plus.contains(x, y));
                    }
                    if field.contains(x, y) {
                        editor.active = index;
                        editor.replace = true;
                    }
                }
                if button.contains(x, y) {
                    return Self::apply_grid(editor);
                }
            }
            Content::Choices(_) => {
                self.motion(x, y);
                return self.submit();
            }
        }
        ResultOfInput::Keep
    }

    fn apply_grid(editor: &mut GridEditor) -> ResultOfInput {
        if let Some(grid) = editor.size() {
            let packed = u32::from(grid.columns) | u32::from(grid.rows) << 16;
            return ResultOfInput::Submit(GRID_APPLIED, packed as LPARAM);
        }
        editor.show_error = true;
        ResultOfInput::Keep
    }

    fn submit(&self) -> ResultOfInput {
        if let Content::Choices(entries) = &self.content
            && let Some(index) = self.picked
            && let Entry::Choice { id, .. } = entries[index]
        {
            return ResultOfInput::Submit(id, 0);
        }
        ResultOfInput::Keep
    }

    fn key(&mut self, key: u16) -> ResultOfInput {
        if key == VK_ESCAPE {
            return ResultOfInput::Dismiss;
        }
        match &mut self.content {
            Content::Grid(editor) => match key {
                VK_RETURN => return Self::apply_grid(editor),
                VK_TAB => {
                    editor.active ^= 1;
                    editor.replace = true;
                }
                VK_UP | VK_DOWN => editor.step(editor.active, key == VK_UP),
                VK_A if unsafe { GetKeyState(VK_CONTROL as i32) } < 0 => editor.replace = true,
                VK_DELETE => {
                    editor.fields[editor.active].clear();
                    editor.replace = false;
                }
                _ => {}
            },
            Content::Choices(entries) => match key {
                VK_RETURN | VK_SPACE => return self.submit(),
                VK_UP | VK_DOWN | VK_HOME | VK_END => {
                    self.picked = next_choice(entries, self.picked, key);
                }
                _ => {}
            },
        }
        ResultOfInput::Keep
    }
}

fn next_choice(entries: &[Entry], selected: Option<usize>, key: u16) -> Option<usize> {
    let choices: Vec<_> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| matches!(entry, Entry::Choice { .. }).then_some(index))
        .collect();
    let count = choices.len();
    if count == 0 {
        return None;
    }
    let current = selected.and_then(|index| choices.iter().position(|&choice| choice == index));
    let index = match key {
        VK_HOME => 0,
        VK_END => count - 1,
        VK_UP => current.map_or(count - 1, |i| (i + count - 1) % count),
        _ => current.map_or(0, |i| (i + 1) % count),
    };
    Some(choices[index])
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_ERASEBKGND => return 1,
        WM_KILLFOCUS | WM_CANCELMODE | WM_CAPTURECHANGED | WM_CLOSE => {
            if is_open() {
                dismiss();
            }
            return 0;
        }
        _ => {}
    }
    let result = OPEN.with(|cell| {
        let Ok(mut state) = cell.try_borrow_mut() else {
            return None;
        };
        let menu = state.as_mut().filter(|menu| menu.window == window)?;
        let (x, y) = crate::point(l);
        match message {
            WM_PAINT => menu.paint(),
            WM_MOUSEMOVE => menu.motion(x, y),
            WM_LBUTTONDOWN => {
                let result = menu.press(x, y);
                menu.redraw();
                return Some(result);
            }
            WM_RBUTTONDOWN => return Some(ResultOfInput::Dismiss),
            WM_KEYDOWN => {
                let result = menu.key(w as u16);
                menu.redraw();
                return Some(result);
            }
            WM_CHAR => {
                if let Content::Grid(editor) = &mut menu.content
                    && let Some(character) = char::from_u32(w as u32)
                {
                    editor.input(character);
                    menu.redraw();
                }
            }
            _ => return None,
        }
        Some(ResultOfInput::Keep)
    });
    match result {
        Some(ResultOfInput::Keep) => 0,
        Some(ResultOfInput::Dismiss) => {
            finish(None, message == WM_KEYDOWN);
            0
        }
        Some(ResultOfInput::Submit(id, data)) => {
            finish(Some((id, data)), true);
            0
        }
        None => unsafe { DefWindowProcW(window, message, w, l) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_navigation_skips_dividers() {
        let entries = [
            Entry::choice(1, "a", false),
            Entry::Divider,
            Entry::choice(2, "b", false),
        ];
        assert_eq!(next_choice(&entries, Some(0), VK_DOWN), Some(2));
        assert_eq!(next_choice(&entries, Some(2), VK_DOWN), Some(0));
        assert_eq!(next_choice(&entries, None, VK_UP), Some(2));
    }

    #[test]
    fn grid_editor_validates_both_axes_independently() {
        let mut editor = GridEditor::new(GridSize::new(6, 6));
        editor.input('2');
        assert_eq!(editor.size(), None);
        editor.step(0, false);
        editor.active = 1;
        editor.input('1');
        editor.input('2');
        assert_eq!(editor.size(), Some(GridSize::new(3, 12)));
    }

    #[test]
    fn native_grid_popup_submits_independent_dimensions() -> io::Result<()> {
        let owner = unsafe {
            let instance = GetModuleHandleW(null());
            register(instance)?;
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
                instance,
                null(),
            )
        };
        assert!(!owner.is_null());
        let point = crate::native::cursor();
        show(
            owner,
            Rect::new(point.x, point.y, 0, 0),
            Placement::Start,
            Content::Grid(GridEditor::new(GridSize::new(6, 6))),
        );
        let window = OPEN
            .with(|state| state.borrow().as_ref().map(|menu| menu.window))
            .unwrap();
        assert_ne!(unsafe { IsWindowVisible(window) }, 0);
        unsafe {
            UpdateWindow(window);
            SendMessageW(window, WM_CHAR, '3' as usize, 0);
            SendMessageW(window, WM_KEYDOWN, usize::from(VK_TAB), 0);
            SendMessageW(window, WM_CHAR, '1' as usize, 0);
            SendMessageW(window, WM_CHAR, '2' as usize, 0);
            SendMessageW(window, WM_KEYDOWN, usize::from(VK_RETURN), 0);
        }
        let mut message = MSG::default();
        let posted = unsafe {
            let posted = PeekMessageW(&mut message, owner, SELECTED, SELECTED, PM_REMOVE);
            DestroyWindow(owner);
            posted
        };
        assert_ne!(posted, 0);
        assert_eq!(message.wParam, GRID_APPLIED);
        assert_eq!(message.lParam, 3 | 12 << 16);
        assert!(!is_open());
        Ok(())
    }
}
