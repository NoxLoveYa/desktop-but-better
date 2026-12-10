//! Text Services Framework: the user's input profiles (`docs/status-items-extra.md` 4.4), activating a TIP (4.5 B)
//! and the language bar event sink (4.3 row 3). Every function needs COM initialised on the calling thread.

use std::sync::mpsc::Sender;

use windows::core::{implement, GUID};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Input::KeyboardAndMouse::HKL;
use windows::Win32::UI::TextServices::{
    CLSID_TF_InputProcessorProfiles, CLSID_TF_LangBarMgr, ITfInputProcessorProfileMgr,
    ITfInputProcessorProfiles, ITfLangBarEventSink, ITfLangBarEventSink_Impl, ITfLangBarMgr,
    GUID_TFCAT_TIP_KEYBOARD, TF_INPUTPROCESSORPROFILE, TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
    TF_IPPMF_FORSESSION, TF_IPP_FLAG_ENABLED, TF_IPP_FLAG_SUBSTITUTEDBYINPUTPROCESSOR,
    TF_PROFILETYPE_INPUTPROCESSOR, TF_PROFILETYPE_KEYBOARDLAYOUT,
};

use super::names;
use super::watch::Job;
use super::{Entry, Kind};

/// One profile as TSF reports it, before the filter.
#[derive(Clone, Debug)]
pub(super) struct Raw {
    pub kind: u32,
    pub langid: u16,
    pub clsid: GUID,
    pub profile: GUID,
    pub catid: GUID,
    pub hkl: usize,
    pub substitute: usize,
    pub flags: u32,
}

/// The profiles the bar lists (`docs/status-items-extra.md` 4.4): enabled, not substituted by an input processor, with
/// a language, and either a plain layout or a TIP of the keyboard category. S1 (2026-12-10): "Touch Input Correction"
/// is enabled with `langid 0` and a null category, and without this filter a one-layout PC lists two entries.
pub(super) fn keep(p: &Raw) -> bool {
    let kind_ok = match p.kind {
        TF_PROFILETYPE_KEYBOARDLAYOUT => true,
        TF_PROFILETYPE_INPUTPROCESSOR => p.catid == GUID_TFCAT_TIP_KEYBOARD,
        _ => false,
    };
    kind_ok
        && p.langid != 0
        && p.flags & TF_IPP_FLAG_ENABLED != 0
        && p.flags & TF_IPP_FLAG_SUBSTITUTEDBYINPUTPROCESSOR == 0
}

pub(super) fn kind_of(raw: u32) -> Kind {
    if raw == TF_PROFILETYPE_INPUTPROCESSOR {
        Kind::Tip
    } else {
        Kind::Layout
    }
}

fn profile_manager() -> Result<ITfInputProcessorProfileMgr, String> {
    // SAFETY: a COM call on an initialised thread.
    unsafe { CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER) }
        .map_err(|e| format!("CoCreateInstance(TF_InputProcessorProfiles): {e}"))
}

/// The kept profiles, in TSF's order (the user's order in Settings).
pub(super) fn enumerate() -> Result<Vec<Raw>, String> {
    let mgr = profile_manager()?;
    // SAFETY: COM calls on an initialised thread; the out structure outlives each `Next`.
    unsafe {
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
            let raw = Raw {
                kind: p.dwProfileType,
                langid: p.langid,
                clsid: p.clsid,
                profile: p.guidProfile,
                catid: p.catid,
                hkl: p.hkl.0 as usize,
                substitute: p.hklSubstitute.0 as usize,
                flags: p.dwFlags,
            };
            if keep(&raw) {
                out.push(raw);
            }
        }
        Ok(out)
    }
}

/// The TIP's description ("Microsoft IME"), cleaned; empty when TSF has none.
pub(super) fn description(clsid: &GUID, langid: u16, profile: &GUID) -> String {
    // SAFETY: COM calls on an initialised thread; the GUID pointers outlive the call.
    unsafe {
        let Ok(p) = CoCreateInstance::<_, ITfInputProcessorProfiles>(
            &CLSID_TF_InputProcessorProfiles,
            None,
            CLSCTX_INPROC_SERVER,
        ) else {
            return String::new();
        };
        match p.GetLanguageProfileDescription(clsid, langid, profile) {
            Ok(b) => names::clean(&b.to_string()),
            Err(_) => String::new(),
        }
    }
}

