use crate::catalog::wide;
use std::{env, ffi::OsString, io, path::Path, ptr::null_mut};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::*,
    },
    core::{PCWSTR, w},
};

pub const ARG: &str = "--startup";
const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE: PCWSTR = w!("DesktopGridPanel");

pub fn enabled() -> bool {
    registered(RUN_KEY)
}

pub fn set_enabled(enabled: bool) -> io::Result<()> {
    if enabled {
        let command = command_for(&env::current_exe()?)?;
        write_entry(RUN_KEY, &command)
    } else {
        remove_entry(RUN_KEY)
    }
}

pub fn migrate_executable() -> io::Result<()> {
    if !enabled() {
        return Ok(());
    }
    let exe = env::current_exe()?;
    let previous = command_for(&exe.with_file_name("DesktopGridPanel.exe"))?;
    let mut stored = [0_u16; 261];
    let mut bytes = size_of_val(&stored) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE,
            RRF_RT_REG_SZ,
            null_mut(),
            stored.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status == ERROR_SUCCESS
        && bytes as usize == size_of_val(previous.as_slice())
        && stored.starts_with(&previous)
    {
        write_entry(RUN_KEY, &command_for(&exe)?)?;
    }
    Ok(())
}

fn registered(key: PCWSTR) -> bool {
    let mut bytes = 0;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            VALUE,
            RRF_RT_REG_SZ,
            null_mut(),
            null_mut(),
            &mut bytes,
        )
    };
    status == ERROR_SUCCESS && bytes > size_of::<u16>() as u32
}

fn command_for(exe: &Path) -> io::Result<Vec<u16>> {
    let mut command = OsString::from("\"");
    command.push(exe);
    command.push("\" ");
    command.push(ARG);
    let command = wide(command);
    if command.len() > 261 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "程序路径太长，无法写入 Windows 启动项",
        ));
    }
    Ok(command)
}

fn write_entry(key: PCWSTR, command: &[u16]) -> io::Result<()> {
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key,
            VALUE,
            REG_SZ,
            command.as_ptr().cast(),
            size_of_val(command) as u32,
        )
    };
    registry_result(status)
}

fn remove_entry(key: PCWSTR) -> io::Result<()> {
    let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key, VALUE) };
    match status {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(()),
        status => registry_result(status),
    }
}

fn registry_result(status: u32) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null;

    #[test]
    fn startup_command_quotes_paths_with_spaces_and_preserves_unicode() -> io::Result<()> {
        let executable = r"C:\My Apps\桌面宫格\Lattice.exe";
        let command = command_for(Path::new(executable))?;
        assert_eq!(command, wide(format!("\"{executable}\" --startup")));
        Ok(())
    }

    #[test]
    fn can_enable_and_remove_a_registry_entry() -> io::Result<()> {
        let key = wide(format!(
            r"Software\DesktopGridPanelTest-{}",
            std::process::id()
        ));
        let mut handle = null_mut();
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                0,
                null(),
                REG_OPTION_VOLATILE,
                KEY_SET_VALUE,
                null(),
                &mut handle,
                null_mut(),
            )
        };
        registry_result(status)?;
        unsafe { RegCloseKey(handle) };
        let result = (|| {
            assert!(!registered(key.as_ptr()));
            write_entry(
                key.as_ptr(),
                &command_for(Path::new(r"C:\Desk\Lattice.exe"))?,
            )?;
            assert!(registered(key.as_ptr()));
            remove_entry(key.as_ptr())?;
            assert!(!registered(key.as_ptr()));
            remove_entry(key.as_ptr())
        })();
        let cleanup = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, key.as_ptr()) };
        result.and_then(|_| registry_result(cleanup))
    }
}
