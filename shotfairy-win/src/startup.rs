//! `WindowsStartupService`: the `ShotFairy` value under `HKCU\...\CurrentVersion\Run`.

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE,
    KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
};

use crate::instance::wide;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "ShotFairy";
const LEGACY_VALUE_NAME: &str = "SnapBrief";

fn launch_command() -> std::io::Result<String> {
    let exe = std::env::current_exe()?;
    Ok(format!("\"{}\"", std::path::absolute(exe)?.display()))
}

fn read_value(name: &str) -> Option<String> {
    let key = wide(RUN_KEY);
    let value = wide(name);
    let mut size = 0u32;
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), &mut size)
            != ERROR_SUCCESS
        {
            return None;
        }
        let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
        if RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        ) != ERROR_SUCCESS
        {
            return None;
        }
        let end = buffer.iter().position(|&unit| unit == 0).unwrap_or(buffer.len());
        Some(String::from_utf16_lossy(&buffer[..end]))
    }
}

fn write_value(name: &str, data: &str) -> std::io::Result<()> {
    let key_name = wide(RUN_KEY);
    let value = wide(name);
    let data = wide(data);
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            key_name.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut key,
            std::ptr::null_mut(),
        );
        if status != ERROR_SUCCESS {
            return Err(std::io::Error::other("Не удалось открыть настройки автозапуска Windows."));
        }
        let status = RegSetValueExW(key, value.as_ptr(), 0, REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32);
        RegCloseKey(key);
        if status != ERROR_SUCCESS {
            return Err(std::io::Error::from_raw_os_error(status as i32));
        }
    }
    Ok(())
}

fn delete_value(name: &str) {
    let key_name = wide(RUN_KEY);
    let value = wide(name);
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, key_name.as_ptr(), 0, KEY_SET_VALUE | KEY_QUERY_VALUE, &mut key) == ERROR_SUCCESS {
            RegDeleteValueW(key, value.as_ptr());
            RegCloseKey(key);
        }
    }
}

fn is_launch_command(value: Option<&str>) -> bool {
    match (value, launch_command()) {
        (Some(value), Ok(command)) => value.eq_ignore_ascii_case(&command),
        _ => false,
    }
}

pub fn is_enabled() -> bool {
    is_launch_command(read_value(VALUE_NAME).as_deref())
}

pub fn set_enabled(enabled: bool) -> std::io::Result<()> {
    if enabled {
        write_value(VALUE_NAME, &launch_command()?)
    } else {
        if is_launch_command(read_value(VALUE_NAME).as_deref()) {
            delete_value(VALUE_NAME);
        }
        Ok(())
    }
}

/// `CarryOverLegacyValue`: the SnapBrief value becomes the ShotFairy one.
pub fn carry_over_legacy_value() {
    if read_value(LEGACY_VALUE_NAME).is_some_and(|value| !value.trim().is_empty()) {
        delete_value(LEGACY_VALUE_NAME);
        if read_value(VALUE_NAME).is_none() {
            if let Ok(command) = launch_command() {
                let _ = write_value(VALUE_NAME, &command);
            }
        }
    }
}

/// `RewritePathIfStale`: an enabled autostart follows the executable when it moves.
pub fn rewrite_path_if_stale() {
    if let (Some(value), Ok(command)) = (read_value(VALUE_NAME), launch_command()) {
        if !value.eq_ignore_ascii_case(&command) {
            let _ = write_value(VALUE_NAME, &command);
        }
    }
}
