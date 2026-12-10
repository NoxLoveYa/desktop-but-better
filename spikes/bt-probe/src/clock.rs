//! Timestamps: every printed line starts with the local time and milliseconds.

use windows::Win32::System::SystemInformation::GetLocalTime;

pub fn stamp() -> String {
    // SAFETY: plain call without arguments.
    let t = unsafe { GetLocalTime() };
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

/// `println!` with a timestamp in front.
macro_rules! say {
    ($($arg:tt)*) => {
        println!("[{}] {}", $crate::clock::stamp(), format!($($arg)*))
    };
}
