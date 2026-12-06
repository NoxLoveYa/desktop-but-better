//! UI Automation client: context, bounded tree dump (structure only), cold and warm find timings.

use std::collections::BTreeMap;
use std::time::Instant;

use windows::{
    core::Result,
    Win32::{
        Foundation::HWND,
        System::Com::{
            CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
        },
        System::Variant::VARIANT,
        UI::Accessibility::*,
    },
};

use crate::win::mask;

pub struct Ctx {
    pub auto: IUIAutomation,
    /// Full cache (live references, to walk and find).
    pub full: IUIAutomationCacheRequest,
    /// Snapshot cache (no live reference): what an event handler reads without a cross-process call.
    pub snap: IUIAutomationCacheRequest,
}

fn cache(
    auto: &IUIAutomation,
    mode: AutomationElementMode,
    geometry: bool,
) -> Result<IUIAutomationCacheRequest> {
    // SAFETY: COM calls on objects this function owns.
    unsafe {
        let c = auto.CreateCacheRequest()?;
        for p in [
            UIA_ControlTypePropertyId,
            UIA_ClassNamePropertyId,
            UIA_AutomationIdPropertyId,
            UIA_NamePropertyId,
            UIA_ProcessIdPropertyId,
            UIA_SelectionItemIsSelectedPropertyId,
            UIA_IsSelectionItemPatternAvailablePropertyId,
        ] {
            c.AddProperty(p)?;
        }
        if geometry {
            // The shown-tab rule reads these from found elements (`docs`).
            c.AddProperty(UIA_IsOffscreenPropertyId)?;
            c.AddProperty(UIA_BoundingRectanglePropertyId)?;
        }
        c.SetTreeScope(TreeScope_Element)?;
        c.SetAutomationElementMode(mode)?;
        Ok(c)
    }
}

impl Ctx {
    /// COM in the multithreaded apartment: UIA client calls never touch a UI thread's message loop.
    pub fn new() -> Result<Self> {
        // SAFETY: first COM call of this thread.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let auto: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let full = cache(&auto, AutomationElementMode_Full, true)?;
            let snap = cache(&auto, AutomationElementMode_None, false)?;
            Ok(Ctx { auto, full, snap })
        }
    }

    pub fn root(&self, hwnd: HWND) -> Result<IUIAutomationElement> {
        // SAFETY: plain COM call.
        unsafe { self.auto.ElementFromHandleBuildCache(hwnd, &self.full) }
    }

    /// First descendant that is selected and has control type `ctl`, with the full cache.
    pub fn find_selected(
        &self,
        root: &IUIAutomationElement,
        ctl: UIA_CONTROLTYPE_ID,
    ) -> Option<IUIAutomationElement> {
        // SAFETY: plain COM calls.
        unsafe {
            let sel = self
                .auto
                .CreatePropertyCondition(
                    UIA_SelectionItemIsSelectedPropertyId,
                    &VARIANT::from(true),
                )
                .ok()?;
            let ty = self
                .auto
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(ctl.0))
                .ok()?;
            let both = self.auto.CreateAndCondition(&sel, &ty).ok()?;
            root.FindFirstBuildCache(TreeScope_Descendants, &both, &self.full)
                .ok()
        }
    }

    /// First descendant of control type `ctl`.
    pub fn find_type(
        &self,
        root: &IUIAutomationElement,
        ctl: UIA_CONTROLTYPE_ID,
    ) -> Option<IUIAutomationElement> {
        // SAFETY: plain COM calls.
        unsafe {
            let ty = self
                .auto
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(ctl.0))
                .ok()?;
            root.FindFirstBuildCache(TreeScope_Descendants, &ty, &self.full)
                .ok()
        }
    }
}

