//! The native-layer walk: a control-view `TreeWalker` that never enters the web contents.
//!
//! An element is a stop (recorded, never read beyond its type, class and id, never descended into) when its
//! AutomationId is `webContentsHost` or its ClassName is `Chrome_RenderWidgetHostHWND`. Navigation uses a cache request
//! of type, class and id only; the other properties (Name included) are fetched after the stop check, so nothing of a
//! stop element beyond those three is ever read. No `FindAll`, no `Descendants` scope, no VARIANT: the typed getters and
//! the typed pattern interfaces only.

use windows::{core::Result, Win32::Foundation::HWND, Win32::UI::Accessibility::*};

use crate::sweep_run::Sig;
use crate::uia::{ctl_name, Ctx};
use crate::win::mask;

pub(super) const STOP_ID: &str = "webContentsHost";
pub(super) const STOP_CLASS: &str = "Chrome_RenderWidgetHostHWND";
const MAX_DEPTH: usize = 24;
const MAX_NODES: usize = 4000;

/// Everything printed about one element. Names, status and help text are only a length and a hash.
#[derive(Clone)]
pub(super) struct Node {
    pub(super) depth: usize,
    pub(super) parent: Option<usize>,
    pub(super) ty: String,
    pub(super) class: String,
    pub(super) id: String,
    /// The walk stopped here and read nothing else.
    pub(super) stop: bool,
    pub(super) name: Sig,
    pub(super) offscreen: bool,
    pub(super) focus: bool,
    pub(super) focusable: bool,
    pub(super) enabled: bool,
    pub(super) status: Sig,
    pub(super) help: Sig,
    /// LegacyIAccessible (state, role) when the pattern is there.
    pub(super) legacy: Option<(u32, u32)>,
    /// `Some(IsSelected)` when SelectionItem is supported.
    pub(super) sel: Option<bool>,
    /// `Some(ToggleState)` when Toggle is supported.
    pub(super) toggle: Option<i32>,
    /// left, top, right, bottom.
    pub(super) rect: (i32, i32, i32, i32),
}

impl Node {
    pub(super) fn blank(
        depth: usize,
        parent: Option<usize>,
        ty: &str,
        class: &str,
        id: &str,
    ) -> Self {
        Node {
            depth,
            parent,
            ty: ty.into(),
            class: class.into(),
            id: id.into(),
            stop: false,
            name: Sig::of(""),
            offscreen: false,
            focus: false,
            focusable: false,
            enabled: true,
            status: Sig::of(""),
            help: Sig::of(""),
            legacy: None,
            sel: None,
            toggle: None,
            rect: (0, 0, 0, 0),
        }
    }
}

/// The nodes and, at the same index, the live element of each (full cache), to subscribe on.
pub(super) struct Tree {
    pub(super) nodes: Vec<Node>,
    pub(super) els: Vec<IUIAutomationElement>,
}

struct Caches {
    /// Type, class, id: enough to decide whether to stop.
    nav: IUIAutomationCacheRequest,
    /// Everything printed, fetched only for elements that are not stops.
    facts: IUIAutomationCacheRequest,
}

fn caches(auto: &IUIAutomation) -> Result<Caches> {
    let make = |props: &[UIA_PROPERTY_ID]| -> Result<IUIAutomationCacheRequest> {
        // SAFETY: COM calls on a cache request this closure owns.
        unsafe {
            let c = auto.CreateCacheRequest()?;
            for p in props {
                c.AddProperty(*p)?;
            }
            c.SetTreeScope(TreeScope_Element)?;
            c.SetAutomationElementMode(AutomationElementMode_Full)?;
            Ok(c)
        }
    };
    let ids = [
        UIA_ControlTypePropertyId,
        UIA_ClassNamePropertyId,
        UIA_AutomationIdPropertyId,
    ];
    let mut all = ids.to_vec();
    all.extend([
        UIA_NamePropertyId,
        UIA_IsOffscreenPropertyId,
        UIA_HasKeyboardFocusPropertyId,
        UIA_IsKeyboardFocusablePropertyId,
        UIA_IsEnabledPropertyId,
        UIA_ItemStatusPropertyId,
        UIA_HelpTextPropertyId,
        UIA_BoundingRectanglePropertyId,
    ]);
    Ok(Caches {
        nav: make(&ids)?,
        facts: make(&all)?,
    })
}

fn bstr_sig(r: Result<windows::core::BSTR>) -> Sig {
    Sig::of(&r.map(|b| b.to_string()).unwrap_or_default())
}

