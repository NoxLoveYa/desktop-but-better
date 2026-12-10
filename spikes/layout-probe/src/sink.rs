//! The TSF language bar event sink (K2): prints every callback and counts it.

use windows::core::{implement, GUID};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::TextServices::{
    CLSID_TF_LangBarMgr, ITfLangBarEventSink, ITfLangBarEventSink_Impl, ITfLangBarMgr,
};

use crate::watch::{self, Signal};

#[implement(ITfLangBarEventSink)]
pub struct Sink;

#[allow(non_snake_case)]
impl ITfLangBarEventSink_Impl for Sink_Impl {
    fn OnSetFocus(&self, dwthreadid: u32) -> windows_core::Result<()> {
        watch::signal(
            Signal::TsfSetFocus,
            &format!("K2 ITfLangBarEventSink::OnSetFocus thread {dwthreadid}"),
        );
        Ok(())
    }

    fn OnThreadTerminate(&self, dwthreadid: u32) -> windows_core::Result<()> {
        watch::signal(
            Signal::TsfOther,
            &format!("K2 OnThreadTerminate thread {dwthreadid}"),
        );
        Ok(())
    }

    fn OnThreadItemChange(&self, dwthreadid: u32) -> windows_core::Result<()> {
        watch::signal(
            Signal::TsfItemChange,
            &format!("K2 ITfLangBarEventSink::OnThreadItemChange thread {dwthreadid}"),
        );
        Ok(())
    }

    fn OnModalInput(
        &self,
        dwthreadid: u32,
        umsg: u32,
        _wparam: WPARAM,
        _lparam: LPARAM,
    ) -> windows_core::Result<()> {
        watch::signal(
            Signal::TsfOther,
            &format!("K2 OnModalInput thread {dwthreadid} msg {umsg:#x}"),
        );
        Ok(())
    }

    fn ShowFloating(&self, dwflags: u32) -> windows_core::Result<()> {
        watch::signal(
            Signal::TsfOther,
            &format!("K2 ShowFloating flags {dwflags:#x}"),
        );
        Ok(())
    }

    fn GetItemFloatingRect(
        &self,
        _dwthreadid: u32,
        _rguid: *const GUID,
    ) -> windows_core::Result<RECT> {
        Ok(RECT::default())
    }
}

/// The advised manager and the cookie to hand back to `UnadviseEventSink`.
pub struct Advice {
    mgr: ITfLangBarMgr,
    cookie: u32,
}

pub fn advise(hwnd: HWND) -> Result<Advice, String> {
    // SAFETY: COM calls on an initialised STA thread; the cookie outlives the call.
    unsafe {
        let mgr: ITfLangBarMgr = CoCreateInstance(&CLSID_TF_LangBarMgr, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("CoCreateInstance(TF_LangBarMgr): {e}"))?;
        let sink: ITfLangBarEventSink = Sink.into();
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
    pub fn unadvise(self) {
        // SAFETY: the cookie came from `AdviseEventSink` on this manager.
        let _ = unsafe { self.mgr.UnadviseEventSink(self.cookie) };
    }
}
