//! The menu model (docs/shell-design.md 9 "Contracts"): what a menu says, with no idea how it looks. W14 builds the four
//! menus as values of these types; `menu::open` shows them.

use dbb_win::glyph::Glyph;

use crate::apps::icons::IconKey;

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
        /// A small icon in the leading column, from the shared icon cache; `glyph` (or a page) stands in until it
        /// arrives.
        image: Option<IconKey>,
        /// Rows a right press on this row opens as a cascade level (a jump list item's "Open", "Remove from this
        /// list"). Their ids are reported like any other row's.
        context: Option<MenuModel>,
        /// Reported instead of `id` when Delete is pressed with this row selected.
        delete_id: Option<u32>,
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
            image: None,
            context: None,
            delete_id: None,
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

    #[cfg(test)]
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

    /// The icon of `key` in the leading column (the row's glyph, or a page, stands in until the cache has it).
    #[allow(dead_code)] // first caller: JL3
    pub fn with_image(mut self, key: IconKey) -> Row {
        if let Row::Item { image, .. } = &mut self {
            *image = Some(key);
        }
        self
    }

    /// `rows` open as a cascade level on a right press of this row.
    #[allow(dead_code)] // first caller: JL3
    pub fn with_context(mut self, rows: Vec<Row>) -> Row {
        if let Row::Item { context, .. } = &mut self {
            *context = Some(MenuModel { rows });
        }
        self
    }

    /// Delete with this row selected picks `id` (not the row's own id).
    #[allow(dead_code)] // first caller: JL3
    pub fn with_delete_id(mut self, id: u32) -> Row {
        if let Row::Item { delete_id, .. } = &mut self {
            *delete_id = Some(id);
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

    /// The context rows of an enabled item, if it has any.
    pub fn context_rows(&self) -> Option<&MenuModel> {
        match self {
            Row::Item {
                enabled: true,
                context: Some(m),
                ..
            } if !m.rows.is_empty() => Some(m),
            _ => None,
        }
    }

    /// What Delete picks on an enabled item.
    pub fn delete(&self) -> Option<u32> {
        match self {
            Row::Item {
                enabled: true,
                delete_id,
                ..
            } => *delete_id,
            _ => None,
        }
    }
}

impl MenuModel {
    pub fn new(rows: Vec<Row>) -> Self {
        Self { rows }
    }

    /// The deepest level of the cascade (submenus and context levels): 1 for a flat menu.
    pub fn depth(&self) -> usize {
        1 + self
            .rows
            .iter()
            .flat_map(|r| match r {
                Row::Item {
                    submenu, context, ..
                } => [submenu, context],
                _ => [&None, &None],
            })
            .filter_map(|m| m.as_ref().map(MenuModel::depth))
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
                context,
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
                for sub in [submenu, context].into_iter().flatten() {
                    sub.assign_access_keys();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
