//! The UI Automation side, used on the worker thread only (COM multithreaded apartment): the subscription to the events
//! that a tab switch raises, and the read of the shown tab's title (the `Name` of the shown `Document`).

mod prop_handler;

use std::sync::Arc;

use windows::{
    core::{implement, Interface, Ref, Result},
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Gdi::ClientToScreen,
        System::{
            Com::{CoCreateInstance, CLSCTX_INPROC_SERVER, SAFEARRAY},
            Variant::VARIANT,
        },
        UI::{
            Accessibility::{
                AutomationElementMode_None, CUIAutomation, IUIAutomation, IUIAutomation2,
                IUIAutomationCacheRequest, IUIAutomationCondition, IUIAutomationElement,
                IUIAutomationPropertyChangedEventHandler,
                IUIAutomationStructureChangedEventHandler,
                IUIAutomationStructureChangedEventHandler_Impl, StructureChangeType,
                TreeScope_Descendants, TreeScope_Element, TreeScope_Subtree,
                UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId,
                UIA_ClassNamePropertyId, UIA_ControlTypePropertyId, UIA_DocumentControlTypeId,
                UIA_IsOffscreenPropertyId, UIA_NamePropertyId, UIA_PROPERTY_ID,
            },
            WindowsAndMessaging::GetClientRect,
        },
    },
};

use super::plan::{
    is_name_signal, is_structure_signal, shown_document, Bounds, DocFacts, CONNECTION_TIMEOUT_MS,
    TRANSACTION_TIMEOUT_MS,
};
use crate::apps::Hwnd;

/// What the handlers call (on a UIA thread): it only signals the worker.
pub(super) type Notify = Arc<dyn Fn() + Send + Sync>;

/// What the worker needs of a UIA client: subscribe to a window's events, read its shown tab's title, let go. The real
/// one is [`Session`]; the worker's tests use a fake.
pub(super) trait WatchSession {
    /// Subscribes to the events a tab switch raises on `hwnd`; both call `notify` and nothing else.
    fn subscribe(&mut self, hwnd: Hwnd, notify: &Notify) -> Result<()>;
    /// Removes the handlers (a failure is logged at debug: the window may be gone).
    fn unsubscribe(&mut self);
    /// The shown tab's title, or `None` when the window has no document on screen or UIA fails.
    fn read_title(&mut self, hwnd: Hwnd) -> Option<String>;
}

/// What a watch keeps of its window: the root element, the web contents host found under it (held, so a read does not
/// search for it again) and the two registered handlers (kept to remove them by name).
struct Target {
    root: IUIAutomationElement,
    host: Option<IUIAutomationElement>,
    name: Option<IUIAutomationPropertyChangedEventHandler>,
    structure: Option<IUIAutomationStructureChangedEventHandler>,
}

/// A UIA client with the cache requests and conditions the watcher uses. Dropping it releases the automation object.
pub(super) struct Session {
    auto: IUIAutomation,
    /// What a handler's sender carries: the class name is read from it, the request only keeps UIA from a round trip.
    snap: IUIAutomationCacheRequest,
    /// What the shown-tab rule reads from the documents it finds.
    docs: IUIAutomationCacheRequest,
    /// `AutomationId == "webContentsHost"`.
    host_cond: IUIAutomationCondition,
    /// `ControlType == Document`.
    doc_cond: IUIAutomationCondition,
    target: Option<Target>,
}

fn request(auto: &IUIAutomation, props: &[UIA_PROPERTY_ID]) -> Result<IUIAutomationCacheRequest> {
    // SAFETY: COM calls on an object this function owns.
    unsafe {
        let c = auto.CreateCacheRequest()?;
        for p in props {
            c.AddProperty(*p)?;
        }
        c.SetTreeScope(TreeScope_Element)?;
        // No live references kept: the values are copied once.
        c.SetAutomationElementMode(AutomationElementMode_None)?;
        Ok(c)
    }
}

