//! What the keyboard, Bluetooth and stats items show: the app computes it from the OS layers and the settings and hands it
//! over; the bars are drawn again only when it differs from what they show.

use dbb_config::Settings;
use dbb_win::glyph::Glyph;

use super::TopBars;
use crate::bar::window::BarWindow;
use crate::top_bar::compose::StatsInputs;

impl TopBars {
    /// The keyboard item's text changed (`None`: the item is gone).
    pub fn on_keyboard(
        &mut self,
        bars: &mut [BarWindow],
        settings: &Settings,
        text: Option<String>,
    ) {
        if text != self.status.keyboard {
            self.status.keyboard = text;
            self.refresh(bars, settings);
        }
    }

    /// The Bluetooth item's glyph changed (`None`: the item is gone).
    pub fn on_bluetooth(
        &mut self,
        bars: &mut [BarWindow],
        settings: &Settings,
        glyph: Option<Glyph>,
    ) {
        if glyph != self.status.bluetooth {
            self.status.bluetooth = glyph;
            self.refresh(bars, settings);
        }
    }

    /// The stats item's segments changed (`None`: the item is gone).
    pub fn on_stats(
        &mut self,
        bars: &mut [BarWindow],
        settings: &Settings,
        stats: Option<StatsInputs>,
    ) {
        if stats != self.status.stats {
            self.status.stats = stats;
            self.refresh(bars, settings);
        }
    }

    /// The monitors whose bar placed the stats item (it fitted): the sampling gate stops when every one of them is behind a
    /// fullscreen app.
    pub fn stats_devices(&self) -> Vec<String> {
        self.states
            .iter()
            .filter(|(_, s)| s.frame.as_ref().is_some_and(|f| f.stats.is_some()))
            .map(|(device, _)| device.clone())
            .collect()
    }
}
