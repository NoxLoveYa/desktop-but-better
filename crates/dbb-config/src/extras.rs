//! The dock extras' settings types (`docs/dock-extras.md` 4.2, 6.5, 7): the folder stacks of `dock.stacks` and the
//! `hot_corners.*` section. Pure, like the rest of this crate.

use serde_json::{Map, Value};

use crate::Choice;

choice_enum! {
    /// `dock.stacks[].known`: a folder the shell resolves by name (`SHGetKnownFolderPath`), so a moved Downloads folder is
    /// followed.
    KnownFolder {
        Downloads => "downloads",
        Documents => "documents",
        Desktop => "desktop",
        Pictures => "pictures",
        Music => "music",
        Videos => "videos",
        /// The user's profile folder.
        Home => "home",
    } default Downloads
}

choice_enum! {
    /// `dock.stacks[].sort`: how a stack orders its items, newest first (`name`: A to Z).
    StackSort {
        /// Creation time: a download is created when it starts.
        Added => "added",
        /// Last write time.
        Modified => "modified",
        /// Case-insensitive name.
        Name => "name",
    } default Added
}

choice_enum! {
    /// `hot_corners.top_left` and the other three corners: what the cursor resting in a corner does
    /// (`docs/dock-extras.md` 6.5). The window switcher is not an action (owner decision D8).
    CornerAction {
        /// No corner window at all (default).
        None => "none",
        /// Our launcher, else Windows' Start.
        Launcher => "launcher",
        TaskView => "task_view",
        /// Show the desktop (a toggle).
        ShowDesktop => "show_desktop",
        Lock => "lock",
        Screensaver => "screensaver",
        /// The notification centre.
        ActionCenter => "action_center",
    } default None
}

/// One entry of `dock.stacks`: a folder on the right of the dock. At least one of `known` and `path` is set (an entry
/// with neither is dropped on read); `known` wins over `path`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stack {
    pub known: Option<KnownFolder>,
    pub path: Option<String>,
    pub sort: StackSort,
    /// A label of the user's own; the folder's display name when absent.
    pub name: Option<String>,
}

impl Stack {
    /// The stack of a known folder, sorted by date added.
    pub fn of_known(folder: KnownFolder) -> Self {
        Self {
            known: Some(folder),
            path: None,
            sort: StackSort::default(),
            name: None,
        }
    }

    /// Reads one entry of the list. `Ok` carries the entry and one note per bad field that took its default; `Err` is why
    /// the whole entry is dropped (not an object, an unknown `known` name, neither `known` nor `path`).
    pub fn parse(v: &Value) -> Result<(Self, Vec<String>), String> {
        let Value::Object(m) = v else {
            return Err("expected an object".into());
        };
        let text = |k: &str| match m.get(k) {
            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
            _ => None,
        };
        let known = match m.get("known") {
            None => None,
            Some(Value::String(s)) => Some(
                KnownFolder::from_name(s)
                    .ok_or_else(|| format!("unknown folder \"{s}\" in \"known\""))?,
            ),
            Some(_) => return Err("\"known\" must be a folder name".into()),
        };
        let path = text("path");
        if known.is_none() && path.is_none() {
            return Err("needs a \"known\" or a \"path\"".into());
        }
        let mut notes = Vec::new();
        let sort = match m.get("sort") {
            None => StackSort::default(),
            Some(s) => s
                .as_str()
                .and_then(StackSort::from_name)
                .unwrap_or_else(|| {
                    notes.push(format!(
                        "\"sort\": expected one of {}, using the default",
                        StackSort::NAMES.join(", ")
                    ));
                    StackSort::default()
                }),
        };
        let stack = Self {
            known,
            path,
            sort,
            name: text("name"),
        };
        Ok((stack, notes))
    }

    /// The entry as the file shows it: `sort` always, the other fields only when set.
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        if let Some(k) = self.known {
            m.insert("known".into(), Value::String(k.name().into()));
        }
        if let Some(p) = &self.path {
            m.insert("path".into(), Value::String(p.clone()));
        }
        m.insert("sort".into(), Value::String(self.sort.name().into()));
        if let Some(n) = &self.name {
            m.insert("name".into(), Value::String(n.clone()));
        }
        Value::Object(m)
    }
}

/// `dock.stacks` when the file has no such key: the Downloads stack (owner decision D1).
pub fn default_stacks() -> Vec<Stack> {
    vec![Stack::of_known(KnownFolder::Downloads)]
}

/// `hot_corners.*` (`docs/dock-extras.md` 6, 7.1). Every corner is off by default. The keys stay on this machine, never in
/// presets: they are input bindings, like `switcher.*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HotCorners {
    pub top_left: CornerAction,
    pub top_right: CornerAction,
    pub bottom_left: CornerAction,
    pub bottom_right: CornerAction,
    /// How long the cursor rests in a corner before it fires (`range::HOT_CORNER_DELAY_MS`); 0 fires on arrival.
    pub delay_ms: u32,
}

impl Default for HotCorners {
    fn default() -> Self {
        Self {
            top_left: CornerAction::None,
            top_right: CornerAction::None,
            bottom_left: CornerAction::None,
            bottom_right: CornerAction::None,
            delay_ms: crate::range::HOT_CORNER_DELAY_MS.default as u32,
        }
    }
}
