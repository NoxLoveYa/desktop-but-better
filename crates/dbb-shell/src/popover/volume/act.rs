//! What the Sound popover does: the answers to a click or Enter on a control, the master and app levels, the switch of
//! the output and the hiding of outputs.

use dbb_win::audio::mixer::RowKey;

use super::devices::{list_of, show_default, Optimistic, RowKind};
use super::layout::Target;
use super::slider::volume_at;
use super::{closing, AppRow, Reply, Volume};

impl Volume {
    /// The control at a point of the screen.
    pub(super) fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        self.layout
            .target_at(x - self.glass.left, y - self.glass.top)
    }

    /// App row `i` of the Apps section.
    pub(super) fn app(&self, i: usize) -> Option<&AppRow> {
        self.view.apps.as_ref().and_then(|rows| rows.get(i))
    }

    /// The control does something when pressed: not the dimmed note, not an output while switching is off, not a row
    /// whose app ended.
    pub(super) fn actionable(&self, t: Target) -> bool {
        match t {
            Target::List(i) => self.view.list.get(i).is_some_and(|r| match r.kind {
                RowKind::Note => false,
                RowKind::Device | RowKind::HiddenDevice => self.can_switch(),
                RowKind::Message | RowKind::More | RowKind::HiddenToggle => true,
            }),
            Target::ListButton(i) => i < self.view.list.len(),
            Target::AppMute(i) | Target::AppTrack(i) => self.app(i).is_some_and(|r| !r.gone),
            Target::Current => self.layout.expandable,
            Target::Track | Target::Mute | Target::Mixer | Target::Settings => true,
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
            Target::AppMute(i) => Ok(self.toggle_app_mute(i)),
            Target::Mixer => Err(self.open_page(self.hooks.open_mixer)),
            Target::Settings => Err(self.open_page(self.hooks.open_settings)),
            Target::Track | Target::AppTrack(_) => Ok(false),
        }
    }

    fn activate_row(&mut self, i: usize) -> Result<bool, Reply> {
        let Some(row) = self.view.list.get(i).cloned() else {
            return Ok(false);
        };
        match (row.kind, row.entry) {
            (RowKind::Device | RowKind::HiddenDevice, Some(e)) => Ok(self.switch_to(&e.id)),
            (RowKind::Message | RowKind::More, _) => Err(self.open_page(self.hooks.open_settings)),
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

    /// Makes output `id` the default: it shows as the current output at once and the list folds. The state says later
    /// whether the system did it (`reread`).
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
            self.optimistic = Some(Optimistic::new(id, &self.state));
            (self.hooks.set_default)(id);
        }
        let to = self.optimistic.as_ref().map(|o| o.to.as_str());
        self.devices = show_default(&self.state.devices, to);
        self.refresh_mixer();
        self.rebuild();
        true
    }

    /// Hides (or shows again) the output of list row `i`.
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

    /// Adds the output to `top_bar.volume_hidden` (or takes it out) and lays the list out again. Ours only: the device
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

    /// Sets the master volume to `volume` (0.0 to 1.0): the system through the setter, the popover's copy at once.
    /// `true` when the shown state changed.
    pub(super) fn set_volume(&mut self, volume: f32) -> bool {
        let percent = (volume.clamp(0.0, 1.0) * 100.0).round() as u32;
        let unmutes = volume > 0.0 && self.state.muted;
        if percent == self.state.percent() && !unmutes {
            return false;
        }
        (self.hooks.set_volume)(volume);
        self.state.volume = volume;
        if volume > 0.0 {
            self.state.muted = false;
        }
        true
    }

    pub(super) fn toggle_mute(&mut self) -> bool {
        self.state.muted = !self.state.muted;
        (self.hooks.set_muted)(self.state.muted);
        true
    }

    pub(super) fn press_track(&mut self, x: i32) -> bool {
        let t = self.layout.track;
        self.set_volume(volume_at(x - self.glass.left, t.x, t.w))
    }

    /// Applies `f` to the row `key` in both copies (the order the popover keeps and the rows shown).
    fn patch_app(&mut self, key: &RowKey, f: impl Fn(&mut AppRow)) {
        let rows = self
            .mixer
            .iter_mut()
            .chain(self.view.apps.iter_mut().flatten());
        rows.filter(|r| r.key == *key).for_each(f);
    }

    /// Sets the level of the app row `key`: the mixer through the setter, the popover's copy at once. `true` when the
    /// shown row changed.
    pub(super) fn set_app_volume(&mut self, key: &RowKey, volume: f32) -> bool {
        let Some(row) = self.mixer.iter().find(|r| r.key == *key && !r.gone) else {
            return false;
        };
        let percent = (volume.clamp(0.0, 1.0) * 100.0).round() as u32;
        if percent == row.percent() && !(volume > 0.0 && row.muted) {
            return false;
        }
        (self.hooks.set_app_volume)(key, volume);
        self.patch_app(key, |r| {
            r.volume = volume;
            if volume > 0.0 {
                r.muted = false;
            }
        });
        true
    }

    pub(super) fn toggle_app_mute(&mut self, i: usize) -> bool {
        let Some(row) = self.app(i).filter(|r| !r.gone) else {
            return false;
        };
        let (key, muted) = (row.key.clone(), !row.muted);
        (self.hooks.set_app_muted)(&key, muted);
        self.patch_app(&key, |r| r.muted = muted);
        true
    }

    /// Moves the slider of app row `key` to the pointer at screen x `x`.
    pub(super) fn press_app(&mut self, key: &RowKey, x: i32) -> bool {
        let Some(i) = self
            .view
            .apps
            .as_ref()
            .and_then(|rows| rows.iter().position(|r| r.key == *key))
        else {
            return false;
        };
        let t = self.layout.apps[i].track;
        self.set_app_volume(key, volume_at(x - self.glass.left, t.x, t.w))
    }
}
