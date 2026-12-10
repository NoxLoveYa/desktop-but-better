//! The jump list model (`docs/dock-extras.md` 3.4): what `dbb_win::jumplist` read, cut into the sections of the menu.
//! Pure.
//!
//! Top to bottom: Pinned, then the app's own categories in file order (a known category stands for the documented list
//! of that kind; no category at all means Recent), then Tasks. Pinned items are not repeated in the other sections, the
//! "new window" task is left out (the menu's own row runs it), Recent and Frequent are empty when tracking is off, every
//! section is cut to `per_section` rows and the whole list to three times that.

use std::collections::HashSet;

use dbb_win::jumplist::{custom::Kind, read::CustomList, Destination};

use super::{JumpItem, JumpList, Known, OpenSpec, Section, SectionKind};

/// The whole list is at most this many sections' worth of rows.
const TOTAL_FACTOR: usize = 3;

/// What the worker read for one app. A list that was not read (or failed) is empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sources {
    pub pinned: Vec<Destination>,
    pub custom: Option<CustomList>,
    pub recent: Vec<Destination>,
    pub frequent: Vec<Destination>,
}

impl Sources {
    fn known(&self, kind: Known) -> &[Destination] {
        match kind {
            Known::Recent => &self.recent,
            Known::Frequent => &self.frequent,
        }
    }
}

/// The settings that shape the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// `dock.jump_list_items`: rows per section; 0 shows no section.
    pub per_section: usize,
    /// `dbb_win::recent::tracking_on()`: off empties Recent and Frequent.
    pub tracking: bool,
}

/// The documented lists to read for an app with this custom file: the known categories it names, in order and without
/// repeats; Recent when it names none (no file, or a file with only tasks).
pub fn known_wanted(custom: Option<&CustomList>) -> Vec<Known> {
    let mut wanted = Vec::new();
    for section in custom.map_or(&[][..], |c| c.sections.as_slice()) {
        if let Kind::Known(k) = section.kind {
            if !wanted.contains(&k) {
                wanted.push(k);
            }
        }
    }
    if custom.is_none_or(|c| !c.sections.iter().any(is_category)) {
        wanted.push(Known::Recent);
    }
    wanted
}

fn is_category(section: &dbb_win::jumplist::read::Section) -> bool {
    matches!(section.kind, Kind::Custom(_) | Kind::Known(_))
}

/// How an item takes part: decides `removable`, `pinned` and whether a link counts as a task.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Pinned,
    Known,
    Custom,
    Task,
}

fn title_of(kind: Known) -> &'static str {
    match kind {
        Known::Recent => "Recent",
        Known::Frequent => "Frequent",
    }
}

fn non_empty(s: &str) -> Option<String> {
    (!s.trim().is_empty()).then(|| s.to_string())
}

/// The last component of a path, for an item that has no title.
fn file_name(parsing_name: &str) -> &str {
    parsing_name
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
}

/// The identity of an item for the pinned dedupe: a link is told from another by its arguments and AUMID too, since
/// every link of an app has the app's exe as its target.
fn key(d: &Destination) -> String {
    format!(
        "{}\0{}\0{}",
        d.parsing_name.to_lowercase(),
        d.args.as_deref().unwrap_or("").to_lowercase(),
        d.aumid.as_deref().unwrap_or("").to_lowercase()
    )
}

fn open_spec(d: &Destination, role: Role) -> OpenSpec {
    if role == Role::Task || d.args.is_some() || d.aumid.is_some() {
        OpenSpec::Task {
            target: non_empty(&d.parsing_name),
            args: d.args.as_deref().and_then(non_empty),
            dir: d.dir.as_deref().and_then(non_empty),
            aumid: d.aumid.as_deref().and_then(non_empty),
        }
    } else if d.folder {
        OpenSpec::Folder {
            parsing_name: d.parsing_name.clone(),
        }
    } else {
        OpenSpec::Document {
            parsing_name: d.parsing_name.clone(),
        }
    }
}