/// A hung browser must not block the worker for the default 20 s or more. A failure only leaves the defaults.
fn set_timeouts(auto: &IUIAutomation) {
    let set = |a2: IUIAutomation2| unsafe {
        // SAFETY: plain COM calls on an object this function owns.
        a2.SetConnectionTimeout(CONNECTION_TIMEOUT_MS)?;
        a2.SetTransactionTimeout(TRANSACTION_TIMEOUT_MS)
    };
    if let Err(e) = auto.cast::<IUIAutomation2>().and_then(set) {
        log::debug!("tab title: no UI Automation timeouts: {e}");
    }
}

/// The cached `ClassName` of an event's sender (empty when there is none).
fn class_of(sender: Option<&IUIAutomationElement>) -> String {
    // SAFETY: a cached read: no cross-process call.
    sender
        .and_then(|e| unsafe { e.CachedClassName() }.ok())
        .map(|b| b.to_string())
        .unwrap_or_default()
}

impl Session {
    /// The calling thread must be in the multithreaded apartment.
    pub(super) fn new() -> Result<Session> {
        // SAFETY: a plain COM creation on a thread that initialised COM.
        let auto: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)? };
        set_timeouts(&auto);
        let snap = request(
            &auto,
            &[
                UIA_ControlTypePropertyId,
                UIA_ClassNamePropertyId,
                UIA_AutomationIdPropertyId,
            ],
        )?;
        let docs = request(
            &auto,
            &[
                UIA_ControlTypePropertyId,
                UIA_NamePropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_BoundingRectanglePropertyId,
            ],
        )?;
        // SAFETY: plain COM calls on the object made above.
        let (host_cond, doc_cond) = unsafe {
            (
                auto.CreatePropertyCondition(
                    UIA_AutomationIdPropertyId,
                    &VARIANT::from("webContentsHost"),
                )?,
                auto.CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &VARIANT::from(UIA_DocumentControlTypeId.0),
                )?,
            )
        };
        Ok(Session {
            auto,
            snap,
            docs,
            host_cond,
            doc_cond,
            target: None,
        })
    }

    /// The `Document`s under the web contents host, with the cache request of the shown-tab rule.
    fn documents(&self, host: &IUIAutomationElement) -> Result<Vec<IUIAutomationElement>> {
        // SAFETY: COM calls; the cached reads touch no other process.
        unsafe {
            let found =
                host.FindAllBuildCache(TreeScope_Descendants, &self.doc_cond, &self.docs)?;
            Ok((0..found.Length()?)
                .filter_map(|i| found.GetElement(i).ok())
                .collect())
        }
    }

    /// The documents of the watched window. The host is held from the last read; when it is stale (an error) or finds
    /// nothing, it is searched again once (a page-less window then costs two searches per read, which the gap bounds).
    fn find_documents(&mut self) -> Option<Vec<IUIAutomationElement>> {
        if let Some(host) = self.target.as_ref()?.host.clone() {
            match self.documents(&host) {
                Ok(docs) if !docs.is_empty() => return Some(docs),
                Ok(_) => {}
                Err(e) => log::debug!("tab title: the web contents host is stale: {e}"),
            }
        }
        let target = self.target.as_mut()?;
        target.host = None;
        // SAFETY: a plain COM call on a live element.
        let host = unsafe {
            target
                .root
                .FindFirst(TreeScope_Descendants, &self.host_cond)
        }
        .ok()?;
        let docs = self.documents(&host).ok()?;
        self.target.as_mut()?.host = Some(host);
        Some(docs)
    }
}

