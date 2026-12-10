use super::*;

fn labels(m: &MenuModel) -> Vec<(String, Option<char>)> {
    m.rows
        .iter()
        .filter_map(|r| match r {
            Row::Item {
                label, access_key, ..
            } => Some((label.clone(), *access_key)),
            _ => None,
        })
        .collect()
}

#[test]
fn builders_set_only_what_they_name() {
    let r = Row::item(7, "New window")
        .with_glyph(Glyph::Plus)
        .with_shortcut("Ctrl+N")
        .checked(true)
        .disabled();
    assert_eq!(
        r,
        Row::Item {
            id: 7,
            label: "New window".into(),
            access_key: None,
            glyph: Some(Glyph::Plus),
            shortcut: Some("Ctrl+N".into()),
            check: true,
            enabled: false,
            submenu: None,
            image: None,
            context: None,
            delete_id: None,
        }
    );
    // On a separator the builders do nothing.
    assert_eq!(
        Row::Separator.with_glyph(Glyph::Plus).checked(true),
        Row::Separator
    );
    assert!(!Row::header("Finder").selectable());
}

#[test]
fn only_enabled_items_are_selectable_and_only_they_open_submenus() {
    let sub = MenuModel::new(vec![Row::item(1, "A")]);
    assert!(Row::item(1, "x").selectable());
    assert!(!Row::item(1, "x").disabled().selectable());
    assert!(!Row::Separator.selectable());
    assert!(Row::submenu("More", sub.rows.clone()).opens().is_some());
    assert!(Row::submenu("More", sub.rows.clone())
        .disabled()
        .opens()
        .is_none());
    assert!(Row::item(1, "x").opens().is_none());
}

#[test]
fn depth_counts_the_cascade() {
    let flat = MenuModel::new(vec![Row::item(1, "A"), Row::Separator]);
    assert_eq!(flat.depth(), 1);
    let two = MenuModel::new(vec![
        Row::item(1, "A"),
        Row::submenu("B", vec![Row::item(2, "C")]),
    ]);
    assert_eq!(two.depth(), 2);
    let three = MenuModel::new(vec![Row::submenu(
        "B",
        vec![Row::submenu("C", vec![Row::item(3, "D")])],
    )]);
    assert_eq!(three.depth(), 3);
}

#[test]
fn automatic_access_keys_are_the_first_free_letter() {
    let m = MenuModel::new(vec![
        Row::item(1, "New window"),
        Row::item(2, "Minimise"),
        Row::item(3, "Hide others"),
        Row::item(4, "Close window"),
        Row::item(5, "Quit app").with_access_key('U'),
        Row::item(6, "Hide"), // h taken -> i
        Row::item(7, "…"),    // no letter at all
    ])
    .with_access_keys();
    let keys: Vec<Option<char>> = labels(&m).into_iter().map(|(_, k)| k).collect();
    assert_eq!(
        keys,
        vec![
            Some('N'),
            Some('M'),
            Some('H'),
            Some('C'),
            Some('U'),
            Some('i'),
            None
        ]
    );
}

#[test]
fn access_keys_are_unique_per_level_and_reach_submenus() {
    let m = MenuModel::new(vec![
        Row::item(1, "Appearance"),
        Row::submenu(
            "About",
            vec![
                Row::item(2, "Version"),
                Row::item(3, "Licence"),
                Row::item(4, "Vendor"),
            ],
        ),
    ])
    .with_access_keys();
    let top = labels(&m);
    assert_eq!(top[0].1, Some('A'));
    assert_eq!(top[1].1, Some('b'), "the A of About is taken");
    let Row::Item {
        submenu: Some(sub), ..
    } = &m.rows[1]
    else {
        panic!("submenu")
    };
    let keys: Vec<char> = labels(sub).into_iter().filter_map(|(_, k)| k).collect();
    assert_eq!(keys, vec!['V', 'L', 'e'], "Vendor: V taken, then e");
}

fn docx() -> IconKey {
    IconKey::for_type("docx", 16).unwrap()
}

#[test]
fn image_context_and_delete_builders_set_only_what_they_name() {
    let r = Row::item(7, "Report.docx")
        .with_image(docx())
        .with_context(vec![Row::item(8, "Open")])
        .with_delete_id(9);
    assert_eq!(
        r,
        Row::Item {
            id: 7,
            label: "Report.docx".into(),
            access_key: None,
            glyph: None,
            shortcut: None,
            check: false,
            enabled: true,
            submenu: None,
            image: Some(docx()),
            context: Some(MenuModel::new(vec![Row::item(8, "Open")])),
            delete_id: Some(9),
        }
    );
    // On a separator or a header the builders do nothing.
    assert_eq!(
        Row::Separator.with_image(docx()).with_delete_id(1),
        Row::Separator
    );
    assert_eq!(
        Row::header("Recent").with_context(vec![Row::item(1, "x")]),
        Row::header("Recent")
    );
}

#[test]
fn context_rows_and_delete_belong_to_enabled_items_only() {
    let row = || Row::item(1, "a").with_context(vec![Row::item(2, "Open")]);
    assert!(row().context_rows().is_some());
    assert!(row().disabled().context_rows().is_none());
    assert!(Row::item(1, "a").context_rows().is_none());
    assert!(
        Row::item(1, "a")
            .with_context(vec![])
            .context_rows()
            .is_none(),
        "no rows, nothing to open"
    );
    assert_eq!(Row::item(1, "a").with_delete_id(5).delete(), Some(5));
    assert_eq!(
        Row::item(1, "a").with_delete_id(5).disabled().delete(),
        None
    );
    assert_eq!(Row::item(1, "a").delete(), None);
    assert_eq!(Row::Separator.delete(), None);
}

#[test]
fn depth_counts_context_levels_and_access_keys_reach_them() {
    let m = MenuModel::new(vec![
        Row::item(1, "A").with_context(vec![Row::item(2, "Open"), Row::item(3, "Remove")]),
        Row::submenu("B", vec![Row::item(4, "C")]),
    ]);
    assert_eq!(m.depth(), 2);
    let deep = MenuModel::new(vec![Row::submenu(
        "B",
        vec![Row::item(1, "C").with_context(vec![Row::item(2, "D")])],
    )]);
    assert_eq!(deep.depth(), 3);
    let keyed = m.with_access_keys();
    let Row::Item {
        context: Some(ctx), ..
    } = &keyed.rows[0]
    else {
        panic!("context")
    };
    let keys: Vec<char> = labels(ctx).into_iter().filter_map(|(_, k)| k).collect();
    assert_eq!(keys, vec!['O', 'R']);
}
