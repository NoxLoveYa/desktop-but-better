//! `dbb --autostart on|off`: the HKCU `Run` value (docs/shell-design.md 3.5). The pure part (key, value name, command
//! line) is `crate::autostart`.

use crate::autostart::{run_value, RUN_KEY, VALUE_NAME};
use crate::{Error, Result};
use ::windows::core::PCWSTR;
use ::windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use ::windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
};
use std::ffi::c_void;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `on`: write the quoted path of the running `dbb.exe`. `off`: delete the value (absent is fine).
pub fn set(on: bool) -> Result<()> {
    let key = wide(RUN_KEY);
    let name = wide(VALUE_NAME);
    if on {
        let exe = std::env::current_exe()?;
        let value = wide(&run_value(&exe));
        // SAFETY: the buffers are NUL-terminated and outlive the call; `cbdata` counts bytes including the NUL.
        let r = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                PCWSTR(key.as_ptr()),
                PCWSTR(name.as_ptr()),
                REG_SZ.0,
                Some(value.as_ptr().cast::<c_void>()),
                (value.len() * 2) as u32,
            )
        };
        if r != ERROR_SUCCESS {
            return Err(Error::Os {
                code: r.0 as i32,
                op: "RegSetKeyValueW (Run)",
            });
        }
    } else {
        // SAFETY: the buffers are NUL-terminated and outlive the call.
        let r = unsafe {
            RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                PCWSTR(key.as_ptr()),
                PCWSTR(name.as_ptr()),
            )
        };
        if r != ERROR_SUCCESS && r != ERROR_FILE_NOT_FOUND {
            return Err(Error::Os {
                code: r.0 as i32,
                op: "RegDeleteKeyValueW (Run)",
            });
        }
    }
    Ok(())
}
