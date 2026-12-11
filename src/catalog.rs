use std::{
    collections::HashMap,
    ffi::{OsStr, OsString, c_void},
    fs, io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    process::Command,
    ptr::null_mut,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, SystemTime},
};
use windows_sys::{
    Win32::{
        Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
        Storage::FileSystem::*,
        System::{Com::*, Threading::WaitForSingleObject},
        UI::{
            Controls::{HIMAGELIST, ILD_TRANSPARENT, ImageList_GetIcon},
            Shell::*,
            WindowsAndMessaging::{DestroyIcon, HICON, PostMessageW, SW_SHOWNORMAL},
        },
    },
    core::{GUID, PCWSTR},
};

pub fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain([0]).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Folder,
    Shortcut,
    File,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub kind: Kind,
    pub extension: String,
    pub modified: Option<SystemTime>,
}

impl Entry {
    pub fn label(&self) -> &str {
        match self.kind {
            Kind::Folder => "文件夹",
            Kind::Shortcut => "快捷方式",
            Kind::File if self.extension.is_empty() => "文件",
            Kind::File => &self.extension,
        }
    }
}

// A shell icon handle has no window-thread affinity and is destroyed once.
pub struct Icon(usize);
impl Icon {
    pub fn new(handle: HICON) -> Option<Self> {
        (!handle.is_null()).then_some(Self(handle as usize))
    }
    pub fn handle(&self) -> HICON {
        self.0 as HICON
    }
}
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe { DestroyIcon(self.handle()) };
    }
}

#[derive(Clone)]
pub struct Item {
    pub entry: Entry,
    pub icons: IconSizes,
    pub icons_without_arrow: IconSizes,
}

#[derive(Clone, Default)]
pub struct IconSizes {
    normal: Option<Arc<Icon>>,
    large: Option<Arc<Icon>>,
}

impl Item {
    pub fn icon(&self, large: bool, show_arrow: bool) -> Option<&Icon> {
        let icons = if self.entry.kind == Kind::Shortcut && !show_arrow {
            &self.icons_without_arrow
        } else {
            &self.icons
        };
        if large {
            icons.large.as_deref().or(icons.normal.as_deref())
        } else {
            icons.normal.as_deref().or(icons.large.as_deref())
        }
    }
}

pub struct Snapshot {
    pub items: Vec<Item>,
    pub unavailable: bool,
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    let mut text = null_mut();
    unsafe {
        let result = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY as u32, null_mut(), &mut text);
        let path = (result >= 0 && !text.is_null()).then(|| {
            let len = (0..).find(|&index| *text.add(index) == 0).unwrap();
            PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(text, len)))
        });
        CoTaskMemFree(text.cast());
        path
    }
}

fn desktop_path() -> Option<PathBuf> {
    known_folder(&FOLDERID_Desktop)
}

pub fn open_desktop() -> io::Result<()> {
    let desktop = desktop_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Desktop known folder"))?;
    let windows = known_folder(&FOLDERID_Windows)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Windows known folder"))?;
    Command::new(windows.join("explorer.exe"))
        .arg(desktop)
        .spawn()?;
    Ok(())
}

fn shell_desktops() -> Vec<PathBuf> {
    let mut roots: Vec<_> = [desktop_path(), known_folder(&FOLDERID_PublicDesktop)]
        .into_iter()
        .flatten()
        .collect();
    roots.dedup_by(|left, right| {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    });
    roots
}

pub fn read_entries(roots: &[PathBuf]) -> (Vec<Entry>, bool) {
    let mut entries = Vec::new();
    let mut unavailable = roots.is_empty();
    for root in roots {
        let Ok(dir) = fs::read_dir(root) else {
            unavailable = true;
            continue;
        };
        for file in dir {
            let Ok(file) = file else {
                unavailable = true;
                continue;
            };
            let path = file.path();
            let metadata = file.metadata().ok();
            let extension = path
                .extension()
                .map(|ext| ext.to_string_lossy().to_uppercase())
                .unwrap_or_default();
            let is_dir = metadata.as_ref().is_some_and(|data| data.is_dir())
                || file
                    .file_type()
                    .is_ok_and(|kind| kind.is_symlink() && path.is_dir());
            let kind = if is_dir {
                Kind::Folder
            } else if matches!(extension.as_str(), "LNK" | "URL" | "WEBSITE" | "APPREF-MS") {
                Kind::Shortcut
            } else {
                Kind::File
            };
            let name = if kind == Kind::Shortcut {
                path.file_stem()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            } else {
                file.file_name().to_string_lossy().into_owned()
            };
            entries.push(Entry {
                path,
                name,
                kind,
                extension,
                modified: metadata.and_then(|data| data.modified().ok()),
            });
        }
    }
    entries.sort_unstable_by(|left, right| left.path.cmp(&right.path));
    (entries, unavailable)
}