// The windows crate names its control type constants in CamelCase; a `match` on them is what we want here.
#[allow(non_upper_case_globals)]
pub fn ctl_name(id: UIA_CONTROLTYPE_ID) -> String {
    let n = match id {
        UIA_ButtonControlTypeId => "Button",
        UIA_EditControlTypeId => "Edit",
        UIA_HyperlinkControlTypeId => "Hyperlink",
        UIA_ImageControlTypeId => "Image",
        UIA_ListItemControlTypeId => "ListItem",
        UIA_ListControlTypeId => "List",
        UIA_MenuItemControlTypeId => "MenuItem",
        UIA_TabControlTypeId => "Tab",
        UIA_TabItemControlTypeId => "TabItem",
        UIA_TextControlTypeId => "Text",
        UIA_ToolBarControlTypeId => "ToolBar",
        UIA_TreeControlTypeId => "Tree",
        UIA_TreeItemControlTypeId => "TreeItem",
        UIA_CustomControlTypeId => "Custom",
        UIA_GroupControlTypeId => "Group",
        UIA_DocumentControlTypeId => "Document",
        UIA_WindowControlTypeId => "Window",
        UIA_PaneControlTypeId => "Pane",
        UIA_TitleBarControlTypeId => "TitleBar",
        UIA_SplitButtonControlTypeId => "SplitButton",
        UIA_RadioButtonControlTypeId => "RadioButton",
        UIA_CheckBoxControlTypeId => "CheckBox",
        UIA_ComboBoxControlTypeId => "ComboBox",
        UIA_MenuControlTypeId => "Menu",
        UIA_MenuBarControlTypeId => "MenuBar",
        other => return format!("ct{}", other.0),
    };
    n.to_string()
}

/// `Type[class|automationId]` of an element read from its cache: no names.
pub fn label(e: &IUIAutomationElement) -> String {
    // SAFETY: cached reads (no cross-process call).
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
        let id: String = mask(&id).chars().take(24).collect();
        format!("{ty}[{class}|{id}]")
    }
}

/// Make the VARIANT of a property-changed event harmless to drop.
///
/// `windows` 0.62's shim for `IUIAutomationPropertyChangedEventHandler` receives `newValue` **by value** as an owned
/// `VARIANT` and drops it (`VariantClear`) after our handler returns, but the VARIANT is a shallow copy of UIA's own:
/// the BSTR of a Name change, the SAFEARRAY of a BoundingRectangle or Selection change are then freed twice (heap
/// corruption, 0xC0000374, within minutes on a busy tree). Overwriting the copy with VT_EMPTY, without clearing it,
/// leaves UIA's original untouched and makes the shim's drop a no-op. The handler must not read it afterwards.
///
/// The write goes through a `&VARIANT` the shim built from its own mutable local (`transmute(&newvalue)`), which the
/// lint rightly dislikes; the memory is the shim's and writable, and nothing reads it between the call and the drop.
#[allow(invalid_reference_casting)]
pub fn disown(v: &VARIANT) {
    // SAFETY: `v` is the shim's by-value copy (nobody else reads it); writing without dropping is the point.
    unsafe { std::ptr::write(v as *const VARIANT as *mut VARIANT, VARIANT::default()) }
}

pub fn is_selected(e: &IUIAutomationElement) -> bool {
    // SAFETY: cached read.
    unsafe {
        e.GetCachedPropertyValue(UIA_SelectionItemIsSelectedPropertyId)
            .ok()
            .and_then(|v| bool::try_from(&v).ok())
            .unwrap_or(false)
    }
}

pub fn cached_name(e: &IUIAutomationElement) -> String {
    // SAFETY: cached read.
    unsafe { e.CachedName().map(|b| b.to_string()).unwrap_or_default() }
}

#[cfg(test)]
mod tests;

#[derive(Default)]
struct Stats {
    nodes: usize,
    by_depth: BTreeMap<usize, usize>,
    by_label: BTreeMap<String, usize>,
    selected: Vec<(String, String)>,
    documents: Vec<(String, usize)>,
    doc_name: Option<String>,
    /// Sidebar Text nodes: (total, equal to the document name, document name starts with it, it starts with the
    /// document name).
    sidebar: (u32, u32, u32, u32),
}

/// `TREE_PRINT=<depth>` also prints each node down to that depth (outside the web document): label, name length,
/// whether it supports SelectionItem, and whether it is selected. Never the name.
fn print_depth() -> Option<usize> {
    std::env::var("TREE_PRINT")
        .ok()
        .and_then(|s| s.parse().ok())
}

const MAX_DEPTH: usize = 16;
const MAX_NODES: usize = 8000;

