//! The TSF profile list, the `GetKeyboardLayoutList` fallback, their names and timing
//! (docs/status-items-extra.md 4.4, check K7).

use std::time::Instant;

use windows::core::GUID;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayoutList, HKL};
use windows::Win32::UI::TextServices::{
    CLSID_TF_InputProcessorProfiles, ITfInputProcessorProfileMgr, ITfInputProcessorProfiles,
    TF_INPUTPROCESSORPROFILE, TF_IPP_FLAG_ENABLED, TF_IPP_FLAG_SUBSTITUTEDBYINPUTPROCESSOR,
    TF_PROFILETYPE_INPUTPROCESSOR, TF_PROFILETYPE_KEYBOARDLAYOUT,
};

use crate::names;

/// One kept profile. `flags` is `TF_INPUTPROCESSORPROFILE::dwFlags`.
#[derive(Clone)]
pub struct Entry {
    pub kind: u32,
    pub langid: u16,
    pub clsid: GUID,
    pub profile: GUID,
    /// `catid`: the category of a TIP (the keyboard category is `GUID_TFCAT_TIP_KEYBOARD`).
    pub catid: GUID,
    pub caps: u32,
    pub hkl: usize,
    pub subst: usize,
    pub flags: u32,
}

impl Entry {
    pub fn kept(&self) -> bool {
        self.flags & TF_IPP_FLAG_ENABLED != 0
            && self.flags & TF_IPP_FLAG_SUBSTITUTEDBYINPUTPROCESSOR == 0
    }

    pub fn is_tip(&self) -> bool {
        self.kind == TF_PROFILETYPE_INPUTPROCESSOR
    }
}

pub fn init_sta() -> Result<(), String> {
    // SAFETY: first COM call of this thread; a repeat call with the same model returns S_FALSE, which `ok` accepts.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(|e| format!("CoInitializeEx: {e}"))
}

/// Every profile TSF returns, kept or not, in TSF's order.
pub fn enumerate_all() -> Result<Vec<Entry>, String> {
    // SAFETY: COM calls on an initialised thread; the out structure outlives each `Next`.
    unsafe {
        let mgr: ITfInputProcessorProfileMgr =
            CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("CoCreateInstance(TF_InputProcessorProfiles): {e}"))?;
        let en = mgr
            .EnumProfiles(0)
            .map_err(|e| format!("EnumProfiles: {e}"))?;
        let mut out = Vec::new();
        loop {
            let mut p = TF_INPUTPROCESSORPROFILE::default();
            let mut fetched = 0u32;
            if en.Next(std::slice::from_mut(&mut p), &mut fetched).is_err() || fetched == 0 {
                break;
            }
            out.push(Entry {
                kind: p.dwProfileType,
                langid: p.langid,
                clsid: p.clsid,
                profile: p.guidProfile,
                catid: p.catid,
                caps: p.dwCaps,
                hkl: p.hkl.0 as usize,
                subst: p.hklSubstitute.0 as usize,
                flags: p.dwFlags,
            });
        }
        Ok(out)
    }
}

/// The entries the bar would use (docs 4.4: enabled, not substituted by an input processor).
pub fn enumerate() -> Result<Vec<Entry>, String> {
    Ok(enumerate_all()?.into_iter().filter(Entry::kept).collect())
}

pub fn fallback() -> Vec<usize> {
    // SAFETY: the first call asks for the count, the second fills a slice of that size.
    unsafe {
        let n = GetKeyboardLayoutList(None);
        if n <= 0 {
            return Vec::new();
        }
        let mut v = vec![HKL::default(); n as usize];
        let got = GetKeyboardLayoutList(Some(&mut v)).max(0) as usize;
        v.truncate(got);
        v.into_iter().map(|h| h.0 as usize).collect()
    }
}