/// Method B of `docs/status-items-extra.md` 4.5: activates the profile for every thread of the session.
pub(super) fn activate(entry: &Entry) -> Result<(), String> {
    let mgr = profile_manager()?;
    let kind = match entry.kind {
        Kind::Layout => TF_PROFILETYPE_KEYBOARDLAYOUT,
        Kind::Tip => TF_PROFILETYPE_INPUTPROCESSOR,
    };
    let flags = TF_IPPMF_FORSESSION | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE;
    // SAFETY: a COM call on an initialised thread; the GUID pointers outlive the call.
    unsafe {
        mgr.ActivateProfile(
            kind,
            entry.langid,
            &entry.clsid,
            &entry.profile,
            HKL(entry.hkl as *mut _),
            flags,
        )
    }
    .map_err(|e| format!("ActivateProfile: {e}"))
}

// --- the language bar event sink ----------------------------------------------------------------------------------

/// The language bar manager's events: a thread's input item changed. It only asks the worker to tell the UI to read the
/// layout again; nothing is trusted from the callback's arguments. `OnSetFocus` is ignored: it fires on every focus change
/// in any app, which would wake the UI for nothing (a foreground change is already followed, and `HSHELL_LANGUAGE` and
/// `OnThreadItemChange` report a switch).
#[implement(ITfLangBarEventSink)]
pub(super) struct Sink {
    pub(super) jobs: Sender<Job>,
}

#[allow(non_snake_case)]
impl ITfLangBarEventSink_Impl for Sink_Impl {
    fn OnSetFocus(&self, _thread: u32) -> windows_core::Result<()> {
        Ok(())
    }

    fn OnThreadTerminate(&self, _thread: u32) -> windows_core::Result<()> {
        Ok(())
    }

    fn OnThreadItemChange(&self, _thread: u32) -> windows_core::Result<()> {
        let _ = self.jobs.send(Job::Layout);
        Ok(())
    }

    fn OnModalInput(
        &self,
        _thread: u32,
        _message: u32,
        _wparam: WPARAM,
        _lparam: LPARAM,
    ) -> windows_core::Result<()> {
        Ok(())
    }

    fn ShowFloating(&self, _flags: u32) -> windows_core::Result<()> {
        Ok(())
    }

    fn GetItemFloatingRect(&self, _thread: u32, _guid: *const GUID) -> windows_core::Result<RECT> {
        Ok(RECT::default())
    }
}

/// The advised manager and the cookie to hand back to `UnadviseEventSink`.
pub(super) struct Advice {
    mgr: ITfLangBarMgr,
    cookie: u32,
}

/// Subscribes to the language bar manager's events for the thread that calls it (it needs a message loop). `hwnd` is
/// a window of that thread.
pub(super) fn advise(hwnd: HWND, jobs: Sender<Job>) -> Result<Advice, String> {
    // SAFETY: COM calls on an initialised STA thread; the cookie outlives the call.
    unsafe {
        let mgr: ITfLangBarMgr = CoCreateInstance(&CLSID_TF_LangBarMgr, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("CoCreateInstance(TF_LangBarMgr): {e}"))?;
        let sink: ITfLangBarEventSink = Sink { jobs }.into();
        // The binding declares the out parameter `*const`; a `Cell` makes the write through it sound.
        let cookie = std::cell::Cell::new(0u32);
        mgr.AdviseEventSink(&sink, hwnd, 0, cookie.as_ptr())
            .map_err(|e| format!("ITfLangBarMgr::AdviseEventSink: {e}"))?;
        Ok(Advice {
            mgr,
            cookie: cookie.get(),
        })
    }
}

impl Advice {
    pub(super) fn unadvise(self) {
        // SAFETY: the cookie came from `AdviseEventSink` on this manager, on this thread.
        let _ = unsafe { self.mgr.UnadviseEventSink(self.cookie) };
    }
}
