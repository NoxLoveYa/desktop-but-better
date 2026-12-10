//! The jump list rows of the dock icon menu (`docs/dock-extras.md` 3.4 to 3.7): the sections of an answer as rows, what the
//! open menu keeps of them until the pick, the request the dock sends at the right click, and what a pick means.
//!
//! A row's id is its place in the flattened list (`Cmd::Jump(i)`), so the context keeps the items in that order. A row
//! with a place (a document or a folder) has a context level on a right press: "Open", "Show in folder" and, for the
//! Recent and Frequent rows, "Remove from this list"; Delete on such a row removes it. Task rows have none.

use dbb_win::{glyph::Glyph, jumplist::appid};
use windows::core::GUID;

use super::open::app_ref;
use super::pick::{AppCtx, Outcome};
use super::{clip, Cmd, MAX_TITLE_CHARS};
use crate::actions::AppRef;
use crate::apps::icons::IconKey;
use crate::apps::launch::Target;
use crate::apps::{AppId, AppInfo};
use crate::dock::jump::{
    candidates::{candidates, Facts},
    worker::{Answer, JumpRequest},
    JumpItem, JumpList, OpenSpec,
};
use crate::menu::Row;

/// Rows of all jump sections together: three sections of the largest `dock.jump_list_items` (20).
pub(super) const MAX_JUMP_ROWS: usize = 60;
/// The pixel size of a row's type icon (twice the logical size of the menu's icon column: sharp up to 200 %).
const ICON_PX: u32 = 32;

/// What the open dock icon menu keeps of its jump list until a row is picked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JumpCtx {
    /// The AppID whose files the answer came from; "Remove from this list" needs it.
    pub app_id: Option<String>,
    /// The exe of the app that owns the list: a document opens with it when it is one of the type's handlers.
    pub owner_exe: Option<String>,
    /// The rows' items in menu order: `Cmd::Jump(i)` is `items[i]`.
    pub items: Vec<JumpItem>,
}

impl JumpCtx {
    /// The context of `answer` (none: an empty one) for the app whose image is `owner_exe`.
    pub fn new(answer: Option<&Answer>, owner_exe: Option<String>) -> Self {
        Self {
            app_id: answer.and_then(|a| a.app_id.clone()),
            owner_exe,
            items: answer.map_or_else(Vec::new, |a| flatten(&a.list)),
        }
    }
}

/// The items of `list` in menu order, at most [`MAX_JUMP_ROWS`].
fn flatten(list: &JumpList) -> Vec<JumpItem> {
    list.sections
        .iter()
        .flat_map(|s| s.items.iter())
        .take(MAX_JUMP_ROWS)
        .cloned()
        .collect()
}

/// The groups of rows of `list`, top to bottom: a header and the rows of each section. Ids follow [`flatten`].
pub(super) fn groups(list: &JumpList) -> Vec<Vec<Row>> {
    let mut next = 0;
    let mut groups = Vec::new();
    for section in &list.sections {
        let mut rows = vec![Row::header(clip(&section.title, MAX_TITLE_CHARS))];
        for item in &section.items {
            if next >= MAX_JUMP_ROWS {
                break;
            }
            rows.push(jump_row(next, item));
            next += 1;
        }
        if rows.len() > 1 {
            groups.push(rows);
        }
    }
    groups
}

/// The row of item `i`: its type icon (a folder its glyph), and its context level when it has a place.
fn jump_row(i: usize, item: &JumpItem) -> Row {
    let mut row = Row::item(Cmd::Jump(i).id(), clip(&item.label, MAX_TITLE_CHARS));
    if matches!(item.open, OpenSpec::Folder { .. }) {
        row = row.with_glyph(Glyph::Folder);
    }
    if let Some(key) = item
        .ext
        .as_deref()
        .and_then(|ext| IconKey::for_type(ext, ICON_PX))
    {
        row = row.with_image(key);
    }
    if place(&item.open).is_none() {
        return row;
    }
    let mut context = vec![
        Row::item(Cmd::JumpOpen(i).id(), "Open"),
        Row::item(Cmd::JumpLocation(i).id(), "Show in folder").with_glyph(Glyph::Folder),
    ];
    if item.removable {
        context.push(
            Row::item(Cmd::JumpRemove(i).id(), "Remove from this list").with_glyph(Glyph::Close),
        );
        row = row.with_delete_id(Cmd::JumpRemove(i).id());
    }
    row.with_context(context)
}

/// The parsing name of a document or a folder; tasks have no place to show.
fn place(open: &OpenSpec) -> Option<&str> {
    match open {
        OpenSpec::Document { parsing_name } | OpenSpec::Folder { parsing_name } => {
            Some(parsing_name)
        }
        OpenSpec::Task { .. } => None,
    }
}

/// What a pick of a jump row (or of its context level) does.
pub(super) fn resolve(cmd: Cmd, a: &AppCtx) -> Outcome {
    let item = |i: usize| a.jump.items.get(i);
    match cmd {
        Cmd::Jump(i) | Cmd::JumpOpen(i) => item(i).map_or(Outcome::None, |it| Outcome::JumpOpen {
            spec: it.open.clone(),
            owner_exe: a.jump.owner_exe.clone(),
        }),
        Cmd::JumpLocation(i) => item(i)
            .and_then(|it| place(&it.open))
            .map_or(Outcome::None, |p| Outcome::JumpLocation {
                parsing_name: p.to_string(),
            }),
        Cmd::JumpRemove(i) => match (item(i), &a.jump.app_id) {
            (Some(it), Some(app_id)) if it.removable => {
                place(&it.open).map_or(Outcome::None, |p| Outcome::JumpRemove {
                    app_id: app_id.clone(),
                    parsing_name: p.to_string(),
                })
            }
            _ => Outcome::None,
        },
        _ => Outcome::None,
    }
}

/// What `dbb-jump` is asked at the right click on an icon (`docs/dock-extras.md` 3.8): the AppID candidates of the app
/// (3.2) and the settings that shape the list. Reads the window's identity and the known folders; call it on the UI
/// thread.
pub fn jump_request(
    info: Option<&AppInfo>,
    name: &str,
    target: Option<&Target>,
    ticket: u64,
    per_section: usize,
) -> JumpRequest {
    let app = app_ref(info, name, target, None);
    let explorer = info.is_some_and(|a| a.id == AppId::explorer());
    request_from(
        &app,
        Source {
            explorer,
            pin_aumid: target.and_then(|t| t.aumid.as_deref()),
            folders: appid::known_folders(),
            tracking: dbb_win::recent::tracking_on(),
        },
        ticket,
        per_section,
    )
}

/// What [`request_from`] takes besides the app: what the system says.
pub(super) struct Source<'a> {
    pub(super) explorer: bool,
    pub(super) pin_aumid: Option<&'a str>,
    pub(super) folders: &'a [(GUID, String)],
    pub(super) tracking: bool,
}

/// The request for `app`, from facts already read. Pure.
pub(super) fn request_from(
    app: &AppRef,
    source: Source<'_>,
    ticket: u64,
    per_section: usize,
) -> JumpRequest {
    let facts = Facts {
        explorer: source.explorer,
        pin_aumid: source.pin_aumid,
        window_aumid: app.aumid.as_deref(),
        link_aumid: None,
        exe: app.image_path.as_deref(),
        apps_folder_name: None,
    };
    JumpRequest {
        ticket,
        ids: candidates(&facts, source.folders),
        per_section,
        tracking: source.tracking,
        aumid: app.aumid.clone(),
        image: app.image_path.clone(),
    }
}
