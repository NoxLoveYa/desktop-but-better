//! The keys of the Sound popover (docs/audio-items.md 3.4): Tab walks the ring, Up and Down move within the list of
//! outputs and within the apps, the slider keys act on the focused slider, Enter and Space press the focused control,
//! `M` mutes the focused app (or the master) and `H` hides the focused output.

use super::layout::Target;
use super::slider::key_target;
use super::{closing, Reply, Volume, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_SPACE, VK_TAB, VK_UP};

impl Volume {
    /// A key: `Ok(changed)` to go on with the reply built from it, `Err(reply)` to answer at once (close, open a page).
    pub(super) fn key(&mut self, vk: u32) -> Result<bool, Reply> {
        match vk {
            VK_ESCAPE => Err(closing()),
            VK_TAB => {
                let ring = self.layout.ring();
                self.focus = next_focus(&ring, self.focus);
                Ok(true)
            }
            VK_RETURN | VK_SPACE => match self.focus.filter(|t| self.actionable(*t)) {
                Some(t) => self.activate(t),
                None => Ok(false),
            },
            VK_UP | VK_DOWN => {
                let ring = self.layout.ring();
                match step_in_group(&ring, self.focus, vk == VK_DOWN) {
                    Some(t) => Ok(self.focus.replace(t) != Some(t)),
                    None => Ok(self.slider_key(vk)),
                }
            }
            _ => Ok(self.slider_key(vk)),
        }
    }

    /// A slider key (arrows, Page, Home, End) for the focused app slider, or the master when nothing or the master
    /// controls have the focus.
    fn slider_key(&mut self, vk: u32) -> bool {
        match self.focus {
            Some(Target::AppTrack(i)) => {
                let Some(row) = self.app(i).cloned() else {
                    return false;
                };
                key_target(vk, row.percent())
                    .is_some_and(|p| self.set_app_volume(&row.key, p as f32 / 100.0))
            }
            None | Some(Target::Track | Target::Mute) => key_target(vk, self.state.percent())
                .is_some_and(|p| self.set_volume(p as f32 / 100.0)),
            Some(_) => false,
        }
    }

    pub(super) fn on_char(&mut self, c: char) -> bool {
        match c {
            'm' | 'M' => match self.focus {
                Some(Target::AppTrack(i) | Target::AppMute(i)) => self.toggle_app_mute(i),
                _ => self.toggle_mute(),
            },
            'h' | 'H' => match self.focus {
                Some(Target::List(i) | Target::ListButton(i)) => self.hide_row(i),
                _ => false,
            },
            _ => false,
        }
    }
}

/// Where Tab goes from `focus`: the next control of `ring`, round; the first when nothing (or something that left the
/// ring) has the focus.
pub fn next_focus(ring: &[Target], focus: Option<Target>) -> Option<Target> {
    let at = focus.and_then(|f| ring.iter().position(|t| *t == f));
    match at {
        Some(i) => ring.get((i + 1) % ring.len()).copied(),
        None => ring.first().copied(),
    }
}

/// Up (`down == false`) or Down from `focus` within its group: the current output and the list, or the app sliders.
/// `None` when the focus is in neither; the end of a group stays where it is.
pub fn step_in_group(ring: &[Target], focus: Option<Target>, down: bool) -> Option<Target> {
    let group = |t: Target| match t {
        Target::Current | Target::List(_) => Some(0),
        Target::AppTrack(_) => Some(1),
        _ => None,
    };
    let f = focus?;
    let g = group(f)?;
    let members: Vec<Target> = ring
        .iter()
        .copied()
        .filter(|t| group(*t) == Some(g))
        .collect();
    let at = members.iter().position(|t| *t == f)?;
    let to = if down {
        (at + 1).min(members.len() - 1)
    } else {
        at.saturating_sub(1)
    };
    Some(members[to])
}
