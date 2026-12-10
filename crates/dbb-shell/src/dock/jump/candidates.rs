//! The AppIDs a jump list may belong to (`docs/dock-extras.md` 3.2). Pure; the worker takes the first one that has a
//! jump list file.

use dbb_win::jumplist::appid;
use windows::core::GUID;

/// What is known about the app the menu is for. Every field is read by the caller, none here.
#[derive(Clone, Copy, Debug, Default)]
#[allow(dead_code)] // first caller: JL3
pub struct Facts<'a> {
    /// File Explorer: its AppID is fixed.
    pub explorer: bool,
    /// `Pin.aumid`.
    pub pin_aumid: Option<&'a str>,
    /// The window's `PKEY_AppUserModel_ID`, for a running app.
    pub window_aumid: Option<&'a str>,
    /// The `.lnk`'s `PKEY_AppUserModel_ID`, for a shortcut pin.
    pub link_aumid: Option<&'a str>,
    /// The exe's full path.
    pub exe: Option<&'a str>,
    /// The Apps folder's parsing name of the entry whose target is the exe.
    pub apps_folder_name: Option<&'a str>,
}

/// The candidates, most likely first: the explicit AUMIDs, the implicit AppID of the exe, the Apps folder's parsing name,
/// the raw exe path. Empty strings and repeats (compared without case) are left out.
#[allow(dead_code)] // first caller: JL3
pub fn candidates(facts: &Facts, folders: &[(GUID, String)]) -> Vec<String> {
    if facts.explorer {
        return vec![appid::EXPLORER.to_string()];
    }
    let exe = facts.exe.map(str::trim).filter(|e| !e.is_empty());
    let implicit = exe.and_then(|e| appid::implicit(e, folders));
    let all = [
        facts.pin_aumid,
        facts.window_aumid,
        facts.link_aumid,
        implicit.as_deref(),
        facts.apps_folder_name,
        exe,
    ];
    let mut out: Vec<String> = Vec::new();
    for id in all
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(id)) {
            out.push(id.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests;