fn walk(
    ctx: &Ctx,
    w: &IUIAutomationTreeWalker,
    e: &IUIAutomationElement,
    path: &mut Vec<String>,
    st: &mut Stats,
) {
    st.nodes += 1;
    let depth = path.len();
    *st.by_depth.entry(depth).or_default() += 1;
    let l = label(e);
    // Structure labels without ids, to keep the histogram short.
    let short = l.split('|').next().unwrap_or("").to_string() + "]";
    *st.by_label.entry(short).or_default() += 1;
    let in_doc = path.iter().any(|p| p.starts_with("Document["));
    if print_depth().is_some_and(|d| depth <= d) && !in_doc {
        // SAFETY: cached read.
        let si = unsafe { e.GetCachedPropertyValue(UIA_IsSelectionItemPatternAvailablePropertyId) }
            .ok()
            .and_then(|v| bool::try_from(&v).ok())
            .unwrap_or(false);
        let n = cached_name(e).chars().count();
        println!(
            "{}{l} name_len={n} selection_item={si} selected={}",
            "  ".repeat(depth),
            is_selected(e)
        );
    }
    path.push(l);
    if is_selected(e) && st.selected.len() < 12 {
        st.selected.push((path.join(" > "), mask(&cached_name(e))));
    }
    // SAFETY: cached read.
    if unsafe { e.CachedControlType() } == Ok(UIA_DocumentControlTypeId) && st.documents.len() < 6 {
        st.documents
            .push((path.join(" > "), cached_name(e).chars().count()));
    }
    let me = path.last().cloned().unwrap_or_default();
    if me.starts_with("Document[|RootWebArea") && st.doc_name.is_none() {
        st.doc_name = Some(cached_name(e));
    }
    if me.starts_with("Text[") && path.iter().any(|p| p.contains("|sidebarAllTabList")) {
        if let Some(d) = &st.doc_name {
            let n = cached_name(e);
            st.sidebar.0 += 1;
            st.sidebar.1 += (&n == d) as u32;
            st.sidebar.2 += (&n != d && !n.is_empty() && d.starts_with(&n)) as u32;
            st.sidebar.3 += (&n != d && n.starts_with(d.as_str())) as u32;
        }
    }
    if depth < MAX_DEPTH && st.nodes < MAX_NODES {
        // SAFETY: walker calls on live references from the full cache.
        let mut child = unsafe { w.GetFirstChildElementBuildCache(e, &ctx.full) }.ok();
        while let Some(c) = child {
            walk(ctx, w, &c, path, st);
            // SAFETY: as above.
            child = unsafe { w.GetNextSiblingElementBuildCache(&c, &ctx.full) }.ok();
        }
    }
    path.pop();
}

/// Print the structure of the window's UIA tree (control types, classes, ids, depth, counts) and the names of the
/// selected items only.
pub fn dump(ctx: &Ctx, hwnd: HWND) -> Result<()> {
    let t = Instant::now();
    let root = ctx.root(hwnd)?;
    let t_root = t.elapsed();
    // SAFETY: plain COM call.
    let walker = unsafe { ctx.auto.ControlViewWalker()? };
    let mut st = Stats::default();
    walk(ctx, &walker, &root, &mut Vec::new(), &mut st);
    println!(
        "root {:?}, walk {:?}, nodes {} (caps: depth {MAX_DEPTH}, nodes {MAX_NODES})",
        t_root,
        t.elapsed(),
        st.nodes
    );
    println!("nodes per depth: {:?}", st.by_depth);
    let mut top: Vec<_> = st.by_label.iter().collect();
    top.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
    println!("top Type[class]: {:?}", &top[..top.len().min(25)]);
    println!(
        "sidebar tab-list Text nodes {}: equal to the document name {}, document name starts with it {}, it starts with the document name {}",
        st.sidebar.0, st.sidebar.1, st.sidebar.2, st.sidebar.3
    );
    for (p, n) in &st.selected {
        println!(
            "SELECTED  depth {}  name={n:?}\n    {p}",
            p.matches(" > ").count()
        );
    }
    for (p, n) in &st.documents {
        println!(
            "DOCUMENT  name_len={n}  depth {}\n    {p}",
            p.matches(" > ").count()
        );
    }
    Ok(())
}

/// Arc: the document under `webContentsHost`, found by AutomationId first (a smaller search than the whole window).
fn find_scoped(ctx: &Ctx, root: &IUIAutomationElement) -> Option<IUIAutomationElement> {
    // SAFETY: plain COM calls.
    unsafe {
        let id = ctx
            .auto
            .CreatePropertyCondition(
                UIA_AutomationIdPropertyId,
                &VARIANT::from("webContentsHost"),
            )
            .ok()?;
        let host = root
            .FindFirstBuildCache(TreeScope_Descendants, &id, &ctx.full)
            .ok()?;
        ctx.find_type(&host, UIA_DocumentControlTypeId)
    }
}

