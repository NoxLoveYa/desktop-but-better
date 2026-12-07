//! Text output of the `winui` mode: one line per node, then counts and the likely title holders.

use std::collections::BTreeMap;

use super::pick::{likely, targets};
use super::walk::{show_id, Node, STOP_CLASS, STOP_ID};
use crate::sweep_run::Sig;

/// `31#a1b2` (length, hash) or `-` for an empty string.
pub(super) fn sig(s: &Sig) -> String {
    if s.len == 0 {
        "-".into()
    } else {
        format!("{}#{:04x}", s.len, s.hash)
    }
}

/// Marks of the title-hash match on a node, or an empty string.
pub(super) fn marks(n: &Node, title: Option<u16>) -> String {
    let Some(h) = title else {
        return String::new();
    };
    let mut m = String::new();
    for (s, what) in [
        (&n.name, "name"),
        (&n.status, "ItemStatus"),
        (&n.help, "HelpText"),
    ] {
        if s.len > 0 && s.hash == h {
            m += &format!("  <== TITLE HASH in {what}");
        }
    }
    m
}

fn state_flags(n: &Node) -> String {
    let b = |v: bool| if v { 'T' } else { 'f' };
    let legacy = n
        .legacy
        .map_or("-".to_string(), |(s, r)| format!("st:{s:#x},role:{r:#x}"));
    let sel = n.sel.map_or("-".to_string(), |s| s.to_string());
    let toggle = n.toggle.map_or("-".to_string(), |t| t.to_string());
    format!(
        "off={} focus={} focusable={} enabled={} status={} help={} legacy={legacy} sel={sel} toggle={toggle} rect=({},{},{},{})",
        b(n.offscreen),
        b(n.focus),
        b(n.focusable),
        b(n.enabled),
        sig(&n.status),
        sig(&n.help),
        n.rect.0,
        n.rect.1,
        n.rect.2,
        n.rect.3
    )
}

/// One line for a node: `#index d<depth> Type[class|id] name=.. flags`.
pub(super) fn line(i: usize, n: &Node, title: Option<u16>) -> String {
    let head = format!(
        "{}#{i} d{} {}[{}|{}]",
        "  ".repeat(n.depth.min(24)),
        n.depth,
        n.ty,
        n.class,
        show_id(&n.id)
    );
    if n.stop {
        return format!("{head}  STOP: not entered, nothing else read");
    }
    format!(
        "{head} name={} {}{}",
        sig(&n.name),
        state_flags(n),
        marks(n, title)
    )
}

fn counted(nodes: &[Node], key: fn(&Node) -> String, top: usize) -> String {
    let mut m: BTreeMap<String, usize> = BTreeMap::new();
    for n in nodes {
        *m.entry(key(n)).or_default() += 1;
    }
    let mut v: Vec<_> = m.into_iter().collect();
    v.sort_by_key(|(k, c)| (std::cmp::Reverse(*c), k.clone()));
    v.truncate(top);
    v.iter()
        .map(|(k, c)| format!("{k}={c}"))
        .collect::<Vec<_>>()
        .join("  ")
}

/// Shape of the native layer: counts, stops, the watch targets and the likely title holders.
pub(super) fn summary(nodes: &[Node], title: Option<u16>) {
    let stops: Vec<_> = nodes.iter().filter(|n| n.stop).collect();
    println!(
        "== summary: {} nodes, {} stops ({STOP_ID} or {STOP_CLASS}) ==",
        nodes.len(),
        stops.len()
    );
    println!("per ControlType: {}", counted(nodes, |n| n.ty.clone(), 40));
    println!(
        "per ClassName:   {}",
        counted(nodes, |n| n.class.clone(), 25)
    );
    println!(
        "per depth:       {}",
        counted(nodes, |n| format!("d{}", n.depth), 40)
    );
    println!("named {}, with ItemStatus {}, with HelpText {}, SelectionItem {}, Toggle {}, LegacyIAccessible {}",
        nodes.iter().filter(|n| n.name.len > 0).count(),
        nodes.iter().filter(|n| n.status.len > 0).count(),
        nodes.iter().filter(|n| n.help.len > 0).count(),
        nodes.iter().filter(|n| n.sel.is_some()).count(),
        nodes.iter().filter(|n| n.toggle.is_some()).count(),
        nodes.iter().filter(|n| n.legacy.is_some()).count(),
    );
    if let Some(h) = title {
        let hits = nodes
            .iter()
            .filter(|n| {
                [&n.name, &n.status, &n.help]
                    .iter()
                    .any(|s| s.len > 0 && s.hash == h)
            })
            .count();
        println!("title hash {h:04x}: {hits} element(s) match");
    }
    let t = targets(nodes);
    println!(
        "watch targets (subscription scopes of `winui-watch`): {}",
        if t.is_empty() {
            "none".into()
        } else {
            t.iter()
                .map(|&i| {
                    format!(
                        "#{i} {}[{}|{}]",
                        nodes[i].ty,
                        nodes[i].class,
                        show_id(&nodes[i].id)
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        }
    );
    println!("== 20 elements most likely to hold a title ==");
    for (i, score, why) in likely(nodes, title, 20) {
        println!(
            "score {score:>3}  {}\n          {}",
            line(i, &nodes[i], None),
            why.join("; ")
        );
    }
}
