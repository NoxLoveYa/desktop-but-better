//! `impl View`, `impl Shared`: the stacks and the Recycle Bin of the dock (`docs/dock-extras.md` 2.1, 4.2, 5.4): their
//! clicks, their menus and their pictures.

use std::sync::Arc;

use super::extras;
use super::shared::Shared;
use super::View;
use crate::apps::icons::{Asker, IconImage};
use crate::apps::launch::Target;
use crate::bar::window::BarWindow;
use crate::dock::items::{Item, Slot, Special, SpecialAction};
use crate::dock::menus::{self, Anchor, Request};
use crate::dock::stack;
use crate::recycle;

/// What a left click on the bin opens: Explorer's Recycle Bin.
const BIN_FOLDER: &str = "shell:RecycleBinFolder";

impl Shared {
    /// The picture of a special item at `px`: `None` when the item is no stack and no bin (its picture is the one of its
    /// target), `Some(None)` while the picture is not ready.
    ///
    /// * A **stack** draws its folder's own icon through the shared cache. The target of a known folder is resolved here, when
    ///   the icon is asked for (a moved Downloads folder is followed at the next layout).
    /// * The **bin** draws one of two resource keys, `empty` or `full` (`recycle::State::icon`), so a change of state only
    ///   swaps which one is drawn.
    pub(super) fn special_image(&self, item: &Item, px: u32) -> Option<Option<Arc<IconImage>>> {
        match item.special {
            Special::Stack(n) => {
                let target = item.target.clone().or_else(|| {
                    let folder = stack::folder_of(self.settings.stacks.get(n)?)?;
                    Some(Target::from_path(folder.to_string_lossy().into_owned()))
                });
                Some(target.and_then(|t| self.icons.borrow_mut().get_for(Asker::Dock, &t, px)))
            }
            Special::Bin => Some(self.extras.bin.as_ref().and_then(|bin| {
                let at = bin.icon()?;
                self.icons.borrow_mut().get_resource(&at.path, at.index, px)
            })),
            Special::None | Special::Start => None,
        }
    }
}

impl View {
    /// A left click on the stack or the bin at slot `i` (the Start item has its own rules).
    pub(super) fn special_click(&mut self, sh: &mut Shared, bar: &mut BarWindow, i: usize) {
        let Some(item) = self.slots.get(i).and_then(Slot::item) else {
            return;
        };
        match item.special_action(false) {
            Some(SpecialAction::OpenStack(n)) => {
                let name = item.name.clone();
                self.open_stack(sh, bar, i, n, &name);
            }
            Some(SpecialAction::OpenBin) => crate::actions::open_target(BIN_FOLDER),
            _ => {}
        }
    }

    /// The popover of stack `n` (at slot `i`) is asked for above its icon. The dock stays up (an auto-hiding one) until the
    /// popover is gone.
    fn open_stack(&mut self, sh: &mut Shared, bar: &mut BarWindow, i: usize, n: usize, name: &str) {
        let (Some(entry), Some(anchor)) = (self.settings.stacks.get(n), self.icon_anchor(bar, i))
        else {
            return;
        };
        sh.extras
            .stacks
            .click(n, entry, name, self.settings.stack_items);
        self.menu_held = true;
        extras::ask_popover(anchor);
    }

    /// A right click on the stack or the bin at slot `i`: its menu is asked for above the icon. `false` for anything else
    /// (the empty dock, an app, Start): the caller goes on.
    pub(super) fn special_context(
        &mut self,
        sh: &mut Shared,
        bar: &mut BarWindow,
        i: Option<usize>,
    ) -> bool {
        let Some(i) = i else { return false };
        let (Some(item), Some(rect)) = (
            self.slots.get(i).and_then(Slot::item),
            self.frame.rects.get(i),
        ) else {
            return false;
        };
        let window = bar.glass().rect();
        let anchor = Anchor {
            x: window.left + (rect.x + rect.w / 2.0).round() as i32,
            y: window.top + rect.y.round() as i32,
        };
        let request = match item.special {
            Special::Stack(index) => Request::Stack {
                index,
                name: item.name.clone(),
                anchor,
            },
            // The "Empty" row needs the count: the last known one (no query on this thread); the worker queries meanwhile.
            Special::Bin => Request::Bin {
                items: sh
                    .extras
                    .bin
                    .as_mut()
                    .map_or(0, recycle::State::menu_opened),
                anchor,
            },
            Special::None | Special::Start => return false,
        };
        // The menu holds an auto-hiding dock open until its popup closes (`wm::POPUP_CLOSED`).
        self.menu_held = true;
        menus::request(request, self.monitor);
        true
    }

    /// The bin's icon is another one (it turned full or empty, or its location came): its slot is drawn again from the cache.
    pub(super) fn bin_icon_changed(&mut self, sh: &mut Shared, bar: &mut BarWindow) {
        if let Some(i) = self.bin_slot().filter(|&i| i < self.has_image.len()) {
            self.has_image[i] = false;
        }
        self.on_icons(sh, bar);
    }
}
