use crate::{font, layout::Rect, paint};
use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{EM_LIMITTEXT, EM_SETCUEBANNER, EM_SETSEL},
            Input::KeyboardAndMouse::*,
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

pub const PLACEHOLDER: &str = "搜索桌面项目";
const CONTROL_ID: i32 = 1;

pub struct SearchBox {
    pub hwnd: HWND,
    font: HFONT,
    dpi: u32,
}

impl SearchBox {
    pub fn new(parent: HWND) -> Option<Self> {
        unsafe {
            let hwnd = CreateWindowExW(
                0,
                w!("EDIT"),
                null(),
                WS_CHILD | ES_AUTOHSCROLL as u32,
                0,
                0,
                1,
                1,
                parent,
                CONTROL_ID as HMENU,
                GetModuleHandleW(null()),
                null(),
            );
            if hwnd.is_null() {
                return None;
            }
            if SetWindowSubclass(hwnd, Some(edit_proc), 1, parent as usize) == 0 {
                DestroyWindow(hwnd);
                return None;
            }
            SendMessageW(hwnd, EM_LIMITTEXT, 1024, 0);
            let hint = crate::wide(PLACEHOLDER);
            SendMessageW(hwnd, EM_SETCUEBANNER, 1, hint.as_ptr() as LPARAM);
            Some(Self {
                hwnd,
                font: null_mut(),
                dpi: 0,
            })
        }
    }

    pub fn place(&mut self, area: Option<Rect>, dpi: u32) {
        unsafe {
            let Some(area) = area else {
                ShowWindow(self.hwnd, SW_HIDE);
                return;
            };
            if self.dpi != dpi {
                let role = font::Role::Regular;
                let font = font::create(
                    crate::px(role.size(), dpi),
                    role.weight(),
                    CLEARTYPE_QUALITY,
                );
                if !font.is_null() {
                    SendMessageW(self.hwnd, WM_SETFONT, font as WPARAM, 0);
                    DeleteObject(self.font);
                    self.font = font;
                    self.dpi = dpi;
                }
            }
            SetWindowPos(
                self.hwnd,
                null_mut(),
                area.x,
                area.y,
                area.w,
                area.h,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
            );
        }
    }

    pub fn text(&self) -> String {
        unsafe {
            let mut text = vec![0; 1 + GetWindowTextLengthW(self.hwnd).max(0) as usize];
            let len = GetWindowTextW(self.hwnd, text.as_mut_ptr(), text.len() as i32);
            String::from_utf16_lossy(&text[..len.max(0) as usize])
        }
    }

    pub fn clear(&self) {
        unsafe { SetWindowTextW(self.hwnd, w!("")) };
    }

    pub fn focus(&self) {
        unsafe {
            SetFocus(self.hwnd);
            SendMessageW(self.hwnd, EM_SETSEL, 0, -1);
        }
    }
}

pub fn colors(parent: HWND, edit: HWND, dc: HDC) -> Option<LRESULT> {
    // The edit can repaint synchronously while the panel is changing focus.
    unsafe {
        if edit.is_null() || GetDlgItem(parent, CONTROL_ID) != edit {
            return None;
        }
        SetTextColor(dc, paint::INK);
        SetBkColor(dc, paint::SEARCH_FILL);
        SetDCBrushColor(dc, paint::SEARCH_FILL);
        Some(GetStockObject(DC_BRUSH) as LRESULT)
    }
}

impl Drop for SearchBox {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.font);
        }
    }
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    parent: usize,
) -> LRESULT {
    let key = wparam as u16;
    unsafe {
        match (message, key) {
            (WM_KEYDOWN, VK_ESCAPE) if GetWindowTextLengthW(hwnd) != 0 => {
                SetWindowTextW(hwnd, w!(""));
                return 0;
            }
            (WM_KEYDOWN, VK_ESCAPE | VK_TAB | VK_F5) => {
                SendMessageW(parent as HWND, message, wparam, lparam);
                return 0;
            }
            (WM_CHAR, 9 | 13 | 27) => return 0,
            _ => {}
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}
