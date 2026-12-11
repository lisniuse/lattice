use crate::catalog::wide;
use std::{cell::RefCell, path::Path};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        UI::{
            Shell::{
                BHID_SFUIObject, CMF_NORMAL, CMIC_MASK_PTINVOKE, CMINVOKECOMMANDINFOEX,
                IContextMenu, IContextMenu2, IContextMenu3, IShellItem, SEE_MASK_UNICODE,
                SHCreateItemFromParsingName,
            },
            WindowsAndMessaging::{
                CreatePopupMenu, DestroyMenu, EndMenu, HMENU, SW_SHOWNORMAL, SetForegroundWindow,
                TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx, WM_DRAWITEM, WM_INITMENUPOPUP,
                WM_MEASUREITEM, WM_MENUCHAR,
            },
        },
    },
    core::{Interface, PCSTR, PCWSTR, Result},
};

const FIRST_COMMAND: u32 = 1;
const LAST_COMMAND: u32 = 0x7fff;

enum MenuMessages {
    WithResult(IContextMenu3),
    Basic(IContextMenu2),
    None,
}

thread_local! {
    static ACTIVE: RefCell<Option<MenuMessages>> = const { RefCell::new(None) };
}

struct Popup(HMENU);

impl Drop for Popup {
    fn drop(&mut self) {
        let _ = unsafe { DestroyMenu(self.0) };
    }
}

pub fn is_open() -> bool {
    ACTIVE.with(|active| active.borrow().is_some())
}

pub fn dismiss() {
    if is_open() {
        let _ = unsafe { EndMenu() };
    }
}

pub fn handle_message(message: u32, w: usize, l: isize) -> Option<isize> {
    if !matches!(
        message,
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
    ) {
        return None;
    }
    // Reentrant Shell callbacks may send more messages to the owner.
    let handler = ACTIVE.with(|active| match active.borrow().as_ref() {
        Some(MenuMessages::WithResult(handler)) => Some(MenuMessages::WithResult(handler.clone())),
        Some(MenuMessages::Basic(handler)) => Some(MenuMessages::Basic(handler.clone())),
        _ => None,
    })?;
    unsafe {
        match handler {
            MenuMessages::WithResult(handler) => {
                let mut result = LRESULT(0);
                handler
                    .HandleMenuMsg2(message, WPARAM(w), LPARAM(l), Some(&mut result))
                    .ok()?;
                Some(result.0)
            }
            MenuMessages::Basic(handler) if message != WM_MENUCHAR => {
                handler.HandleMenuMsg(message, WPARAM(w), LPARAM(l)).ok()?;
                Some(0)
            }
            _ => None,
        }
    }
}

fn item_menu(path: &Path) -> Result<(IContextMenu, Popup)> {
    let path = wide(path);
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None)?;
        let context: IContextMenu = item.BindToHandler(None, &BHID_SFUIObject)?;
        let popup = Popup(CreatePopupMenu()?);
        context
            .QueryContextMenu(popup.0, 0, FIRST_COMMAND, LAST_COMMAND, CMF_NORMAL)
            .ok()?;
        Ok((context, popup))
    }
}

pub fn show(
    owner: windows_sys::Win32::Foundation::HWND,
    point: windows_sys::Win32::Foundation::POINT,
    path: &Path,
) -> Result<()> {
    let owner = HWND(owner);
    let (context, popup) = item_menu(path)?;
    let handler = if let Ok(handler) = context.cast::<IContextMenu3>() {
        MenuMessages::WithResult(handler)
    } else if let Ok(handler) = context.cast::<IContextMenu2>() {
        MenuMessages::Basic(handler)
    } else {
        MenuMessages::None
    };
    ACTIVE.with(|active| active.replace(Some(handler)));
    let command = unsafe {
        let _ = SetForegroundWindow(owner);
        TrackPopupMenuEx(
            popup.0,
            (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
            point.x,
            point.y,
            owner,
            None,
        )
        .0 as u32
    };
    ACTIVE.with(|active| active.replace(None));
    let _ = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(owner.0, 0, 0, 0) };

    if (FIRST_COMMAND..=LAST_COMMAND).contains(&command) {
        let verb = (command - FIRST_COMMAND) as usize;
        let directory = path.parent().map(wide);
        let info = CMINVOKECOMMANDINFOEX {
            cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE,
            hwnd: owner,
            lpVerb: PCSTR(verb as *const u8),
            lpVerbW: PCWSTR(verb as *const u16),
            lpDirectoryW: directory
                .as_ref()
                .map_or(PCWSTR::null(), |value| PCWSTR(value.as_ptr())),
            nShow: SW_SHOWNORMAL.0,
            ptInvoke: POINT {
                x: point.x,
                y: point.y,
            },
            ..Default::default()
        };
        unsafe { context.InvokeCommand((&raw const info).cast())? };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        UI::WindowsAndMessaging::GetMenuItemCount,
    };

    #[test]
    fn shell_populates_native_menus_for_a_file_and_folder() {
        let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let file = std::env::current_exe().unwrap();
        for path in [file.as_path(), file.parent().unwrap()] {
            let (_context, popup) = item_menu(path).unwrap();
            assert!(unsafe { GetMenuItemCount(Some(popup.0)) } > 0);
        }
        if initialized {
            unsafe { CoUninitialize() };
        }
    }
}