/// The row of an entry; `None` for one that has neither a title nor a name, or nothing a pick could start.
fn item(d: &Destination, role: Role) -> Option<JumpItem> {
    let label = non_empty(&d.label).unwrap_or_else(|| file_name(&d.parsing_name).to_string());
    let open = open_spec(d, role);
    let startable = match &open {
        OpenSpec::Task { target, aumid, .. } => target.is_some() || aumid.is_some(),
        _ => !d.parsing_name.is_empty(),
    };
    if label.is_empty() || !startable {
        return None;
    }
    let plain = !matches!(open, OpenSpec::Task { .. });
    Some(JumpItem {
        label,
        ext: if plain && !d.folder {
            d.ext.clone()
        } else {
            None
        },
        removable: role == Role::Known && plain,
        pinned: role == Role::Pinned,
        open,
    })
}

fn items(list: &[Destination], role: Role, pinned_keys: &HashSet<String>) -> Vec<JumpItem> {
    list.iter()
        .filter(|d| role == Role::Pinned || !pinned_keys.contains(&key(d)))
        .filter_map(|d| item(d, role))
        .collect()
}

/// The tasks of the file, in order, the one `new_window` picks left out.
fn task_items(
    custom: Option<&CustomList>,
    new_window: &dyn Fn(&[Destination]) -> Option<usize>,
) -> Vec<JumpItem> {
    let tasks: Vec<Destination> = custom
        .map_or(&[][..], |c| c.sections.as_slice())
        .iter()
        .filter(|s| s.kind == Kind::Tasks)
        .flat_map(|s| s.items.iter().cloned())
        .collect();
    let skip = new_window(&tasks);
    tasks
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != skip)
        .filter_map(|(_, d)| item(d, Role::Task))
        .collect()
}

/// The jump list of an app. `new_window` is asked for the index of the task that opens a new window (among all tasks,
/// in order); that task is left out.
pub fn build(
    src: &Sources,
    opts: Options,
    new_window: &dyn Fn(&[Destination]) -> Option<usize>,
) -> JumpList {
    if opts.per_section == 0 {
        return JumpList::default();
    }
    let pinned_keys: HashSet<String> = src.pinned.iter().map(key).collect();
    let mut sections = vec![Section {
        kind: SectionKind::Pinned,
        title: "Pinned".into(),
        items: items(&src.pinned, Role::Pinned, &pinned_keys),
    }];
    let known = |kind: Known| Section {
        kind: SectionKind::Known(kind),
        title: title_of(kind).into(),
        items: if opts.tracking {
            items(src.known(kind), Role::Known, &pinned_keys)
        } else {
            Vec::new()
        },
    };
    let categories: Vec<&dbb_win::jumplist::read::Section> = src
        .custom
        .iter()
        .flat_map(|c| c.sections.as_slice())
        .filter(|s| is_category(s))
        .collect();
    let mut seen = Vec::new();
    for category in &categories {
        match &category.kind {
            Kind::Known(k) if !seen.contains(k) => {
                seen.push(*k);
                sections.push(known(*k));
            }
            Kind::Custom(_) => sections.push(Section {
                kind: SectionKind::Custom,
                title: non_empty(&category.title).unwrap_or_else(|| "Items".into()),
                items: items(&category.items, Role::Custom, &pinned_keys),
            }),
            _ => {}
        }
    }
    if categories.is_empty() {
        sections.push(known(Known::Recent));
    }
    sections.push(Section {
        kind: SectionKind::Tasks,
        title: "Tasks".into(),
        items: task_items(src.custom.as_ref(), new_window),
    });
    cut(sections, opts.per_section)
}

/// Every section to `per_section` rows, the whole to three times that, empty sections out.
fn cut(sections: Vec<Section>, per_section: usize) -> JumpList {
    let mut left = per_section * TOTAL_FACTOR;
    let sections = sections
        .into_iter()
        .filter_map(|mut s| {
            s.items.truncate(per_section.min(left));
            left -= s.items.len();
            (!s.items.is_empty()).then_some(s)
        })
        .collect();
    JumpList { sections }
}

#[cfg(test)]
mod tests;
