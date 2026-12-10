//! What the microphone popover does: the answers to a click or Enter on a control, the level and the mute, the switch of
//! the input, the hiding of inputs and the ignoring of apps.

use super::layout::Target;
use super::{closing, Microphone, Optimistic, Reply};
use crate::popover::volume::devices::{list_of, show_default, RowKind};
use crate::popover::volume::slider::volume_at;

impl Microphone {
    /// The control at a point of the screen.
    pub(super) fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        self.layout
            .target_at(x - self.glass.left, y - self.glass.top)
    }

    /// The control does something when pressed: not the dimmed note, not an input while switching is off, not the ignore
    /// button of an app that has no image name. A click on an app's row (outside its button) does nothing.
    pub(super) fn actionable(&self, t: Target) -> bool {
        match t {
            Target::List(i) => self.view.list.get(i).is_some_and(|r| match r.kind {
                RowKind::Note => false,
                RowKind::Device | RowKind::HiddenDevice => self.can_switch(),
                RowKind::Message | RowKind::More | RowKind::HiddenToggle => true,
            }),
            Target::ListButton(i) => i < self.view.list.len(),
            Target::User(i) => i < self.view.users.len(),
            Target::UserButton(i) => self.view.users.get(i).is_some_and(|u| u.can_ignore()),
            Target::Current => self.layout.expandable,
            Target::Track | Target::Mute | Target::Sound | Target::Privacy => true,
        }
    }

    /// What a click (or Enter, or Space) on `t` does: `Ok(changed)`, or the reply that ends the popover.
    pub(super) fn activate(&mut self, t: Target) -> Result<bool, Reply> {
        match t {
            Target::Mute => Ok(self.toggle_mute()),
            Target::Current => {
                self.expanded = !self.expanded;
                self.reveal &= self.expanded;
                self.rebuild();
                Ok(true)
            }
            Target::List(i) => self.activate_row(i),
            Target::ListButton(i) => Ok(self.hide_row(i)),
            Target::UserButton(i) => Ok(self.toggle_ignore(i)),
            Target::Sound => Err(self.open_page(self.hooks.open_sound)),
            Target::Privacy => Err(self.open_page(self.hooks.open_privacy)),
            // The row itself is only a place for the button and the focus: Enter on it is `Enter` in `keys`.
            Target::Track | Target::User(_) => Ok(false),
        }
    }

    fn activate_row(&mut self, i: usize) -> Result<bool, Reply> {
        let Some(row) = self.view.list.get(i).cloned() else {
            return Ok(false);
        };
        match (row.kind, row.entry) {
            (RowKind::Device | RowKind::HiddenDevice, Some(e)) => Ok(self.switch_to(&e.id)),
            (RowKind::Message | RowKind::More, _) => Err(self.open_page(self.hooks.open_sound)),
            (RowKind::HiddenToggle, _) => {
                self.reveal = !self.reveal;
                self.rebuild();
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn open_page(&mut self, open: fn()) -> Reply {
        open();
        closing()
    }

    /// Makes input `id` the default: it shows as the current input at once and the list folds. The state says later whether
    /// the system did it (`reread`).
    fn switch_to(&mut self, id: &str) -> bool {
        if !self.can_switch() {
            return false;
        }
        self.expanded = false;
        self.reveal = false;
        self.failed = None;
        if self
            .state
            .devices
            .iter()
            .any(|d| d.is_default && d.id == id)
        {
            // The system's default already: nothing to ask and nothing to wait for (it would publish nothing).
            self.optimistic = None;
        } else {
            self.optimistic = Some(Optimistic::new(id, &super::as_output_state(&self.state)));
            (self.hooks.set_default)(id);
        }
        let to = self.optimistic.as_ref().map(|o| o.to.as_str());
        self.devices = show_default(&self.state.devices, to);
        self.rebuild();
        true
    }

    /// Hides (or shows again) the input of list row `i`.
    pub(super) fn hide_row(&mut self, i: usize) -> bool {
        let Some(row) = self.view.list.get(i) else {
            return false;
        };
        let hide = row.kind == RowKind::Device;
        match (&row.entry, row.kind) {
            (Some(e), RowKind::Device | RowKind::HiddenDevice) => {
                let id = e.id.clone();
                self.set_hidden(&id, hide)
            }
            _ => false,
        }
    }

    /// Adds the input to `top_bar.microphone_hidden` (or takes it out) and lays the list out again. Ours only: the device
    /// is never disabled in the system.
    fn set_hidden(&mut self, id: &str, hide: bool) -> bool {
        self.prefs.hidden.retain(|x| x != id);
        if hide {
            self.prefs.hidden.push(id.to_string());
        }
        (self.hooks.save_hidden)(id, hide);
        if list_of(&self.devices, &self.prefs.hidden).hidden.is_empty() {
            self.reveal = false;
        }
        self.rebuild();
        true
    }

    /// Puts the app of row `i` on the ignore list, or takes it off: the file and the service change; the worker's answer
    /// redraws the row (dimmed and last, or back in its place). `true` while there was something to do.
    pub(super) fn toggle_ignore(&mut self, i: usize) -> bool {
        let Some(row) = self.view.users.get(i).filter(|u| u.can_ignore()) else {
            return false;
        };
        let Some(image) = row.image.clone() else {
            return false;
        };
        (self.hooks.save_ignore)(&image, !row.ignored);
        true
    }

    /// Sets the level to `volume` (0.0 to 1.0): the service through the setter, the popover's copy at once. `true` when the
    /// shown state changed.
    pub(super) fn set_volume(&mut self, volume: f32) -> bool {
        let percent = (volume.clamp(0.0, 1.0) * 100.0).round() as u32;
        if percent == self.state.percent() {
            return false;
        }
        (self.hooks.set_volume)(volume);
        self.state.volume = volume;
        true
    }

    /// The mute button: every target endpoint is muted, or unmuted when the shown state is muted.
    pub(super) fn toggle_mute(&mut self) -> bool {
        self.state.muted = !self.state.muted;
        (self.hooks.set_muted)(self.state.muted);
        true
    }

    pub(super) fn press_track(&mut self, x: i32) -> bool {
        let t = self.layout.track;
        self.set_volume(volume_at(x - self.glass.left, t.x, t.w))
    }
}