/// The TIP's description ("Microsoft IME"), or an empty string.
pub fn tip_description(e: &Entry) -> String {
    // SAFETY: COM calls on an initialised thread; the GUID pointers outlive the call.
    unsafe {
        let Ok(p) = CoCreateInstance::<_, ITfInputProcessorProfiles>(
            &CLSID_TF_InputProcessorProfiles,
            None,
            CLSCTX_INPROC_SERVER,
        ) else {
            return String::new();
        };
        match p.GetLanguageProfileDescription(&e.clsid, e.langid, &e.profile) {
            Ok(b) => names::clean(&b.to_string()),
            Err(_) => String::new(),
        }
    }
}

fn kind_text(e: &Entry) -> &'static str {
    match e.kind {
        TF_PROFILETYPE_KEYBOARDLAYOUT => "layout",
        TF_PROFILETYPE_INPUTPROCESSOR => "tip",
        _ => "other",
    }
}

/// A short one-line form for the "matches entry" part of a reading.
pub fn short(e: &Entry) -> String {
    format!(
        "{} {} hkl {:#010x}",
        kind_text(e),
        names::code(e.langid),
        e.hkl
    )
}

fn describe_entry(e: &Entry) -> String {
    let (name, source) = if e.is_tip() {
        (tip_description(e), "TSF description".to_string())
    } else {
        names::layout_name(e.hkl)
    };
    format!(
        "{:<6} {:#06x} {:<2} \"{}\" hkl {:#010x} subst {:#010x} flags {:#x} caps {:#x} catid {:?} name \"{name}\" ({source})",
        kind_text(e),
        e.langid,
        names::code(e.langid),
        names::language_display(e.langid),
        e.hkl,
        e.subst,
        e.flags,
        e.caps,
        e.catid,
    )
}

pub fn run() -> Result<(), String> {
    init_sta()?;
    say!(
        "input mode: {}",
        match crate::read::per_window_mode() {
            Some(true) => "per-window (each app window has its own input method)",
            Some(false) => "global (one input method for all apps)",
            None => "unknown (SystemParametersInfo failed)",
        }
    );
    say!(
        "Settings order (registry): Languages = {}",
        names::profile_languages()
    );
    say!(
        "HKCU\\Keyboard Layout\\Preload: {}",
        names::preload().join("  ")
    );
    let mut cold = None;
    for round in ["cold", "warm"] {
        let t = Instant::now();
        let all = enumerate_all()?;
        let enum_us = t.elapsed().as_micros();
        let t = Instant::now();
        let lines: Vec<String> = all.iter().map(describe_entry).collect();
        let names_us = t.elapsed().as_micros();
        let t = Instant::now();
        let kept = all.iter().filter(|e| e.kept()).map(describe_entry).count();
        let kept_us = t.elapsed().as_micros();
        say!(
            "TSF {round}: {} profiles ({kept} kept), enumerate {enum_us} us, names of all {names_us} us, names of the kept ones {kept_us} us; bar cost (enumerate + kept names) {} us (budget 5000 us)",
            all.len(),
            enum_us + kept_us
        );
        cold.get_or_insert((all, lines));
    }
    if let Some((all, lines)) = cold {
        print_entries(&all, &lines);
    }
    let t = Instant::now();
    let fb = fallback();
    let fb_us = t.elapsed().as_micros();
    say!("GetKeyboardLayoutList: {} handles in {fb_us} us", fb.len());
    for h in fb {
        let (name, key) = names::layout_name(h);
        say!(
            "  hkl {h:#010x} {} name \"{name}\" ({key})",
            names::code((h & 0xFFFF) as u16)
        );
    }
    Ok(())
}

fn print_entries(all: &[Entry], lines: &[String]) {
    let mut index = 0;
    for (e, line) in all.iter().zip(lines) {
        if e.kept() {
            say!("  #{index:<2} {line}");
            index += 1;
        } else {
            say!("  -   {line}  (skipped: not enabled or substituted)");
        }
    }
    say!("{index} entries kept; `switch ... <index>` takes the # of this list");
}
