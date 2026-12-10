//! The asynchronous event query: an `IWbemObjectSink` whose `Indicate` only hands the event object to a callback, started
//! with `ExecNotificationQueryAsync` and cancelled with `CancelAsyncCall`.
//!
//! The sink is not given to WMI directly: it goes through `IUnsecuredApartment::CreateObjectStub`, which makes WMI (a
//! service in another security context) call back through `unsecapp.exe`, as the documentation says for a client that
//! has not set the process's COM security.

use std::sync::Arc;

use windows::{
    core::{implement, Interface, Ref, Result, BSTR, HRESULT},
    Win32::System::{
        Com::{CoCreateInstance, CLSCTX_LOCAL_SERVER},
        Wmi::{
            IUnsecuredApartment, IWbemClassObject, IWbemObjectSink, IWbemObjectSink_Impl,
            IWbemServices, UnsecuredApartment, WBEM_FLAG_SEND_STATUS,
        },
    },
};

/// What a sink does with each event object. It runs on an RPC thread: keep it short, no blocking.
pub(super) type OnEvent = Arc<dyn Fn(&IWbemClassObject) + Send + Sync>;

#[implement(IWbemObjectSink)]
struct Sink {
    on_event: OnEvent,
}

impl IWbemObjectSink_Impl for Sink_Impl {
    fn Indicate(&self, count: i32, objects: *const Option<IWbemClassObject>) -> Result<()> {
        let count = usize::try_from(count).unwrap_or(0);
        if count == 0 || objects.is_null() {
            return Ok(());
        }
        // SAFETY: WMI passes `count` valid (possibly null) interface pointers that live for this call.
        let objects = unsafe { std::slice::from_raw_parts(objects, count) };
        for object in objects.iter().flatten() {
            (self.on_event)(object);
        }
        Ok(())
    }

    fn SetStatus(
        &self,
        _flags: i32,
        _result: HRESULT,
        _param: &BSTR,
        _object: Ref<IWbemClassObject>,
    ) -> Result<()> {
        Ok(())
    }
}

/// A running event query; `cancel` ends it.
pub(super) struct Subscription {
    services: IWbemServices,
    stub: IWbemObjectSink,
}

impl Subscription {
    /// Starts `query` (WQL) on `services`; every event object goes to `on_event`.
    pub(super) fn start(services: &IWbemServices, query: &str, on_event: OnEvent) -> Result<Self> {
        // SAFETY: plain COM calls on this thread; the stub keeps the sink alive until it is cancelled.
        unsafe {
            let apartment: IUnsecuredApartment =
                CoCreateInstance(&UnsecuredApartment, None, CLSCTX_LOCAL_SERVER)?;
            let sink: IWbemObjectSink = Sink { on_event }.into();
            let stub: IWbemObjectSink = apartment.CreateObjectStub(&sink)?.cast()?;
            services.ExecNotificationQueryAsync(
                &BSTR::from("WQL"),
                &BSTR::from(query),
                WBEM_FLAG_SEND_STATUS,
                None,
                &stub,
            )?;
            Ok(Self {
                services: services.clone(),
                stub,
            })
        }
    }

    /// Cancels the query. An `Indicate` already under way may still finish after this returns.
    pub(super) fn cancel(self) {
        // SAFETY: the stub is the sink the query was started with.
        if let Err(e) = unsafe { self.services.CancelAsyncCall(&self.stub) } {
            log::debug!("wmi: cancel of the event query: {e}");
        }
    }
}
