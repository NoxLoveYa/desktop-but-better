//! Switching the default audio endpoint through the undocumented `IPolicyConfig` (`docs/audio-items.md` 4.1, 4.2).
//!
//! Windows has no documented call for it. The interface is declared here with all twelve methods in vtable order (the
//! order is the contract); only `SetDefaultEndpoint` is ever called. [`PolicyConfig::probe`] creates the object and casts
//! it to the interface, which calls no method: a missing class or interface gives `None` and the caller hides the
//! feature. A COM IID names one fixed vtable, so a successful cast means this layout. The workers probe at their first
//! switch, not at their start (`super::lazy::Lazy`).

use windows::{
    core::{Result, GUID, PCWSTR},
    Win32::{
        Media::Audio::ERole,
        System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
    },
};

use super::roles::{apply, Step};

/// `CPolicyConfigClient`.
const POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

/// The interface, in a module of its own: the names are the COM method names.
#[allow(non_snake_case)]
mod com {
    use std::ffi::c_void;

    use windows::{
        core::{interface, IUnknown, IUnknown_Vtbl, HRESULT, PCWSTR},
        Win32::{Foundation::PROPERTYKEY, Media::Audio::ERole},
    };

    /// `IPolicyConfig` (Windows 7 to 11). Arguments of the methods that are never called are raw pointers.
    // The methods that are never called are the vtable slots that keep `SetDefaultEndpoint` at slot 13.
    #[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    pub(super) unsafe trait IPolicyConfig: IUnknown {
        unsafe fn GetMixFormat(&self, device: PCWSTR, format: *mut *mut c_void) -> HRESULT;
        unsafe fn GetDeviceFormat(
            &self,
            device: PCWSTR,
            default: i32,
            format: *mut *mut c_void,
        ) -> HRESULT;
        unsafe fn ResetDeviceFormat(&self, device: PCWSTR) -> HRESULT;
        unsafe fn SetDeviceFormat(
            &self,
            device: PCWSTR,
            endpoint: *mut c_void,
            mix: *mut c_void,
        ) -> HRESULT;
        unsafe fn GetProcessingPeriod(
            &self,
            device: PCWSTR,
            default: i32,
            default_period: *mut i64,
            min_period: *mut i64,
        ) -> HRESULT;
        unsafe fn SetProcessingPeriod(&self, device: PCWSTR, period: *mut i64) -> HRESULT;
        unsafe fn GetShareMode(&self, device: PCWSTR, mode: *mut c_void) -> HRESULT;
        unsafe fn SetShareMode(&self, device: PCWSTR, mode: *mut c_void) -> HRESULT;
        unsafe fn GetPropertyValue(
            &self,
            device: PCWSTR,
            fx_store: i32,
            key: *const PROPERTYKEY,
            value: *mut c_void,
        ) -> HRESULT;
        unsafe fn SetPropertyValue(
            &self,
            device: PCWSTR,
            fx_store: i32,
            key: *const PROPERTYKEY,
            value: *mut c_void,
        ) -> HRESULT;
        unsafe fn SetDefaultEndpoint(&self, device: PCWSTR, role: ERole) -> HRESULT;
        unsafe fn SetEndpointVisibility(&self, device: PCWSTR, visible: i32) -> HRESULT;
    }

    impl IPolicyConfig {
        /// The one call we make (the generated methods are private to this module).
        ///
        /// # Safety
        /// `device` is a NUL-terminated string that outlives the call.
        pub(super) unsafe fn set_default(&self, device: PCWSTR, role: ERole) -> HRESULT {
            // SAFETY: as the caller promises.
            unsafe { self.SetDefaultEndpoint(device, role) }
        }
    }
}

use com::IPolicyConfig;

/// The policy-config object: only held by the worker that probed it, on its own thread.
pub(super) struct PolicyConfig(IPolicyConfig);

impl PolicyConfig {
    /// Creates the object and casts it to `IPolicyConfig`. No method runs. `None` when Windows has no such class or
    /// interface (the switch is then unavailable).
    pub(super) fn probe() -> Option<Self> {
        // SAFETY: a plain in-process class creation; `CoCreateInstance` asks for the interface, which fails with
        // `E_NOINTERFACE` when the IID is not there.
        let created: Result<IPolicyConfig> =
            unsafe { CoCreateInstance(&POLICY_CONFIG_CLIENT, None, CLSCTX_INPROC_SERVER) };
        match created {
            Ok(p) => Some(Self(p)),
            Err(e) => {
                log::info!(
                    "audio: IPolicyConfig is not available ({e}); switching the output is off"
                );
                None
            }
        }
    }

    /// Makes the endpoint `id` the default for the roles of `steps`, console first, all or nothing: when a role fails
    /// the ones already moved go back to the device they had ([`apply`]). `id` must be one the caller just read from
    /// the enumeration.
    pub(super) fn set_default(&self, id: &str, steps: &[Step]) -> Result<()> {
        let set = |device: &str, role: ERole| {
            let wide: Vec<u16> = device.encode_utf16().chain(Some(0)).collect();
            // SAFETY: `wide` is a NUL-terminated string that outlives the call.
            unsafe { self.0.set_default(PCWSTR(wide.as_ptr()), role) }.ok()
        };
        apply(id, steps, set)
    }
}