struct ShellImageList(*mut c_void);

impl ShellImageList {
    fn extra_large() -> Option<Self> {
        const IID_IIMAGE_LIST: GUID = GUID::from_u128(0x46eb5926_582e_4017_9fdf_e8998daa0950);
        let mut list = null_mut();
        let result = unsafe { SHGetImageList(SHIL_EXTRALARGE as i32, &IID_IIMAGE_LIST, &mut list) };
        if result < 0 || list.is_null() {
            return None;
        }
        Some(Self(list))
    }
}

impl Drop for ShellImageList {
    fn drop(&mut self) {
        #[repr(C)]
        struct UnknownVtable {
            query_interface:
                unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
            add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
            release: unsafe extern "system" fn(*mut c_void) -> u32,
        }
        // SHGetImageList returns an IImageList reference whose vtable starts with IUnknown.
        unsafe {
            let vtable = *self.0.cast::<*const UnknownVtable>();
            ((*vtable).release)(self.0);
        }
    }
}

fn image_list_icon(list: HIMAGELIST, index: i32, overlay: u32) -> Option<Arc<Icon>> {
    Icon::new(unsafe { ImageList_GetIcon(list, index, ILD_TRANSPARENT | (overlay << 8)) })
        .map(Arc::new)
}

fn shell_icons(entry: Entry, extra_large: Option<&ShellImageList>) -> Item {
    let mut info = SHFILEINFOW::default();
    let path = wide(&entry.path);
    let mut flags = SHGFI_ICON | SHGFI_LARGEICON;
    if extra_large.is_some() || entry.kind == Kind::Shortcut {
        flags |= SHGFI_SYSICONINDEX | SHGFI_ADDOVERLAYS | SHGFI_OVERLAYINDEX;
        if entry.kind == Kind::Shortcut {
            flags |= SHGFI_LINKOVERLAY;
        }
    }
    let result = unsafe {
        SHGetFileInfoW(
            path.as_ptr(),
            0,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            flags,
        )
    };
    let normal = Icon::new(info.hIcon).map(Arc::new);
    let mut item = Item {
        entry,
        icons: IconSizes {
            normal,
            large: None,
        },
        icons_without_arrow: IconSizes::default(),
    };
    if result != 0 {
        let packed = info.iIcon as u32;
        let index = (packed & 0x00ff_ffff) as i32;
        let overlay = packed >> 24;
        item.icons.large =
            extra_large.and_then(|list| image_list_icon(list.0 as HIMAGELIST, index, overlay));
        if item.entry.kind == Kind::Shortcut {
            item.icons_without_arrow = IconSizes {
                normal: image_list_icon(result as HIMAGELIST, index, 0),
                large: extra_large.and_then(|list| image_list_icon(list.0 as HIMAGELIST, index, 0)),
            };
        }
    }
    item
}

pub fn launch(path: PathBuf) -> io::Result<mpsc::Receiver<bool>> {
    let (result, completion) = mpsc::channel();
    thread::Builder::new()
        .name("desktop-item-launch".into())
        .spawn(move || {
            let initialized =
                unsafe { CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32) } >= 0;
            let path = wide(&path);
            let mut info = SHELLEXECUTEINFOW {
                cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC | SEE_MASK_FLAG_LOG_USAGE,
                lpFile: path.as_ptr() as PCWSTR,
                nShow: SW_SHOWNORMAL,
                ..Default::default()
            };
            let opened = unsafe { ShellExecuteExW(&mut info) != 0 };
            let _ = result.send(opened);
            if initialized {
                unsafe { CoUninitialize() };
            }
        })?;
    Ok(completion)
}

