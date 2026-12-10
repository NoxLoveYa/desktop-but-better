//! `layout-probe switch --after 3 post|tsf <index>`: waits, applies entry `<index>` of the printed list to the
//! app the owner clicked meanwhile, and prints the layout read 60 ms, 250 ms and 1 s later (K4, K5, K6).

use std::time::Instant;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Input::KeyboardAndMouse::HKL;
use windows::Win32::UI::TextServices::{
    CLSID_TF_InputProcessorProfiles, ITfInputProcessorProfileMgr,
    TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE, TF_IPPMF_FORSESSION,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_INPUTLANGCHANGEREQUEST};

use crate::list::{self, Entry};
use crate::{names, pump, read};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Method {
    /// Method A (docs 4.5): `WM_INPUTLANGCHANGEREQUEST` to the focus window.
    Post,
    /// Method B (docs 4.5): `ITfInputProcessorProfileMgr::ActivateProfile` for the session.
    Tsf,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Args {
    pub after: u64,
    pub method: Method,
    pub index: usize,
}

const USAGE: &str = "usage: layout-probe switch [--after <secs>] post|tsf <index>";

pub fn parse(args: &[String]) -> Result<Args, String> {
    let mut after = 3;
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--after" {
            let v = it.next().ok_or(USAGE)?;
            after = v
                .parse()
                .map_err(|_| format!("--after needs seconds, got {v:?}"))?;
        } else {
            rest.push(a.as_str());
        }
    }
    let [method, index] = rest[..] else {
        return Err(USAGE.into());
    };
    let method = match method {
        "post" => Method::Post,
        "tsf" => Method::Tsf,
        other => return Err(format!("unknown method {other:?}; {USAGE}")),
    };
    let index = index
        .parse()
        .map_err(|_| format!("index must be a number, got {index:?}"))?;
    Ok(Args {
        after,
        method,
        index,
    })
}

/// The handle to post: the entry's own, else its substitute, else the first listed handle of its language.
fn hkl_for(e: &Entry) -> Option<usize> {
    [e.hkl, e.subst].into_iter().find(|&h| h != 0).or_else(|| {
        list::fallback()
            .into_iter()
            .find(|&h| (h & 0xFFFF) as u16 == e.langid)
    })
}

fn apply_post(fg: HWND, e: &Entry) -> Result<String, String> {
    let hkl = hkl_for(e).ok_or("entry has no handle to post")?;
    let focus = read::focus_of_thread(read::thread_of(fg));
    let target = if focus.0.is_null() { fg } else { focus };
    // SAFETY: a plain post; a failure is reported, never fatal.
    unsafe {
        PostMessageW(
            Some(target),
            WM_INPUTLANGCHANGEREQUEST,
            WPARAM(0),
            LPARAM(hkl as isize),
        )
    }
    .map_err(|e| format!("PostMessageW: {e}"))?;
    Ok(format!(
        "posted WM_INPUTLANGCHANGEREQUEST hkl {hkl:#010x} to {:#x}",
        target.0 as isize
    ))
}

fn apply_tsf(e: &Entry) -> Result<String, String> {
    // SAFETY: COM calls on an initialised STA thread; the GUID pointers outlive the call.
    unsafe {
        let mgr: ITfInputProcessorProfileMgr =
            CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("CoCreateInstance: {e}"))?;
        let flags = TF_IPPMF_FORSESSION | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE;
        mgr.ActivateProfile(
            e.kind,
            e.langid,
            &e.clsid,
            &e.profile,
            HKL(e.hkl as *mut _),
            flags,
        )
        .map_err(|e| format!("ActivateProfile: {e}"))?;
    }
    Ok(format!(
        "ActivateProfile returned S_OK (kind {}, flags FORSESSION|DONTCARECURRENTINPUTLANGUAGE)",
        e.kind
    ))
}

pub fn run(a: Args) -> Result<(), String> {
    list::init_sta()?;
    let entries = list::enumerate()?;
    let entry = entries.get(a.index).ok_or_else(|| {
        format!(
            "no entry #{}: the list has {} entries (see `layout-probe list`)",
            a.index,
            entries.len()
        )
    })?;
    say!(
        "plan: {:?} to entry #{} ({} {}); input mode {:?} (Some(true) = per window)",
        a.method,
        a.index,
        list::short(entry),
        names::language_display(entry.langid),
        read::per_window_mode()
    );
    say!(
        "click the target app now: applying in {} s to whatever is in front",
        a.after
    );
    pump::pump_for(a.after * 1000);
    let fg = read::foreground();
    if let Some(r) = read::read(fg) {
        say!("before: {}", read::describe(&r, &entries));
    }
    let t0 = Instant::now();
    let applied = match a.method {
        Method::Post => apply_post(fg, entry),
        Method::Tsf => apply_tsf(entry),
    };
    match &applied {
        Ok(s) => say!("applied: {s} ({} us)", t0.elapsed().as_micros()),
        Err(e) => say!("apply FAILED: {e}"),
    }
    for ms in [60u64, 250, 1000] {
        let left = ms.saturating_sub(t0.elapsed().as_millis() as u64);
        pump::pump_for(left);
        // Same target as before, and also whatever is in front now (they differ if the switch moved focus).
        match read::read(fg) {
            Some(r) => say!("+{ms} ms: {}", read::describe(&r, &entries)),
            None => say!("+{ms} ms: target window gone"),
        }
    }
    applied.map(|_| ())
}

#[cfg(test)]
mod tests;