impl WatchSession for Session {
    /// Subscribes on the whole subtree of `hwnd`: `Name` changes (Arc's WinUI layer) and `ChildAdded` (the web contents
    /// host). The handlers drop what is not a measured tab signal ([`is_name_signal`], [`is_structure_signal`]) and call
    /// `notify` for the rest.
    fn subscribe(&mut self, hwnd: Hwnd, notify: &Notify) -> Result<()> {
        // SAFETY: COM calls; the handlers stay alive until `unsubscribe` (UIA holds a reference to each).
        unsafe {
            let root = self.auto.ElementFromHandle(hwnd_of(hwnd))?;
            self.target = Some(Target {
                root: root.clone(),
                host: None,
                name: None,
                structure: None,
            });
            let n = notify.clone();
            let name = prop_handler::new(Box::new(move |sender, _id| {
                if is_name_signal(&class_of(sender)) {
                    n();
                }
            }));
            self.auto.AddPropertyChangedEventHandlerNativeArray(
                &root,
                TreeScope_Subtree,
                &self.snap,
                &name,
                &[UIA_NamePropertyId],
            )?;
            if let Some(t) = self.target.as_mut() {
                t.name = Some(name);
            }
            let structure: IUIAutomationStructureChangedEventHandler =
                OnStructure(notify.clone()).into();
            self.auto.AddStructureChangedEventHandler(
                &root,
                TreeScope_Subtree,
                &self.snap,
                &structure,
            )?;
            if let Some(t) = self.target.as_mut() {
                t.structure = Some(structure);
            }
        }
        Ok(())
    }

    fn unsubscribe(&mut self) {
        let Some(t) = self.target.take() else { return };
        // SAFETY: plain COM calls; a failure (the window is gone) leaves nothing to remove.
        unsafe {
            if let Some(h) = &t.name {
                if let Err(e) = self.auto.RemovePropertyChangedEventHandler(&t.root, h) {
                    log::debug!("tab title: removing the name handler: {e}");
                }
            }
            if let Some(h) = &t.structure {
                if let Err(e) = self.auto.RemoveStructureChangedEventHandler(&t.root, h) {
                    log::debug!("tab title: removing the structure handler: {e}");
                }
            }
        }
    }

    /// The `Name` of the shown tab's document. One cross-process search under the held web contents host; never call it
    /// on the UI thread.
    fn read_title(&mut self, hwnd: Hwnd) -> Option<String> {
        let client = client_rect(hwnd_of(hwnd))?;
        let docs = self.find_documents()?;
        // SAFETY: cached reads: no cross-process call.
        let facts: Vec<DocFacts> = docs
            .iter()
            .map(|d| unsafe {
                let r = d.CachedBoundingRectangle().unwrap_or_default();
                DocFacts {
                    offscreen: d.CachedIsOffscreen().is_ok_and(|b| b.as_bool()),
                    bounds: Bounds {
                        left: r.left,
                        top: r.top,
                        right: r.right,
                        bottom: r.bottom,
                    },
                }
            })
            .collect();
        let shown = shown_document(&facts, client)?;
        // SAFETY: a cached read.
        unsafe { docs[shown].CachedName() }
            .ok()
            .map(|n| n.to_string())
    }
}

fn hwnd_of(h: Hwnd) -> HWND {
    HWND(h as *mut _)
}

/// The window's client rect in screen coordinates (UIA's rectangles are in physical pixels, as the process is per-monitor
/// DPI aware).
fn client_rect(h: HWND) -> Option<Bounds> {
    let mut r = RECT::default();
    let mut p = POINT::default();
    // SAFETY: plain queries with live locals; a window that is gone makes them fail.
    unsafe {
        GetClientRect(h, &mut r).ok()?;
        ClientToScreen(h, &mut p).as_bool().then_some(())?;
    }
    Some(Bounds {
        left: p.x,
        top: p.y,
        right: p.x + r.right,
        bottom: p.y + r.bottom,
    })
}

#[implement(IUIAutomationStructureChangedEventHandler)]
struct OnStructure(Notify);

impl IUIAutomationStructureChangedEventHandler_Impl for OnStructure_Impl {
    fn HandleStructureChangedEvent(
        &self,
        sender: Ref<'_, IUIAutomationElement>,
        kind: StructureChangeType,
        _runtime_id: *const SAFEARRAY,
    ) -> Result<()> {
        if is_structure_signal(kind.0, &class_of(sender.as_ref())) {
            (self.0)();
        }
        Ok(())
    }
}
