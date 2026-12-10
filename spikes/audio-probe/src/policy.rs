//! `IPolicyConfig`: the undocumented interface that sets the default endpoint (docs/audio-items.md 4.1).
//!
//! The probe creates the class and asks for the interface. It calls no method. `set_default` is used by `--switch` only.

// The method names are the COM names, and the `interface` macro copies them into generated items.
#![allow(non_snake_case)]

use std::ffi::c_void;

use windows::{
    core::{interface, IUnknown, IUnknown_Vtbl, Interface, GUID, HRESULT, PCWSTR},
    Win32::{
        Media::Audio::ERole,
        System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
    },
};

/// `CPolicyConfigClient`.
const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
/// `CPolicyConfigVistaClient`.
const CLSID_POLICY_CONFIG_VISTA: GUID = GUID::from_u128(0x294935ce_f637_4e7c_a41b_ab255460b862);

/// The twelve methods in vtable order after `IUnknown`; only `SetDefaultEndpoint` is ever called.
#[interface("F8679F50-850A-41CF-9C72-430F290290C8")]
pub unsafe trait IPolicyConfig: IUnknown {
    fn GetMixFormat(&self, device: PCWSTR, format: *mut *mut c_void) -> HRESULT;
    fn GetDeviceFormat(&self, device: PCWSTR, default: i32, format: *mut *mut c_void) -> HRESULT;
    fn ResetDeviceFormat(&self, device: PCWSTR) -> HRESULT;
    fn SetDeviceFormat(&self, device: PCWSTR, endpoint: *mut c_void, mix: *mut c_void) -> HRESULT;
    fn GetProcessingPeriod(
        &self,
        device: PCWSTR,
        default: i32,
        a: *mut i64,
        b: *mut i64,
    ) -> HRESULT;
    fn SetProcessingPeriod(&self, device: PCWSTR, period: *mut i64) -> HRESULT;
    fn GetShareMode(&self, device: PCWSTR, mode: *mut c_void) -> HRESULT;
    fn SetShareMode(&self, device: PCWSTR, mode: *mut c_void) -> HRESULT;
    fn GetPropertyValue(
        &self,
        device: PCWSTR,
        fx: i32,
        key: *const c_void,
        value: *mut c_void,
    ) -> HRESULT;
    fn SetPropertyValue(
        &self,
        device: PCWSTR,
        fx: i32,
        key: *const c_void,
        value: *mut c_void,
    ) -> HRESULT;
    fn SetDefaultEndpoint(&self, device: PCWSTR, role: ERole) -> HRESULT;
    fn SetEndpointVisibility(&self, device: PCWSTR, visible: i32) -> HRESULT;
}

/// Creates the class and casts to the interface; no method is called.
pub fn probe() -> windows::core::Result<IPolicyConfig> {
    // SAFETY: plain COM creation; the cast is a QueryInterface.
    unsafe {
        let unknown: IUnknown = CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_INPROC_SERVER)?;
        unknown.cast::<IPolicyConfig>()
    }
}

/// Switches the default endpoint of `role` to `id` (an id from `IMMDevice::GetId`).
pub fn set_default(config: &IPolicyConfig, id: &str, role: ERole) -> HRESULT {
    let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call; the vtable is the one declared above.
    unsafe { config.SetDefaultEndpoint(PCWSTR(wide.as_ptr()), role) }
}

/// One QueryInterface on an object of class `clsid`; prints the HRESULT of the creation or the query.
fn try_iid(label: &str, clsid: &GUID, iid: &GUID) {
    // SAFETY: plain COM calls; the returned interface pointer is wrapped in `IUnknown` so that it is released.
    let result = unsafe {
        CoCreateInstance::<_, IUnknown>(clsid, None, CLSCTX_INPROC_SERVER).map(|unknown| {
            let mut raw: *mut c_void = std::ptr::null_mut();
            let hr = unknown.query(iid, &mut raw);
            if hr.is_ok() && !raw.is_null() {
                drop(IUnknown::from_raw(raw));
            }
            hr
        })
    };
    match result {
        Ok(hr) if hr.is_ok() => println!("  {label}: QueryInterface OK"),
        Ok(hr) => println!("  {label}: QueryInterface failed {hr:?}"),
        Err(e) => println!("  {label}: CoCreateInstance failed {e}"),
    }
}

pub fn probe_report() {
    println!("== IPolicyConfig probe (create + QueryInterface only, no method called)");
    match probe() {
        Ok(_) => println!("  CPolicyConfigClient + IPolicyConfig typed cast: OK"),
        Err(e) => println!("  CPolicyConfigClient + IPolicyConfig typed cast: FAILED {e}"),
    }
    let policy = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
    let vista = GUID::from_u128(0x568b9108_44bf_40b4_9006_86afe5b5a620);
    let w10 = GUID::from_u128(0xca286fc3_91fd_42c3_8e9b_caafa66242e3);
    let w10_1 = GUID::from_u128(0x6be54be8_a068_4875_a49d_0c2966473b11);
    try_iid(
        "CPolicyConfigClient / IPolicyConfig F8679F50",
        &CLSID_POLICY_CONFIG,
        &policy,
    );
    try_iid(
        "CPolicyConfigClient / IPolicyConfigVista 568B9108",
        &CLSID_POLICY_CONFIG,
        &vista,
    );
    try_iid(
        "CPolicyConfigClient / IPolicyConfig10 CA286FC3",
        &CLSID_POLICY_CONFIG,
        &w10,
    );
    try_iid(
        "CPolicyConfigClient / IPolicyConfig10_1 6BE54BE8",
        &CLSID_POLICY_CONFIG,
        &w10_1,
    );
    try_iid(
        "CPolicyConfigVistaClient / IPolicyConfigVista 568B9108",
        &CLSID_POLICY_CONFIG_VISTA,
        &vista,
    );
    try_iid(
        "CPolicyConfigVistaClient / IPolicyConfig F8679F50",
        &CLSID_POLICY_CONFIG_VISTA,
        &policy,
    );
}
