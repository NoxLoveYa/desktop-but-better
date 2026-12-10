//! The WMI calls: connect to a namespace, read the panel instances, `WmiSetBrightness` through `ExecMethod`. Every
//! function needs the calling thread to be in an apartment (the control worker's MTA, `wmi.rs`).

use windows::{
    core::{w, Error, IUnknown, Interface, Result, BSTR, PCWSTR},
    Win32::Foundation::E_POINTER,
    Win32::System::{
        Com::{
            CoCreateInstance, CoSetProxyBlanket, CLSCTX_INPROC_SERVER, EOAC_NONE,
            RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
        },
        Ole::{SafeArrayAccessData, SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData},
        Variant::{VARIANT, VT_ARRAY, VT_I2, VT_I4, VT_UI1, VT_UI2, VT_UI4},
        Wmi::{
            IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator, WBEM_FLAG_FORWARD_ONLY,
            WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE,
        },
    },
};

use super::logic::object_path;

/// `RPC_C_AUTHN_WINNT` and `RPC_C_AUTHZ_NONE` (the `Rpc` feature of the `windows` crate is not enabled).
const AUTHN_WINNT: u32 = 10;
const AUTHZ_NONE: u32 = 0;

/// `WBEM_E_INVALID_CLASS`, `WBEM_E_NOT_FOUND`, `WBEM_E_NOT_SUPPORTED`: the class is not on this machine, so there is no
/// panel (not a failure).
const NO_CLASS: [i32; 3] = [
    0x8004_1010_u32 as i32,
    0x8004_1002_u32 as i32,
    0x8004_100C_u32 as i32,
];

/// One `WmiMonitorBrightness` instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Instance {
    pub(super) name: String,
    pub(super) current: u8,
    pub(super) levels: Vec<u8>,
}

/// Lets the proxy call with the caller's identity (a WMI call needs it; without it some calls are refused).
pub(super) fn set_blanket(proxy: &impl Interface) -> Result<()> {
    let raw = proxy.as_raw();
    // SAFETY: a plain call on an interface this thread owns; `unknown` only borrows its pointer (the blanket belongs to
    // this very interface proxy, which a `cast` would replace with the identity proxy).
    unsafe {
        let unknown = IUnknown::from_raw_borrowed(&raw).ok_or_else(|| Error::from(E_POINTER))?;
        CoSetProxyBlanket(
            unknown,
            AUTHN_WINNT,
            AUTHZ_NONE,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
    }
}

/// `IWbemServices` of a namespace (`ROOT\WMI`).
pub(super) fn connect(namespace: &str) -> Result<IWbemServices> {
    // SAFETY: plain COM calls on this thread; the interfaces are owned by this scope or returned.
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let services = locator.ConnectServer(
            &BSTR::from(namespace),
            &BSTR::new(),
            &BSTR::new(),
            &BSTR::new(),
            0,
            &BSTR::new(),
            None,
        )?;
        set_blanket(&services)?;
        Ok(services)
    }
}