/// Relation of the document's name to the sidebar tab titles (counts only; the sidebar names stay unprinted).
fn compare_sidebar(ctx: &Ctx, root: &IUIAutomationElement, doc_name: &str) {
    // SAFETY: plain COM calls.
    unsafe {
        let Ok(id) = ctx.auto.CreatePropertyCondition(
            UIA_AutomationIdPropertyId,
            &VARIANT::from("sidebarAllTabList"),
        ) else {
            return;
        };
        let Ok(lists) = root.FindAllBuildCache(TreeScope_Descendants, &id, &ctx.full) else {
            return;
        };
        let Ok(text) = ctx.auto.CreatePropertyCondition(
            UIA_ControlTypePropertyId,
            &VARIANT::from(UIA_TextControlTypeId.0),
        ) else {
            return;
        };
        let (mut texts, mut eq, mut doc_prefix, mut side_prefix) = (0, 0, 0, 0);
        for i in 0..lists.Length().unwrap_or(0) {
            let Ok(l) = lists.GetElement(i) else { continue };
            let Ok(all) = l.FindAllBuildCache(TreeScope_Descendants, &text, &ctx.full) else {
                continue;
            };
            for j in 0..all.Length().unwrap_or(0) {
                let Ok(t) = all.GetElement(j) else { continue };
                let n = cached_name(&t);
                texts += 1;
                eq += (n == doc_name) as u32;
                doc_prefix += (n != doc_name && !n.is_empty() && doc_name.starts_with(&n)) as u32;
                side_prefix += (n != doc_name && n.starts_with(doc_name)) as u32;
            }
        }
        println!("sidebar Text elements {texts}: equal to document name {eq}, strict prefix of it {doc_prefix}, extend it {side_prefix}");
    }
}

/// Time `CurrentName` reads on a held reference (one cross-process call each).
fn time_reads(e: &IUIAutomationElement) {
    let mut v: Vec<f64> = (0..20)
        .map(|_| {
            let t = Instant::now();
            // SAFETY: live reference from the full cache.
            let _ = unsafe { e.CurrentName() };
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    println!(
        "CurrentName on a held reference: median {:.2} ms, max {:.2} ms",
        median(&mut v),
        v[v.len() - 1]
    );
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

/// Time the first (cold) find and the median of five warm ones, for each candidate element.
pub fn find_timing(ctx: &Ctx, hwnd: HWND) -> Result<()> {
    let t = Instant::now();
    let root = ctx.root(hwnd)?;
    println!(
        "ElementFromHandleBuildCache (cold, first UIA call on the window): {:?}",
        t.elapsed()
    );
    type Finder = fn(&Ctx, &IUIAutomationElement) -> Option<IUIAutomationElement>;
    let cands: [(&str, Finder); 3] = [
        ("selected TabItem", |c, r| {
            c.find_selected(r, UIA_TabItemControlTypeId)
        }),
        ("selected ListItem", |c, r| {
            c.find_selected(r, UIA_ListItemControlTypeId)
        }),
        ("first Document", |c, r| {
            c.find_type(r, UIA_DocumentControlTypeId)
        }),
    ];
    let doc = ctx.find_type(&root, UIA_DocumentControlTypeId);
    if let Some(d) = &doc {
        println!(
            "active document name (the active tab): {:?} at {}",
            mask(&cached_name(d)),
            label(d)
        );
        compare_sidebar(ctx, &root, &cached_name(d));
        time_reads(d);
    }
    let scoped: Finder = find_scoped;
    let cands: [(&str, Finder); 4] = [
        cands[0],
        cands[1],
        cands[2],
        ("webContentsHost then Document", scoped),
    ];
    for (name, f) in cands {
        let t = Instant::now();
        let first = f(ctx, &root);
        let cold = t.elapsed();
        let mut warm: Vec<f64> = (0..5)
            .map(|_| {
                let t = Instant::now();
                let _ = f(ctx, &root);
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        let shown = match (&first, name) {
            (None, _) => "not found".to_string(),
            (Some(e), "first Document" | "webContentsHost then Document") => {
                format!("found, name_len={}", cached_name(e).chars().count())
            }
            (Some(e), _) => format!("found, name={:?} at {}", mask(&cached_name(e)), label(e)),
        };
        println!(
            "{name}: cold {:.1} ms, warm median {:.1} ms; {shown}",
            cold.as_secs_f64() * 1000.0,
            median(&mut warm)
        );
    }
    Ok(())
}
