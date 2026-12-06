//! The menu model (docs/shell-design.md 9 "Contracts"): what a menu says, with no idea how it looks. W14 builds the four
//! menus as values of these types; `menu::open` shows them.

use dbb_win::glyph::Glyph;

/// A menu: rows from top to bottom.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuModel {
    pub rows: Vec<Row>,
}

/// One row of a menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// An action, or the way into a submenu.
    Item {
        /// Comes back as the `wParam` of `WM_APP_MENU` when the row is picked. Unique within one `MenuModel` tree.
        id: u32,
        label: String,
        /// The letter that picks the row from the keyboard (case does not matter). `None`: `MenuModel::with_access_keys`
        /// gives it the first free letter of the label.
        access_key: Option<char>,
        /// Shown in the leading column; a check mark takes its place when `check` is set.
        glyph: Option<Glyph>,
        /// Right-aligned, dimmed: only where the action has a real shortcut ("Ctrl+N").
        shortcut: Option<String>,
        check: bool,
        /// A disabled row is drawn dimmed and does nothing (the keyboard skips it).
        enabled: bool,
        /// Rows of the submenu this row opens; `id` is then not reported (only the submenu's rows are).
        submenu: Option<MenuModel>,
    },
    /// A thin line between groups.
    Separator,
    /// A line of dimmed text, not selectable (the app name at the top of the app menu).
    Header(String),
}

impl Row {
    /// An enabled row with only a label.
    pub fn item(id: u32, label: impl Into<String>) -> Row {
        Row::Item {
            id,
            label: label.into(),
            access_key: None,
            glyph: None,
            shortcut: None,
            check: false,
            enabled: true,
            submenu: None,
        }
    }

    /// A row that opens `rows`.
    pub fn submenu(label: impl Into<String>, rows: Vec<Row>) -> Row {
        Row::item(0, label).with_submenu(MenuModel { rows })
    }

    pub fn header(label: impl Into<String>) -> Row {
        Row::Header(label.into())
    }

    pub fn with_glyph(mut self, g: Glyph) -> Row {
        if let Row::Item { glyph, .. } = &mut self {
            *glyph = Some(g);
        }
        self
    }

    pub fn with_shortcut(mut self, s: impl Into<String>) -> Row {
        if let Row::Item { shortcut, .. } = &mut self {
            *shortcut = Some(s.into());
        }
        self
    }

    pub fn with_access_key(mut self, key: char) -> Row {
        if let Row::Item { access_key, .. } = &mut self {
            *access_key = Some(key);
        }
        self
    }

    pub fn checked(mut self, on: bool) -> Row {
        if let Row::Item { check, .. } = &mut self {
            *check = on;
        }
        self
    }

    pub fn disabled(mut self) -> Row {
        if let Row::Item { enabled, .. } = &mut self {
            *enabled = false;
        }
        self
    }

    pub fn with_submenu(mut self, sub: MenuModel) -> Row {
        if let Row::Item { submenu, .. } = &mut self {
            *submenu = Some(sub);
        }
        self
    }

    /// A row the selection can rest on: an enabled item.
    pub fn selectable(&self) -> bool {
        matches!(self, Row::Item { enabled: true, .. })
    }

    /// The submenu of an enabled item, if it has one.
    pub fn opens(&self) -> Option<&MenuModel> {
        match self {
            Row::Item {
                enabled: true,
                submenu: Some(m),
                ..
            } => Some(m),
            _ => None,
        }
    }
}

impl MenuModel {
    pub fn new(rows: Vec<Row>) -> Self {
        Self { rows }
    }

    /// The deepest level of the cascade: 1 for a flat menu.
    pub fn depth(&self) -> usize {
        1 + self
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::Item {
                    submenu: Some(m), ..
                } => Some(m.depth()),
                _ => None,
            })
            .max()
            .unwrap_or(0)
    }

    /// Gives every item without an access key the first letter or digit of its label that no other item of the same
    /// level uses yet (explicit keys count as used). An item whose letters are all taken stays without one. Done for
    /// every submenu too.
    pub fn with_access_keys(mut self) -> Self {
        self.assign_access_keys();
        self
    }

    fn assign_access_keys(&mut self) {
        let mut used: Vec<char> = self
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::Item {
                    access_key: Some(k),
                    ..
                } => Some(k.to_ascii_lowercase()),
                _ => None,
            })
            .collect();
        for row in &mut self.rows {
            if let Row::Item {
                label,
                access_key,
                submenu,
                ..
            } = row
            {
                if access_key.is_none() {
                    let free = label
                        .chars()
                        .find(|c| c.is_alphanumeric() && !used.contains(&c.to_ascii_lowercase()));
                    if let Some(c) = free {
                        used.push(c.to_ascii_lowercase());
                        *access_key = Some(c);
                    }
                }
                if let Some(sub) = submenu {
                    sub.assign_access_keys();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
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
}
