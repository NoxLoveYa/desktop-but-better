//! Pure choices over the walked nodes: which elements may carry a subscription, and which ones look like a title.

use std::collections::BTreeMap;

use super::walk::Node;

/// `true` for every stop and every ancestor of one: a subscription scope on such a node would contain web contents.
pub(super) fn tainted(nodes: &[Node]) -> Vec<bool> {
    let mut t = vec![false; nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        if n.stop {
            let mut cur = Some(i);
            while let Some(c) = cur {
                t[c] = true;
                cur = nodes[c].parent;
            }
        }
    }
    t
}

/// Indices from the root down to `i`.
fn chain(nodes: &[Node], i: usize) -> Vec<usize> {
    let mut v = vec![i];
    while let Some(p) = nodes[*v.last().unwrap_or(&i)].parent {
        v.push(p);
    }
    v.reverse();
    v
}

/// Deepest node that is an ancestor-or-self of every one of `members`.
fn lowest_common(nodes: &[Node], members: &[usize]) -> Option<usize> {
    let mut common = chain(nodes, *members.first()?);
    for &m in &members[1..] {
        let c = chain(nodes, m);
        let same = common.iter().zip(&c).take_while(|(a, b)| a == b).count();
        common.truncate(same);
    }
    common.last().copied()
}

fn is_sidebar_list(n: &Node) -> bool {
    n.id == "sidebarAllTabList"
}

fn is_toolbar(n: &Node) -> bool {
    n.id.starts_with("contentToolbar") || n.ty == "ToolBar"
}

/// Scope for one family (`pred`): the lowest common ancestor of the members' parents, unless it is tainted (it then
/// holds the web contents). Fallback: for each distinct parent, the parent itself when it is clean, else its clean
/// children (the members and their siblings: the toolbar row, minus the stop). Tainted nodes are never returned.
fn family(nodes: &[Node], tainted: &[bool], pred: fn(&Node) -> bool) -> Vec<usize> {
    let members: Vec<usize> = (0..nodes.len()).filter(|&i| pred(&nodes[i])).collect();
    let mut parents: Vec<usize> = members
        .iter()
        .map(|&m| nodes[m].parent.unwrap_or(m))
        .collect();
    match lowest_common(nodes, &parents) {
        Some(l) if !tainted[l] => vec![l],
        _ => {
            parents.sort_unstable();
            parents.dedup();
            parents
                .into_iter()
                .flat_map(|p| {
                    if tainted[p] {
                        (0..nodes.len())
                            .filter(|&c| nodes[c].parent == Some(p) && !tainted[c])
                            .collect()
                    } else {
                        vec![p]
                    }
                })
                .collect()
        }
    }
}

/// Where `winui-watch` subscribes: the sidebar scope and the toolbar scope, deduplicated (a node below another target is
/// dropped). Never a tainted node, so never a scope that holds `webContentsHost`.
pub(super) fn targets(nodes: &[Node]) -> Vec<usize> {
    let tainted = tainted(nodes);
    let mut all = family(nodes, &tainted, is_sidebar_list);
    all.extend(family(nodes, &tainted, is_toolbar));
    all.sort_unstable();
    all.dedup();
    let below = |i: usize, of: usize| chain(nodes, i)[..].contains(&of) && i != of;
    all.iter()
        .copied()
        .filter(|&i| !all.iter().any(|&o| below(i, o)))
        .collect()
}

/// What makes an element differ from its siblings of the same type and class.
type StateKey = (
    bool,
    bool,
    bool,
    bool,
    Option<(u32, u32)>,
    Option<bool>,
    Option<i32>,
    bool,
    bool,
);

fn state_key(n: &Node) -> StateKey {
    (
        n.focus,
        n.focusable,
        n.enabled,
        n.offscreen,
        n.legacy,
        n.sel,
        n.toggle,
        n.status.len > 0,
        n.help.len > 0,
    )
}

/// A scored candidate: node index, score, reasons.
pub(super) type Candidate = (usize, i32, Vec<String>);

fn area(n: &Node) -> i64 {
    (n.rect.2 - n.rect.0).max(0) as i64 * (n.rect.3 - n.rect.1).max(0) as i64
}

/// The `limit` elements most likely to hold the active title, best first. `title` is the 4-hex name hash given on the
/// command line: an element whose name, ItemStatus or HelpText has that hash scores highest.
pub(super) fn likely(nodes: &[Node], title: Option<u16>, limit: usize) -> Vec<Candidate> {
    let mut groups: BTreeMap<(Option<usize>, &str, &str), BTreeMap<StateKey, u32>> =
        BTreeMap::new();
    let mut sizes: BTreeMap<(Option<usize>, &str, &str), u32> = BTreeMap::new();
    for n in nodes.iter().filter(|n| !n.stop) {
        let k = (n.parent, n.ty.as_str(), n.class.as_str());
        *groups
            .entry(k)
            .or_default()
            .entry(state_key(n))
            .or_default() += 1;
        *sizes.entry(k).or_default() += 1;
    }
    let mut out: Vec<Candidate> = Vec::new();
    for (i, n) in nodes.iter().enumerate().filter(|(_, n)| !n.stop) {
        let mut why: Vec<String> = Vec::new();
        let mut score = 0;
        let mut add = |s: i32, r: &str| {
            score += s;
            why.push(r.to_string());
        };
        if let Some(h) = title {
            for (sig, what) in [
                (&n.name, "name"),
                (&n.status, "ItemStatus"),
                (&n.help, "HelpText"),
            ] {
                if sig.len > 0 && sig.hash == h {
                    add(100, &format!("{what} hash = title hash"));
                }
            }
        }
        if n.name.len >= 2 {
            add(1, "named");
        }
        match n.ty.as_str() {
            "Text" | "Edit" | "TitleBar" | "Hyperlink" => add(2, "text-like"),
            "ListItem" | "TabItem" => add(1, "item"),
            _ => {}
        }
        if !n.offscreen && area(n) > 0 {
            add(1, "visible");
        }
        if n.status.len > 0 {
            add(2, "ItemStatus set");
        }
        if n.help.len > 0 {
            add(1, "HelpText set");
        }
        if n.focus {
            add(2, "keyboard focus");
        }
        if n.sel == Some(true) {
            add(3, "IsSelected");
        }
        if n.toggle == Some(1) {
            add(2, "toggled on");
        }
        let k = (n.parent, n.ty.as_str(), n.class.as_str());
        let size = sizes.get(&k).copied().unwrap_or(0);
        if size >= 3 && groups[&k].get(&state_key(n)).copied() == Some(1) {
            add(
                4,
                &format!("odd one out among {size} siblings of its type and class"),
            );
        }
        if score > 0 {
            out.push((i, score, why));
        }
    }
    out.sort_by_key(|(i, s, _)| (std::cmp::Reverse(*s), nodes[*i].depth, *i));
    out.truncate(limit);
    out
}
