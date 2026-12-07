//! `winui-watch`: Name and structure events on the sidebar and toolbar scopes only, never on the window and never on a
//! scope that holds `webContentsHost`. Handlers read cached type, class, id and name and log a hash, never a name.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::{
    core::{implement, Ref, Result},
    Win32::{System::Com::SAFEARRAY, UI::Accessibility::*},
};

use super::pick::{tainted, targets};
use super::print::{line, sig};
use super::walk::collect;
use crate::prop_handler;
use crate::sweep_run::Sig;
use crate::uia::{cached_name, label, Ctx};
use crate::win::top_windows;

struct Events {
    start: Instant,
    title: Option<u16>,
    counts: Mutex<BTreeMap<String, u32>>,
}

impl Events {
    /// One line per event: time, kind, `Type[class|id]` of the sender, its name length and hash.
    fn note(&self, kind: &str, e: Option<&IUIAutomationElement>, extra: &str) {
        let (what, mark) = match e {
            Some(e) => {
                let s = Sig::of(&cached_name(e));
                let hit = self.title.is_some_and(|h| s.len > 0 && s.hash == h);
                (
                    format!("{} name={}", label(e), sig(&s)),
                    if hit { "  <== TITLE HASH" } else { "" },
                )
            }
            None => ("no sender".to_string(), ""),
        };
        println!(
            "[{:8.3}s] {kind}{extra} {what}{mark}",
            self.start.elapsed().as_secs_f64()
        );
        let key = format!("{kind} {}", what.split(" name=").next().unwrap_or(""));
        *self.counts.lock().unwrap().entry(key).or_default() += 1;
    }
}

#[implement(IUIAutomationStructureChangedEventHandler)]
struct Structure(Arc<Events>);

impl IUIAutomationStructureChangedEventHandler_Impl for Structure_Impl {
    fn HandleStructureChangedEvent(
        &self,
        sender: Ref<'_, IUIAutomationElement>,
        kind: StructureChangeType,
        _runtime_id: *const SAFEARRAY,
    ) -> Result<()> {
        self.0
            .note("structure", sender.as_ref(), &format!(" kind={}", kind.0));
        Ok(())
    }
}

/// Subscribe Name and structure on each target element (subtree of that element only).
fn subscribe(ctx: &Ctx, scopes: &[&IUIAutomationElement], ev: &Arc<Events>) -> Result<()> {
    let name = {
        let ev = ev.clone();
        // The hand-written handler of the shell (`prop_handler`), never the generated shim.
        prop_handler::new(Box::new(move |sender, _id| ev.note("name", sender, "")))
    };
    let structure: IUIAutomationStructureChangedEventHandler = Structure(ev.clone()).into();
    for s in scopes {
        // SAFETY: COM registrations; removed with `RemoveAllEventHandlers` by the caller.
        unsafe {
            ctx.auto.AddPropertyChangedEventHandlerNativeArray(
                *s,
                TreeScope_Subtree,
                &ctx.snap,
                &name,
                &[UIA_NamePropertyId],
            )?;
            ctx.auto.AddStructureChangedEventHandler(
                *s,
                TreeScope_Subtree,
                &ctx.snap,
                &structure,
            )?;
        }
    }
    Ok(())
}

pub fn run(exe: &str, secs: u64, title: Option<u16>) -> std::result::Result<(), String> {
    let top = top_windows(exe)
        .into_iter()
        .next()
        .ok_or_else(|| format!("{exe}: no visible top-level window"))?;
    let ctx = Ctx::new().map_err(|e| e.to_string())?;
    let tree = collect(&ctx, top.hwnd).map_err(|e| e.to_string())?;
    let picked = targets(&tree.nodes);
    if picked.is_empty() {
        return Err("no sidebar or toolbar element found: nothing to subscribe on".into());
    }
    let taint = tainted(&tree.nodes);
    if let Some(&bad) = picked.iter().find(|&&i| taint[i]) {
        return Err(format!(
            "refusing to subscribe: #{bad} contains the web contents"
        ));
    }
    println!(
        "{exe}: pid {}; subscribing Name + StructureChanged (subtree) on {} scope(s), none holds {}:",
        top.pid,
        picked.len(),
        super::walk::STOP_ID
    );
    for &i in &picked {
        println!("  {}", line(i, &tree.nodes[i], None));
    }
    let ev = Arc::new(Events {
        start: Instant::now(),
        title,
        counts: Mutex::new(BTreeMap::new()),
    });
    let scopes: Vec<_> = picked.iter().map(|&i| &tree.els[i]).collect();
    subscribe(&ctx, &scopes, &ev).map_err(|e| e.to_string())?;
    println!("listening for {secs} s (no input is sent)");
    std::thread::sleep(Duration::from_secs(secs));
    // SAFETY: removes the registrations made above.
    unsafe { ctx.auto.RemoveAllEventHandlers() }.map_err(|e| e.to_string())?;
    println!("== events per kind and sender ==");
    for (k, n) in ev.counts.lock().unwrap().iter() {
        println!("{n:>5}  {k}");
    }
    Ok(())
}