/// All `WmiMonitorBrightness` instances (empty on a desktop: the class has none, or is not there).
pub(super) fn instances(services: &IWbemServices) -> Result<Vec<Instance>> {
    // SAFETY: plain COM calls; the enumerator and the objects are owned by this scope.
    unsafe {
        let all = match services.CreateInstanceEnum(
            &BSTR::from("WmiMonitorBrightness"),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        ) {
            Ok(all) => all,
            Err(e) if NO_CLASS.contains(&e.code().0) => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        set_blanket(&all)?;
        let mut out = Vec::new();
        loop {
            let mut item: [Option<IWbemClassObject>; 1] = [None];
            let mut returned = 0u32;
            let status = all.Next(WBEM_INFINITE, &mut item, &mut returned);
            // A WDM class without instance answers the enumeration itself with `WBEM_E_NOT_SUPPORTED` (a desktop).
            if NO_CLASS.contains(&status.0) {
                break;
            }
            status.ok()?;
            let Some(object) = item[0].take() else { break };
            if returned == 0 {
                break;
            }
            if let Some(instance) = instance_of(&object) {
                out.push(instance);
            }
        }
        Ok(out)
    }
}

fn instance_of(object: &IWbemClassObject) -> Option<Instance> {
    // An inactive instance (a panel that is switched off) is not one to control.
    if let Some(active) = property(object, w!("Active")) {
        if active.vt() == windows::Win32::System::Variant::VT_BOOL
            && !bool::try_from(&active).unwrap_or(true)
        {
            return None;
        }
    }
    let name = BSTR::try_from(&property(object, w!("InstanceName"))?)
        .ok()?
        .to_string();
    let current = variant_u8(&property(object, w!("CurrentBrightness"))?)?;
    let levels = property(object, w!("Level"))
        .map(|v| variant_u8_array(&v))
        .unwrap_or_default();
    Some(Instance {
        name,
        current,
        levels,
    })
}

/// A property of a WMI object, `None` when it is missing.
pub(super) fn property(object: &IWbemClassObject, name: PCWSTR) -> Option<VARIANT> {
    let mut value = VARIANT::default();
    // SAFETY: `value` is a valid, empty VARIANT, cleared by its `Drop`.
    unsafe { object.Get(name, 0, &mut value, None, None) }.ok()?;
    Some(value)
}

/// A number property (WMI hands a uint8 as `VT_UI1`, other widths as `VT_I4`/`VT_I2`...), as a `u8`.
pub(super) fn variant_u8(v: &VARIANT) -> Option<u8> {
    // SAFETY: the union field read matches the `vt` tag checked first.
    let n = unsafe {
        let inner = &v.Anonymous.Anonymous;
        match inner.vt {
            VT_UI1 => i64::from(inner.Anonymous.bVal),
            VT_I2 => i64::from(inner.Anonymous.iVal),
            VT_UI2 => i64::from(inner.Anonymous.uiVal),
            VT_I4 => i64::from(inner.Anonymous.lVal),
            VT_UI4 => i64::from(inner.Anonymous.ulVal),
            _ => return None,
        }
    };
    u8::try_from(n).ok()
}

/// A `uint8[]` property (`VT_ARRAY | VT_UI1`); empty when it is not one.
fn variant_u8_array(v: &VARIANT) -> Vec<u8> {
    // SAFETY: the tag says a one-dimensional SAFEARRAY of bytes; the data is read between access and unaccess, and
    // only inside the array's bounds.
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        if inner.vt.0 != (VT_ARRAY.0 | VT_UI1.0) || inner.Anonymous.parray.is_null() {
            return Vec::new();
        }
        let array = inner.Anonymous.parray;
        let (Ok(low), Ok(high)) = (SafeArrayGetLBound(array, 1), SafeArrayGetUBound(array, 1))
        else {
            return Vec::new();
        };
        let mut data = std::ptr::null_mut();
        if SafeArrayAccessData(array, &mut data).is_err() || data.is_null() {
            return Vec::new();
        }
        let len = usize::try_from(high - low + 1).unwrap_or(0);
        let out = std::slice::from_raw_parts(data.cast::<u8>(), len).to_vec();
        let _ = SafeArrayUnaccessData(array);
        out
    }
}

/// The `WmiSetBrightness` method of one instance: its input signature is looked up once and filled for each call.
pub(super) struct Setter {
    signature: IWbemClassObject,
    path: BSTR,
}

impl Setter {
    pub(super) fn new(services: &IWbemServices, instance: &str) -> Result<Self> {
        let mut class = None;
        // SAFETY: plain COM calls; the out pointers are valid for the calls.
        let signature = unsafe {
            services.GetObject(
                &BSTR::from("WmiMonitorBrightnessMethods"),
                Default::default(),
                None,
                Some(&mut class),
                None,
            )?;
            let class = class.ok_or_else(|| Error::from(E_POINTER))?;
            let mut input = None;
            class.GetMethod(w!("WmiSetBrightness"), 0, &mut input, std::ptr::null_mut())?;
            input.ok_or_else(|| Error::from(E_POINTER))?
        };
        Ok(Self {
            signature,
            path: BSTR::from(object_path("WmiMonitorBrightnessMethods", instance)),
        })
    }

    /// Sets the brightness (a level of the instance's `Level[]`), at once (`Timeout` 0).
    pub(super) fn set(&self, services: &IWbemServices, percent: u8) -> Result<()> {
        // SAFETY: plain COM calls; `Put` copies the VARIANTs.
        unsafe {
            let input = self.signature.SpawnInstance(0)?;
            input.Put(w!("Timeout"), 0, &VARIANT::from(0i32), 0)?;
            input.Put(w!("Brightness"), 0, &VARIANT::from(percent), 0)?;
            services.ExecMethod(
                &self.path,
                &BSTR::from("WmiSetBrightness"),
                Default::default(),
                None,
                &input,
                None,
                None,
            )
        }
    }
}
