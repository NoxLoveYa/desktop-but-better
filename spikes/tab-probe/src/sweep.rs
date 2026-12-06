//! `sweep` log and subscriptions: every WinEvent from the browser's processes, and a wide set of UIA handlers on the
//! top-level window (subtree). Handlers read only cached ControlType, ClassName, AutomationId and ProcessId: never
//! IsSelected or another VARIANT pattern value (README, "Pitfall found in the binding"), never a Name.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use windows::{
    core::{implement, Ref, Result},
    Win32::{
        Foundation::HWND,
        System::{Com::SAFEARRAY, Variant::VARIANT},
        UI::{
            Accessibility::*,
            WindowsAndMessaging::{
                DispatchMessageW, GetMessageW, TranslateMessage, MSG, WINEVENT_OUTOFCONTEXT,
                WINEVENT_SKIPOWNPROCESS,
            },
        },
    },
};

use crate::uia::{label, Ctx};

/// What happened, without a timestamp. The detail of a UIA event is `Type[class|automationId]`, no names.
pub enum Key {
    Win { event: u32, obj: i32, hwnd: isize },
    Uia { fam: &'static str, detail: String },
}

pub struct Ev {
    pub t_ms: f64,
    pub key: Key,
}

pub struct Sweep {
    start: Instant,
    pub evs: Mutex<Vec<Ev>>,
    pub target_pid: u32,
    /// Focus changes of other processes (the focus handler is global): counted, not stored.
    pub focus_other: AtomicU64,
}

impl Sweep {
    pub fn new(target_pid: u32) -> Arc<Self> {
        Arc::new(Sweep {
            start: Instant::now(),
            evs: Mutex::new(Vec::new()),
            target_pid,
            focus_other: AtomicU64::new(0),
        })
    }

    pub fn now_ms(&self) -> f64 {
        self.start.elapsed().as_secs_f64() * 1000.0
    }

    fn push(&self, key: Key) {
        let ev = Ev {
            t_ms: self.now_ms(),
            key,
        };
        self.evs.lock().unwrap().push(ev);
    }

    fn uia(&self, fam: &'static str, e: Option<&IUIAutomationElement>) {
        self.push(Key::Uia {
            fam,
            detail: self.who(e),
        });
    }

    /// `Type[class|automationId]`, plus `@pid` when the element is not in the browser's main process.
    fn who(&self, e: Option<&IUIAutomationElement>) -> String {
        let Some(e) = e else {
            return "no-sender".into();
        };
        // SAFETY: cached read.
        let pid = unsafe { e.CachedProcessId() }.unwrap_or(0) as u32;
        let l = label(e);
        if pid == self.target_pid {
            l
        } else {
            format!("{l}@pid{pid}")
        }
    }
}

/// Cache request for the handlers: four cheap properties, no live reference (`AutomationElementMode_None`).
pub fn min_cache(ctx: &Ctx) -> Result<IUIAutomationCacheRequest> {
    // SAFETY: COM calls on objects this function owns.
    unsafe {
        let c = ctx.auto.CreateCacheRequest()?;
        for p in [
            UIA_ControlTypePropertyId,
            UIA_ClassNamePropertyId,
            UIA_AutomationIdPropertyId,
            UIA_ProcessIdPropertyId,
        ] {
            c.AddProperty(p)?;
        }
        c.SetTreeScope(TreeScope_Element)?;
        c.SetAutomationElementMode(AutomationElementMode_None)?;
        Ok(c)
    }
}

/// Properties subscribed on the subtree, with the name used in the report. The new value is never read.
pub const PROPS: &[(UIA_PROPERTY_ID, &str)] = &[
    (UIA_NamePropertyId, "uia-prop Name"),
    (UIA_AutomationIdPropertyId, "uia-prop AutomationId"),
    (UIA_IsOffscreenPropertyId, "uia-prop IsOffscreen"),
    (
        UIA_BoundingRectanglePropertyId,
        "uia-prop BoundingRectangle",
    ),
    (UIA_ToggleToggleStatePropertyId, "uia-prop ToggleState"),
    (UIA_SelectionItemIsSelectedPropertyId, "uia-prop IsSelected"),
    (UIA_SelectionSelectionPropertyId, "uia-prop Selection"),
    (UIA_ValueValuePropertyId, "uia-prop Value"),
];

fn change_name(k: StructureChangeType) -> &'static str {
    match k.0 {
        0 => "uia-struct ChildAdded",
        1 => "uia-struct ChildRemoved",
        2 => "uia-struct ChildrenInvalidated",
        3 => "uia-struct ChildrenBulkAdded",
        4 => "uia-struct ChildrenBulkRemoved",
        5 => "uia-struct ChildrenReordered",
        _ => "uia-struct other",
    }
}

#[implement(IUIAutomationStructureChangedEventHandler)]
struct Structure(Arc<Sweep>);

impl IUIAutomationStructureChangedEventHandler_Impl for Structure_Impl {
    fn HandleStructureChangedEvent(
        &self,
        sender: Ref<'_, IUIAutomationElement>,
        kind: StructureChangeType,
        _runtime_id: *const SAFEARRAY,
    ) -> Result<()> {
        self.0.uia(change_name(kind), sender.as_ref());
        Ok(())
    }
}

