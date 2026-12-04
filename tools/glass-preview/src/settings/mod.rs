//! Everything the owner can tune, in one table that drives the sliders, the per-slider
//! reset and `settings.json`, so the three cannot drift apart.

mod fields;
mod json;
#[cfg(test)]
mod tests;

pub use fields::{Field, Group, FIELDS};
// Every name that was `pub` in the old single file stays reachable as `settings::name`.
#[allow(unused_imports)]
pub use json::{from_json, load_file, save_file, to_json};

use std::path::PathBuf;

use dbb_glass::params::{GlassParams, RefParams};

/// Files live next to the crate, wherever the tool is started from.
pub fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn settings_path() -> PathBuf {
    crate_dir().join("settings.json")
}

pub fn out_dir() -> PathBuf {
    crate_dir().join("out")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Card {
    Off,
    Dark,
    Light,
    /// Self-test only (not selectable, not in the file): the whole window drawn in solid
    /// magenta, so a backdrop grab that contains the bubble is easy to recognise.
    Probe,
}

impl Card {
    pub fn name(self) -> &'static str {
        match self {
            Card::Off => "off",
            Card::Dark => "dark",
            Card::Light => "light",
            Card::Probe => "probe",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "off" => Some(Card::Off),
            "dark" => Some(Card::Dark),
            "light" => Some(Card::Light),
            _ => None,
        }
    }

    /// Flat grey, in display (gamma) values: what is written to the 8-bit target. The card
    /// is also the backdrop the glass refracts.
    pub fn level(self) -> Option<f32> {
        match self {
            Card::Off | Card::Probe => None,
            Card::Dark => Some(0.12),
            Card::Light => Some(0.90),
        }
    }

    /// Colour the window is cleared to under the glass.
    pub fn clear_rgb(self) -> Option<[f32; 3]> {
        match self {
            Card::Off => None,
            Card::Probe => Some([1.0, 0.0, 1.0]),
            Card::Dark | Card::Light => self.level().map(|l| [l, l, l]),
        }
    }
}

/// Where the veil's light/dark scheme comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchemeMode {
    /// Follows the mean luma of the backdrop under the glass (hysteresis, cross-fade).
    Auto,
    /// Pinned to the light scheme (`scheme` 1).
    Light,
    /// Pinned to the dark scheme (`scheme` 0).
    Dark,
}

impl SchemeMode {
    pub const ALL: [SchemeMode; 3] = [SchemeMode::Auto, SchemeMode::Light, SchemeMode::Dark];

    pub fn name(self) -> &'static str {
        match self {
            SchemeMode::Auto => "auto",
            SchemeMode::Light => "light",
            SchemeMode::Dark => "dark",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }
}

#[derive(Clone)]
pub struct Settings {
    pub glass: GlassParams,
    /// Look values of the reference shader (only the tunable ones are used; its shape comes
    /// from the glass shape, see `RefParams::for_glass`).
    pub reference: RefParams,
    pub blur_enabled: bool,
    pub use_reference: bool,
    /// Live backdrop only: freeze the live capture.
    pub pause_capture: bool,
    /// Snapshot backdrop: re-grab the desktop when a drag ends.
    pub auto_refresh_on_drop: bool,
    pub card: Card,
    /// Where `glass.scheme` comes from. `glass.scheme` itself is the value rendered right
    /// now (the app keeps it in step with the mode and the backdrop), so the file holds a
    /// readout, not an input.
    pub scheme_mode: SchemeMode,
    /// Draw the bubble through the glass-shader layer scene: the panel with icons and a label
    /// on top and a glass button above them (`demo.rs`). Off = the single glass, as before.
    pub layers_demo: bool,
    /// Demo: show the glass button.
    pub demo_glass_button: bool,
    /// Demo: the button goes below the icons (z 5), so the icons are drawn over it.
    pub demo_button_under_icons: bool,
    /// Demo: the icons go below the panel (z -10), so the panel refracts them.
    pub demo_icons_under_panel: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            glass: GlassParams::default(),
            reference: RefParams::default(),
            blur_enabled: true,
            use_reference: false,
            pause_capture: false,
            auto_refresh_on_drop: true,
            card: Card::Off,
            scheme_mode: SchemeMode::Auto,
            layers_demo: false,
            demo_glass_button: true,
            demo_button_under_icons: false,
            demo_icons_under_panel: false,
        }
    }
}

impl Settings {
    /// The parameters the renderer gets: the blur checkbox wins over Appearance.
    pub fn effective_glass(&self) -> GlassParams {
        let mut p = self.glass.clone();
        if !self.blur_enabled {
            p.blur_scale = 0.0;
        }
        p
    }

    pub fn ref_params(&self) -> RefParams {
        let g = &self.glass;
        let shape =
            RefParams::for_glass(g.size_px, g.corner_radius_px, g.resolve().lens_depth_px);
        RefParams {
            sharp: self.reference.sharp,
            f0: self.reference.f0,
            dispersion: self.reference.dispersion,
            spec_power: self.reference.spec_power,
            edge_highlight: self.reference.edge_highlight,
            rim_strength: self.reference.rim_strength,
            fresnel: self.reference.fresnel,
            ..shape
        }
    }

    pub fn glass_size(&self) -> [u32; 2] {
        [
            self.glass.size_px[0].round().max(1.0) as u32,
            self.glass.size_px[1].round().max(1.0) as u32,
        ]
    }

    /// Azimuth of the light in degrees, clockwise on screen from "right" (0 = right, 90 =
    /// down, 180 = left, 270 = up). The shader only uses the screen-plane part of
    /// `light_dir`, so there is no elevation.
    pub fn light_azimuth(&self) -> f32 {
        let [x, y, _] = self.glass.light_dir;
        y.atan2(x).to_degrees().rem_euclid(360.0)
    }

    /// Turns the light to `az` degrees; the unused z component stays as it was.
    pub fn set_light_azimuth(&mut self, az: f32) {
        let az = az.to_radians();
        self.glass.light_dir = [az.cos(), az.sin(), self.glass.light_dir[2]];
    }
}
