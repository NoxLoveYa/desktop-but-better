//! The UI Automation side, used on the worker thread only (COM multithreaded apartment): the subscription to the events
//! that a tab switch raises, and the read of the shown tab's title (the `Name` of the shown `Document`).

use std::sync::Arc;

use windows::{
    core::{implement, Ref, Result},
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Gdi::ClientToScreen,
        System::{
            Com::{CoCreateInstance, CLSCTX_INPROC_SERVER, SAFEARRAY},
            Variant::VARIANT,
        },
        UI::{
            Accessibility::{
                AutomationElementMode_None, CUIAutomation, IUIAutomation,
                IUIAutomationCacheRequest, IUIAutomationElement,
                IUIAutomationPropertyChangedEventHandler,
                IUIAutomationPropertyChangedEventHandler_Impl,
                IUIAutomationStructureChangedEventHandler,
                IUIAutomationStructureChangedEventHandler_Impl, StructureChangeType,
                StructureChangeType_ChildAdded, TreeScope_Descendants, TreeScope_Element,
                TreeScope_Subtree, UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId,
                UIA_ClassNamePropertyId, UIA_ControlTypePropertyId, UIA_DocumentControlTypeId,
                UIA_IsOffscreenPropertyId, UIA_NamePropertyId, UIA_PROPERTY_ID,
            },
            WindowsAndMessaging::GetClientRect,
        },
    },
};

use super::plan::{shown_document, Bounds, DocFacts};
use crate::apps::Hwnd;

/// What the handlers call (on a UIA thread): it only signals the worker.
pub(super) type Notify = Arc<dyn Fn() + Send + Sync>;

/// A UIA client with the two cache requests the watcher uses. Dropping it releases the automation object.
pub(super) struct Session {
    auto: IUIAutomation,
    /// What a handler's sender carries: nothing is read from it, the request only keeps UIA from a round trip.
    snap: IUIAutomationCacheRequest,
    /// What the shown-tab rule reads from the documents it finds.
    docs: IUIAutomationCacheRequest,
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

impl Session {
    /// The calling thread must be in the multithreaded apartment.
    pub(super) fn new() -> Result<Session> {
        // SAFETY: a plain COM creation on a thread that initialised COM.
        let auto: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)? };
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
        Ok(Session { auto, snap, docs })
    }

    /// Subscribes to the events a tab switch or a navigation raises, on the whole subtree of `hwnd`: `Name` changes
    /// (Arc's WinUI layer) and `ChildAdded` (the web contents host). Both call `notify` and nothing else.
    pub(super) fn subscribe(&self, hwnd: Hwnd, notify: &Notify) -> Result<()> {
        // SAFETY: COM calls; the handlers stay alive until `unsubscribe` (UIA holds a reference to each).
        unsafe {
            let root = self.auto.ElementFromHandle(hwnd_of(hwnd))?;
            let name: IUIAutomationPropertyChangedEventHandler = OnName(notify.clone()).into();
            self.auto.AddPropertyChangedEventHandlerNativeArray(
                &root,
                TreeScope_Subtree,
                &self.snap,
                &name,
                &[UIA_NamePropertyId],
            )?;
            let added: IUIAutomationStructureChangedEventHandler =
                OnStructure(notify.clone()).into();
            self.auto
                .AddStructureChangedEventHandler(&root, TreeScope_Subtree, &self.snap, &added)
        }
    }

    /// Removes every handler of this session.
    pub(super) fn unsubscribe(&self) {
        // SAFETY: a plain COM call; a failure (the window is gone) leaves nothing to remove.
        let _ = unsafe { self.auto.RemoveAllEventHandlers() };
    }

    /// The `Name` of the shown tab's document, or `None` when the window has no document on screen or UIA fails.
    /// About 18 ms (one cross-process search); never call it on the UI thread.
    pub(super) fn read_title(&self, hwnd: Hwnd) -> Option<String> {
        let h = hwnd_of(hwnd);
        let client = client_rect(h)?;
        // SAFETY: COM calls on objects created here; the cached reads touch no other process.
        unsafe {
            let root = self.auto.ElementFromHandle(h).ok()?;
            let cond = self
                .auto
                .CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &VARIANT::from(UIA_DocumentControlTypeId.0),
                )
                .ok()?;
            let found = root
                .FindAllBuildCache(TreeScope_Descendants, &cond, &self.docs)
                .ok()?;
            let docs: Vec<IUIAutomationElement> = (0..found.Length().ok()?)
                .filter_map(|i| found.GetElement(i).ok())
                .collect();
            let facts: Vec<DocFacts> = docs
                .iter()
                .map(|d| {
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
            docs[shown].CachedName().ok().map(|n| n.to_string())
        }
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

/// Makes the VARIANT of a property-changed event harmless to drop.
///
/// `windows` 0.62.2's shim for `IUIAutomationPropertyChangedEventHandler` (`Win32/UI/Accessibility/mod.rs`,
/// `HandlePropertyChangedEvent`, about line 14138) takes `newvalue` **by value** as an owned `VARIANT` and drops it
/// (`VariantClear`) after the handler returns, but the VARIANT is a shallow copy of UIA's own: the BSTR of a Name change
/// is then freed twice (heap corruption, exit code 0xC0000374). Overwriting the copy with `VT_EMPTY` without clearing it
/// makes the shim's drop a no-op and leaves UIA's original alone. The handler must not read it afterwards.
/// (`spikes/tab-probe/src/uia.rs` `disown`: 4 of 4 runs died before the fix, 7 of 7 finished with it.) The other
/// handlers take borrowed arguments and are not affected.
///
/// The write goes through the `&VARIANT` the shim built from its own mutable local, which the lint dislikes; the memory
/// is the shim's and writable, and nothing reads it between the call and the drop.
#[allow(invalid_reference_casting)]
fn disown(v: &VARIANT) {
    // SAFETY: `v` is the shim's by-value copy (nobody else reads it); writing without dropping is the point.
    unsafe { std::ptr::write(v as *const VARIANT as *mut VARIANT, VARIANT::default()) }
}

#[implement(IUIAutomationPropertyChangedEventHandler)]
struct OnName(Notify);

impl IUIAutomationPropertyChangedEventHandler_Impl for OnName_Impl {
    fn HandlePropertyChangedEvent(
        &self,
        _sender: Ref<'_, IUIAutomationElement>,
        _id: UIA_PROPERTY_ID,
        new: &VARIANT,
    ) -> Result<()> {
        disown(new);
        (self.0)();
        Ok(())
    }
}

#[implement(IUIAutomationStructureChangedEventHandler)]
struct OnStructure(Notify);

impl IUIAutomationStructureChangedEventHandler_Impl for OnStructure_Impl {
    fn HandleStructureChangedEvent(
        &self,
        _sender: Ref<'_, IUIAutomationElement>,
        kind: StructureChangeType,
        _runtime_id: *const SAFEARRAY,
    ) -> Result<()> {
        // A tab switch adds the new tab's content to the web contents host; the removals and reorders of a page are noise.
        if kind == StructureChangeType_ChildAdded {
            (self.0)();
        }
        Ok(())
    }
}
