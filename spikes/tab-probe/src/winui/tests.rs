use super::pick::{likely, tainted, targets};
use super::title_hash;
use super::walk::Node;
use crate::sweep_run::Sig;

fn node(depth: usize, parent: Option<usize>, ty: &str, class: &str, id: &str) -> Node {
    Node::blank(depth, parent, ty, class, id)
}

/// Window > sidebarContainer > ScrollViewer > two lists (four items in the first); webContentsHost; toolbar pane with
/// two buttons.
fn arc_like() -> Vec<Node> {
    let mut v = vec![
        node(0, None, "Window", "WinUIDesktopWin32WindowClass", ""),
        node(
            1,
            Some(0),
            "Group",
            "NamedContainerAutomationPeer",
            "sidebarContainer",
        ),
        node(2, Some(1), "Pane", "ScrollViewer", ""),
        node(
            3,
            Some(2),
            "Group",
            "NamedContainerAutomationPeer",
            "sidebarAllTabList",
        ),
    ];
    for _ in 0..4 {
        let mut t = node(4, Some(3), "Text", "TextBlock", "");
        t.name = Sig::of("a tab");
        v.push(t);
    }
    v.push(node(
        3,
        Some(2),
        "Group",
        "NamedContainerAutomationPeer",
        "sidebarAllTabList",
    ));
    let mut host = node(
        1,
        Some(0),
        "Group",
        "NamedContainerAutomationPeer",
        "webContentsHost",
    );
    host.stop = true;
    v.push(host);
    v.push(node(1, Some(0), "Pane", "Grid", ""));
    v.push(node(2, Some(10), "Button", "Button", "contentToolbarA"));
    v.push(node(2, Some(10), "Button", "Button", "contentToolbarB"));
    v
}

#[test]
fn stop_and_its_ancestors_are_tainted() {
    let t = tainted(&arc_like());
    let set: Vec<usize> = (0..t.len()).filter(|&i| t[i]).collect();
    assert_eq!(set, vec![0, 9]);
}

#[test]
fn targets_are_sidebar_and_toolbar_scopes_below_the_window() {
    assert_eq!(targets(&arc_like()), vec![2, 10]);
}

#[test]
fn a_family_spread_across_the_window_falls_back_to_clean_children_and_never_picks_the_window() {
    let mut v = arc_like();
    // A toolbar button straight under the window: the common ancestor of the toolbar family would be the window.
    v.push(node(1, Some(0), "Button", "Button", "contentToolbarC"));
    let t = targets(&v);
    let taint = tainted(&v);
    assert!(
        t.iter().all(|&i| !taint[i]),
        "no scope holds the stop: {t:?}"
    );
    assert!(!t.contains(&0) && !t.contains(&9));
    assert!(t.contains(&13), "the button under the window");
    assert!(t.contains(&10), "the clean toolbar pane");
    assert!(
        t.contains(&1),
        "the clean sidebar container, which covers the lists"
    );
    assert!(!t.contains(&2), "a node below another target is dropped");
}

#[test]
fn clean_siblings_of_the_stop_become_scopes_when_the_toolbar_row_shares_a_parent_with_it() {
    let mut host = node(2, Some(1), "Group", "N", "webContentsHost");
    host.stop = true;
    let v = vec![
        node(0, None, "Window", "W", ""),
        node(1, Some(0), "Pane", "InputSite", ""),
        node(2, Some(1), "Button", "Button", "contentToolbarA"),
        node(2, Some(1), "Button", "Button", ""),
        host,
        node(2, Some(1), "Text", "TextBlock", ""),
    ];
    assert_eq!(targets(&v), vec![2, 3, 5]);
}

#[test]
fn nothing_to_pick_without_sidebar_or_toolbar() {
    let v = vec![
        node(0, None, "Window", "W", ""),
        node(1, Some(0), "Pane", "P", ""),
    ];
    assert!(targets(&v).is_empty());
}

#[test]
fn odd_sibling_ranks_first_and_title_hash_beats_it() {
    let mut v = arc_like();
    v[6].focus = true;
    let top = likely(&v, None, 20);
    assert_eq!(top[0].0, 6, "focused one of four like items");
    assert!(top[0].2.iter().any(|r| r.contains("odd one out")));
    let h = Sig::of("a tab").hash;
    let hit = likely(&v, Some(h), 20);
    assert!(
        hit[0].1 >= 100,
        "a name with the title hash scores 100 or more"
    );
    let none = likely(&v, Some(h ^ 1), 20);
    assert!(none.iter().all(|(_, s, _)| *s < 100));
}

#[test]
fn stops_are_never_candidates() {
    assert!(likely(&arc_like(), None, 50)
        .iter()
        .all(|(i, _, _)| *i != 9));
}

#[test]
fn title_hash_arguments() {
    let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(title_hash(&a(&["winui", "arc"])), Ok(None));
    assert_eq!(
        title_hash(&a(&["winui", "arc", "--title-hash", "A1b2"])),
        Ok(Some(0xa1b2))
    );
    assert_eq!(
        title_hash(&a(&["winui", "arc", "--title-hash", "0x00ff"])),
        Ok(Some(0xff))
    );
    assert!(title_hash(&a(&["winui", "arc", "--title-hash", "zz"])).is_err());
    assert!(title_hash(&a(&["winui", "arc", "--title-hash"])).is_err());
    assert_eq!(
        title_hash(&a(&["winui", "arc", "--title", "a tab"])),
        Ok(Some(Sig::of("a tab").hash))
    );
}