/// Facts of a non-stop element from its facts cache, plus the three typed pattern reads.
fn read(
    e: &IUIAutomationElement,
    depth: usize,
    parent: Option<usize>,
    ids: (&str, &str, &str),
) -> Node {
    let mut n = Node::blank(depth, parent, ids.0, ids.1, ids.2);
    // SAFETY: cached reads, and typed pattern interfaces on a live reference; no VARIANT is read.
    unsafe {
        n.name = bstr_sig(e.CachedName());
        n.offscreen = e.CachedIsOffscreen().is_ok_and(|b| b.as_bool());
        n.focus = e.CachedHasKeyboardFocus().is_ok_and(|b| b.as_bool());
        n.focusable = e.CachedIsKeyboardFocusable().is_ok_and(|b| b.as_bool());
        n.enabled = e.CachedIsEnabled().is_ok_and(|b| b.as_bool());
        n.status = bstr_sig(e.CachedItemStatus());
        n.help = bstr_sig(e.CachedHelpText());
        let r = e.CachedBoundingRectangle().unwrap_or_default();
        n.rect = (r.left, r.top, r.right, r.bottom);
        n.legacy = e
            .GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
                UIA_LegacyIAccessiblePatternId,
            )
            .ok()
            .and_then(|p| Some((p.CurrentState().ok()?, p.CurrentRole().ok()?)));
        // The typed getter, never `GetCachedPropertyValue`.
        n.sel = e
            .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
            .ok()
            .map(|p| p.CurrentIsSelected().is_ok_and(|b| b.as_bool()));
        n.toggle = e
            .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
            .ok()
            .and_then(|p| p.CurrentToggleState().ok())
            .map(|s| s.0);
    }
    n
}

/// Type, class and id of an element from the navigation cache (id masked and cut).
fn ids_of(e: &IUIAutomationElement) -> (String, String, String) {
    // SAFETY: cached reads.
    unsafe {
        let ty = e.CachedControlType().map(ctl_name).unwrap_or_default();
        let class = e
            .CachedClassName()
            .map(|b| b.to_string())
            .unwrap_or_default();
        let id = e
            .CachedAutomationId()
            .map(|b| b.to_string())
            .unwrap_or_default();
        (ty, class, id)
    }
}

fn visit(
    w: &IUIAutomationTreeWalker,
    c: &Caches,
    nav: &IUIAutomationElement,
    depth: usize,
    parent: Option<usize>,
    t: &mut Tree,
) {
    let (ty, class, id) = ids_of(nav);
    let idx = t.nodes.len();
    if class == STOP_CLASS || id == STOP_ID {
        let mut n = Node::blank(depth, parent, &ty, &class, &id);
        n.stop = true;
        t.nodes.push(n);
        t.els.push(nav.clone());
        return;
    }
    // SAFETY: COM call on a live reference.
    let Ok(e) = (unsafe { nav.BuildUpdatedCache(&c.facts) }) else {
        return;
    };
    t.nodes.push(read(&e, depth, parent, (&ty, &class, &id)));
    t.els.push(e.clone());
    if depth >= MAX_DEPTH || t.nodes.len() >= MAX_NODES {
        return;
    }
    // SAFETY: walker calls on live references.
    let mut child = unsafe { w.GetFirstChildElementBuildCache(&e, &c.nav) }.ok();
    while let Some(ch) = child {
        visit(w, c, &ch, depth + 1, Some(idx), t);
        // SAFETY: as above. The next sibling of a stop is asked of the stop's parent, not of the web contents.
        child = unsafe { w.GetNextSiblingElementBuildCache(&ch, &c.nav) }.ok();
    }
}

/// Walk the control view of `hwnd`'s window, stops included, in document order.
pub(super) fn collect(ctx: &Ctx, hwnd: HWND) -> Result<Tree> {
    let c = caches(&ctx.auto)?;
    // SAFETY: plain COM calls.
    let (root, walker) = unsafe {
        (
            ctx.auto.ElementFromHandleBuildCache(hwnd, &c.nav)?,
            ctx.auto.ControlViewWalker()?,
        )
    };
    let mut t = Tree {
        nodes: Vec::new(),
        els: Vec::new(),
    };
    visit(&walker, &c, &root, 0, None, &mut t);
    Ok(t)
}

/// `id` as printed: masked like every printed string, cut to 40 chars.
pub(super) fn show_id(id: &str) -> String {
    mask(id).chars().take(40).collect()
}