#[implement(IUIAutomationPropertyChangedEventHandler)]
struct Prop(Arc<Sweep>);

impl IUIAutomationPropertyChangedEventHandler_Impl for Prop_Impl {
    fn HandlePropertyChangedEvent(
        &self,
        sender: Ref<'_, IUIAutomationElement>,
        id: UIA_PROPERTY_ID,
        _new: &VARIANT,
    ) -> Result<()> {
        let fam = PROPS
            .iter()
            .find(|(p, _)| *p == id)
            .map_or("uia-prop other", |(_, n)| n);
        self.0.uia(fam, sender.as_ref());
        Ok(())
    }
}

#[implement(IUIAutomationEventHandler)]
struct Auto(Arc<Sweep>);

impl IUIAutomationEventHandler_Impl for Auto_Impl {
    fn HandleAutomationEvent(
        &self,
        sender: Ref<'_, IUIAutomationElement>,
        id: UIA_EVENT_ID,
    ) -> Result<()> {
        let fam = if id == UIA_Selection_InvalidatedEventId {
            "uia-event SelectionInvalidated"
        } else if id == UIA_LayoutInvalidatedEventId {
            "uia-event LayoutInvalidated"
        } else {
            "uia-event other"
        };
        self.0.uia(fam, sender.as_ref());
        Ok(())
    }
}

#[implement(IUIAutomationFocusChangedEventHandler)]
struct Focus(Arc<Sweep>);

impl IUIAutomationFocusChangedEventHandler_Impl for Focus_Impl {
    fn HandleFocusChangedEvent(&self, sender: Ref<'_, IUIAutomationElement>) -> Result<()> {
        // SAFETY: cached read.
        let pid = sender
            .as_ref()
            .and_then(|e| unsafe { e.CachedProcessId().ok() })
            .unwrap_or(0);
        if pid as u32 == self.0.target_pid {
            self.0.uia("uia-focus", sender.as_ref());
        } else {
            self.0.focus_other.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }
}

/// Register every handler on `root`'s subtree (focus is global). Returns the registrations that failed.
pub fn subscribe(
    ctx: &Ctx,
    root: &IUIAutomationElement,
    cache: &IUIAutomationCacheRequest,
    log: &Arc<Sweep>,
) -> Vec<String> {
    let mut failed = Vec::new();
    let mut note = |what: &str, r: Result<()>| {
        if let Err(e) = r {
            failed.push(format!("{what}: {e}"));
        }
    };
    // SAFETY: COM registrations; the handlers live until `RemoveAllEventHandlers`.
    unsafe {
        let h: IUIAutomationStructureChangedEventHandler = Structure(log.clone()).into();
        note(
            "structure",
            ctx.auto
                .AddStructureChangedEventHandler(root, TreeScope_Subtree, cache, &h),
        );
        let h: IUIAutomationPropertyChangedEventHandler = Prop(log.clone()).into();
        let ids: Vec<UIA_PROPERTY_ID> = PROPS.iter().map(|p| p.0).collect();
        note(
            "property",
            ctx.auto.AddPropertyChangedEventHandlerNativeArray(
                root,
                TreeScope_Subtree,
                cache,
                &h,
                &ids,
            ),
        );
        let h: IUIAutomationEventHandler = Auto(log.clone()).into();
        for (id, name) in [
            (UIA_Selection_InvalidatedEventId, "selection-invalidated"),
            (UIA_LayoutInvalidatedEventId, "layout-invalidated"),
        ] {
            note(
                name,
                ctx.auto
                    .AddAutomationEventHandler(id, root, TreeScope_Subtree, cache, &h),
            );
        }
        let h: IUIAutomationFocusChangedEventHandler = Focus(log.clone()).into();
        note("focus", ctx.auto.AddFocusChangedEventHandler(cache, &h));
    }
    failed
}

static SLOG: OnceLock<Arc<Sweep>> = OnceLock::new();

const EVENT_MIN: u32 = 0x1;
const EVENT_MAX: u32 = 0x7FFF_FFFF;

unsafe extern "system" fn win_proc(
    _h: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _t: u32,
    _ms: u32,
) {
    if let Some(log) = SLOG.get() {
        log.push(Key::Win {
            event,
            obj: id_object,
            hwnd: hwnd.0 as isize,
        });
    }
}

/// Hook thread: every event (`EVENT_MIN..=EVENT_MAX`) from each of `pids`, out of context, with its own message
/// loop. Stop it with `watch::stop_winevents`.
pub fn start_winevents(log: Arc<Sweep>, pids: Vec<u32>) -> std::thread::JoinHandle<()> {
    let _ = SLOG.set(log);
    std::thread::spawn(move || {
        // SAFETY: hooks are made and removed on this thread, which pumps messages in between.
        unsafe {
            let hooks: Vec<_> = pids
                .iter()
                .take(64)
                .map(|&pid| {
                    SetWinEventHook(
                        EVENT_MIN,
                        EVENT_MAX,
                        None,
                        Some(win_proc),
                        pid,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    )
                })
                .collect();
            let bad = hooks.iter().filter(|h| h.is_invalid()).count();
            if bad > 0 {
                eprintln!("{bad} of {} WinEvent hooks failed", hooks.len());
            }
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            for h in hooks {
                let _ = UnhookWinEvent(h);
            }
        }
    })
}