struct Watch(HANDLE);
impl Watch {
    fn new(path: &Path) -> Option<Self> {
        let handle = unsafe {
            FindFirstChangeNotificationW(
                wide(path).as_ptr(),
                0,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_LAST_WRITE
                    | FILE_NOTIFY_CHANGE_ATTRIBUTES,
            )
        };
        (handle != INVALID_HANDLE_VALUE).then_some(Self(handle))
    }
    fn changed(&self) -> bool {
        if unsafe { WaitForSingleObject(self.0, 0) } != WAIT_OBJECT_0 {
            return false;
        }
        unsafe { FindNextChangeNotification(self.0) };
        true
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe { FindCloseChangeNotification(self.0) };
    }
}

pub fn worker(owner: HWND, message: u32) -> (mpsc::Sender<()>, mpsc::Receiver<Snapshot>) {
    let handle = owner as usize;
    let (refresh, signal) = mpsc::channel();
    let (results, snapshots) = mpsc::channel();
    thread::spawn(move || {
        let initialized =
            unsafe { CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32) } >= 0;
        let extra_large = ShellImageList::extra_large();
        let mut roots = shell_desktops();
        let mut watchers: Vec<_> = roots.iter().filter_map(|path| Watch::new(path)).collect();
        let mut items: Vec<Item> = Vec::new();
        let mut previous_error = None;
        loop {
            let (entries, unavailable) = read_entries(&roots);
            if previous_error != Some(unavailable)
                || !items.iter().map(|item| &item.entry).eq(entries.iter())
            {
                let mut old: HashMap<_, _> = items
                    .drain(..)
                    .map(|item| (item.entry.path.clone(), item))
                    .collect();
                items = entries
                    .into_iter()
                    .map(|entry| {
                        if let Some(item) =
                            old.remove(&entry.path).filter(|item| item.entry == entry)
                        {
                            return item;
                        }
                        shell_icons(entry, extra_large.as_ref())
                    })
                    .collect();
                previous_error = Some(unavailable);
                if results
                    .send(Snapshot {
                        items: items.clone(),
                        unavailable,
                    })
                    .is_err()
                {
                    break;
                }
                unsafe { PostMessageW(handle as HWND, message, 0, 0) };
            }
            let mut disconnected = false;
            loop {
                match signal.recv_timeout(Duration::from_millis(400)) {
                    Ok(()) => {
                        while signal.try_recv().is_ok() {}
                        let next = shell_desktops();
                        if next != roots || watchers.len() != roots.len() {
                            roots = next;
                            watchers = roots.iter().filter_map(|path| Watch::new(path)).collect();
                        }
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        let mut changed = false;
                        for watcher in &watchers {
                            changed |= watcher.changed();
                        }
                        if changed || watchers.len() != roots.len() {
                            break;
                        }
                    }
                }
            }
            if disconnected {
                break;
            }
        }
        drop(extra_large);
        if initialized {
            unsafe { CoUninitialize() };
        }
    });
    (refresh, snapshots)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::{
        Graphics::Gdi::{BITMAP, DeleteObject, GetObjectW},
        UI::WindowsAndMessaging::{GetIconInfo, ICONINFO},
    };

    fn icon_width(icon: &Icon) -> i32 {
        let mut info = ICONINFO::default();
        let mut bitmap = BITMAP::default();
        unsafe {
            assert_ne!(GetIconInfo(icon.handle(), &mut info), 0);
            let image = if info.hbmColor.is_null() {
                info.hbmMask
            } else {
                info.hbmColor
            };
            let size = GetObjectW(image, size_of::<BITMAP>() as i32, (&raw mut bitmap).cast());
            DeleteObject(info.hbmColor);
            DeleteObject(info.hbmMask);
            assert_ne!(size, 0);
        }
        bitmap.bmWidth
    }

    #[test]
    fn shell_provides_extra_large_icons_for_rounded_tiles() {
        let initialized =
            unsafe { CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32) } >= 0;
        let list = ShellImageList::extra_large().unwrap();
        let entry = Entry {
            path: std::env::current_exe().unwrap(),
            name: "DesktopGridPanel".into(),
            kind: Kind::File,
            extension: "EXE".into(),
            modified: None,
        };
        let item = shell_icons(entry, Some(&list));
        let normal = icon_width(item.icons.normal.as_deref().unwrap());
        let large = icon_width(item.icons.large.as_deref().unwrap());
        assert!(
            large >= 48 && large >= normal,
            "normal {normal}px, extra-large {large}px"
        );
        println!("Shell icons: {normal}px regular, {large}px extra-large");
        drop(list);
        if initialized {
            unsafe { CoUninitialize() };
        }
    }
}
