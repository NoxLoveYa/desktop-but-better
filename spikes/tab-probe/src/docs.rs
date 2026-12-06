//! `docs <exe>` mode and the "shown tab" rule: Arc keeps several web documents in its tree (hidden tabs, pre-renders), so
//! `FindFirst(Document)` can return one that is not on screen. The shown tab is the Document that is not offscreen and has
//! the largest area inside the window's client rect. Read only; names are printed as length plus a 4-char hash.

use windows::{
    core::Result,
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Gdi::ClientToScreen,
        System::Variant::VARIANT,
        UI::{Accessibility::*, WindowsAndMessaging::GetClientRect},
    },
};

use crate::sweep_run::Sig;
use crate::uia::{cached_name, label, Ctx};
use crate::win::top_windows;

/// The window's client rect in screen coordinates (the process is per-monitor DPI aware, like UIA's rectangles).
pub fn client_rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    let mut p = POINT::default();
    // SAFETY: plain queries on a window handle; a failure leaves the empty rect.
    unsafe {
        if GetClientRect(hwnd, &mut r).is_err() || !ClientToScreen(hwnd, &mut p).as_bool() {
            return RECT::default();
        }
    }
    RECT {
        left: p.x,
        top: p.y,
        right: p.x + r.right,
        bottom: p.y + r.bottom,
    }
}

fn area(r: &RECT) -> i64 {
    (r.right - r.left).max(0) as i64 * (r.bottom - r.top).max(0) as i64
}

fn intersect(a: &RECT, b: &RECT) -> RECT {
    RECT {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    }
}

/// Facts of one element read from the full cache.
struct Facts {
    offscreen: bool,
    rect: RECT,
    visible: i64,
}

fn facts(e: &IUIAutomationElement, client: &RECT) -> Facts {
    // SAFETY: cached reads (no cross-process call).
    let (offscreen, rect) = unsafe {
        (
            e.CachedIsOffscreen().is_ok_and(|b| b.as_bool()),
            e.CachedBoundingRectangle().unwrap_or_default(),
        )
    };
    Facts {
        offscreen,
        rect,
        visible: area(&intersect(&rect, client)),
    }
}

/// Every descendant of `root` with the given control type, with the full cache.
fn all_of_type(
    ctx: &Ctx,
    root: &IUIAutomationElement,
    ty: UIA_CONTROLTYPE_ID,
) -> Vec<IUIAutomationElement> {
    // SAFETY: plain COM calls.
    unsafe {
        let Ok(cond) = ctx
            .auto
            .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(ty.0))
        else {
            return Vec::new();
        };
        collect(root.FindAllBuildCache(TreeScope_Descendants, &cond, &ctx.full))
    }
}

fn collect(found: Result<IUIAutomationElementArray>) -> Vec<IUIAutomationElement> {
    let Ok(arr) = found else { return Vec::new() };
    // SAFETY: plain COM calls on the array.
    unsafe {
        (0..arr.Length().unwrap_or(0))
            .filter_map(|i| arr.GetElement(i).ok())
            .collect()
    }
}

/// The shown tab's Document: not offscreen, the largest visible area inside `client`. `None` when no Document is on
/// screen.
pub fn shown_document(
    ctx: &Ctx,
    root: &IUIAutomationElement,
    client: &RECT,
) -> Option<IUIAutomationElement> {
    all_of_type(ctx, root, UIA_DocumentControlTypeId)
        .into_iter()
        .map(|d| (facts(&d, client), d))
        .filter(|(f, _)| !f.offscreen && f.visible > 0)
        .max_by_key(|(f, _)| f.visible)
        .map(|(_, d)| d)
}

/// `Type[class|id] > ...` from the window root down to `e`, and the depth of `e` (the root is depth 0).
fn path_of(ctx: &Ctx, root: &IUIAutomationElement, e: &IUIAutomationElement) -> (usize, String) {
    let mut chain = vec![label(e)];
    let mut cur = e.clone();
    // SAFETY: walker and comparison calls on live references.
    unsafe {
        // Raw view: the web document is hosted and has no parent in the control view.
        let Ok(walker) = ctx.auto.RawViewWalker() else {
            return (0, chain.join(" > "));
        };
        while chain.len() < 40 {
            if ctx
                .auto
                .CompareElements(&cur, root)
                .is_ok_and(|b| b.as_bool())
            {
                break;
            }
            let Ok(parent) = walker.GetParentElementBuildCache(&cur, &ctx.full) else {
                chain.push("<no parent>".into());
                break;
            };
            chain.push(label(&parent));
            cur = parent;
        }
    }
    chain.reverse();
    (chain.len() - 1, chain.join(" > "))
}

fn print_one(
    ctx: &Ctx,
    root: &IUIAutomationElement,
    e: &IUIAutomationElement,
    client: &RECT,
    with_name: bool,
) {
    let f = facts(e, client);
    let (depth, path) = path_of(ctx, root, e);
    let name = if with_name {
        format!(" name: {}", Sig::of(&cached_name(e)))
    } else {
        String::new()
    };
    println!(
        "  depth {depth} offscreen={} rect=({},{})-({},{}) visible_area={} intersects_client={}{name}\n    {path}",
        f.offscreen,
        f.rect.left,
        f.rect.top,
        f.rect.right,
        f.rect.bottom,
        f.visible,
        f.visible > 0
    );
}

/// `docs <exe>`: every Document and every `webContentsHost` of the biggest window, then the shown-tab choice.
pub fn run(exe: &str) -> std::result::Result<(), String> {
    let top = top_windows(exe)
        .into_iter()
        .next()
        .ok_or_else(|| format!("{exe}: no visible top-level window"))?;
    let ctx = Ctx::new().map_err(|e| e.to_string())?;
    let client = client_rect(top.hwnd);
    println!(
        "{exe}: pid {} window class {}, client rect ({},{})-({},{})",
        top.pid, top.class, client.left, client.top, client.right, client.bottom
    );
    println!(
        "window title (HWND text): {}",
        Sig::of(&crate::win::window_title(top.hwnd))
    );
    let root = ctx.root(top.hwnd).map_err(|e| e.to_string())?;
    let docs = all_of_type(&ctx, &root, UIA_DocumentControlTypeId);
    println!("== Document elements: {} ==", docs.len());
    for d in &docs {
        print_one(&ctx, &root, d, &client, true);
    }
    // SAFETY: plain COM calls.
    let hosts = unsafe {
        ctx.auto
            .CreatePropertyCondition(
                UIA_AutomationIdPropertyId,
                &VARIANT::from("webContentsHost"),
            )
            .map(|c| collect(root.FindAllBuildCache(TreeScope_Descendants, &c, &ctx.full)))
            .unwrap_or_default()
    };
    println!("== webContentsHost elements: {} ==", hosts.len());
    for h in &hosts {
        print_one(&ctx, &root, h, &client, false);
    }
    match shown_document(&ctx, &root, &client) {
        Some(d) => println!("== shown tab: {} ==", Sig::of(&cached_name(&d))),
        None => println!("== shown tab: none =="),
    }
    Ok(())
}
