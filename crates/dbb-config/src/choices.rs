//! The keys whose value is one of a few names: the `Choice` trait, the `choice_enum!` macro and every enum.

/// A key whose value is one of a few names. `from_name` is exact (lower case).
pub trait Choice: Copy + Default + 'static {
    const NAMES: &'static [&'static str];
    fn name(self) -> &'static str;
    fn from_name(s: &str) -> Option<Self>;
}

macro_rules! choice_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vm:meta])* $var:ident => $s:literal),+ $(,)? } default $def:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($(#[$vm])* $var),+ }

        impl Default for $name {
            fn default() -> Self {
                Self::$def
            }
        }

        impl Choice for $name {
            const NAMES: &'static [&'static str] = &[$($s),+];

            fn name(self) -> &'static str {
                match self { $(Self::$var => $s),+ }
            }

            fn from_name(s: &str) -> Option<Self> {
                match s { $($s => Some(Self::$var),)+ _ => None }
            }
        }
    };
}

choice_enum! {
    /// `glass.mode`.
    GlassMode {
        /// Option B: the host backdrop brush (default).
        Dwm => "dwm",
        /// Our own refraction (M2).
        Refraction => "refraction",
    } default Dwm
}

choice_enum! {
    /// `glass.scheme`: light or dark text and veil.
    Scheme {
        Auto => "auto",
        Light => "light",
        Dark => "dark",
    } default Auto
}

choice_enum! {
    /// `dock.space`: what the dock does to the work area.
    DockSpace {
        /// Reserve the strip like the Windows taskbar (default).
        Reserve => "reserve",
        /// Float over windows (M3).
        Overlay => "overlay",
        /// Hide at the edge (M3).
        Autohide => "autohide",
    } default Reserve
}

choice_enum! {
    /// `dock.monitor`. W13 changes the default to `Follow`.
    DockMonitor {
        Primary => "primary",
        Follow => "follow",
        /// One dock on every monitor.
        All => "all",
    } default Primary
}

choice_enum! {
    /// `dock.hover_effect`.
    HoverEffect {
        Magnify => "magnify",
        /// 3 px up.
        Lift => "lift",
        /// 8 % scale on the hovered icon only.
        Grow => "grow",
        None => "none",
    } default Magnify
}

choice_enum! {
    /// `dock.label_weight`.
    LabelWeight {
        Regular => "regular",
        Semibold => "semibold",
        Bold => "bold",
    } default Regular
}

choice_enum! {
    /// `dock.label_style`.
    LabelStyle {
        /// Text and shadow on the wallpaper.
        Plain => "plain",
        /// A small translucent pill behind the text.
        Pill => "pill",
    } default Plain
}

choice_enum! {
    /// `top_bar.keyboard_label`: how the keyboard layout item names the current layout.
    KeyboardLabel {
        /// The short code (`FR`, `EN-US`, `FR2`; default).
        Code => "code",
        /// The layout's own name.
        Name => "name",
    } default Code
}

choice_enum! {
    /// `top_bar.stats_style`: how the stats item shows its values.
    StatsStyle {
        /// Numbers (default).
        Text => "text",
        /// Small graphs of the last 20 seconds.
        Graph => "graph",
    } default Text
}

choice_enum! {
    /// `top_bar.stats_temp_unit`: the unit of the temperatures in the stats item and its popover.
    StatsTempUnit {
        /// Degrees Celsius (default).
        Celsius => "celsius",
        Fahrenheit => "fahrenheit",
    } default Celsius
}

choice_enum! {
    /// `monitors`: which monitors get a top bar.
    Monitors {
        All => "all",
        Primary => "primary",
    } default All
}

choice_enum! {
    /// `dock.indicator_style`: the mark under a running app.
    IndicatorStyle {
        /// The short bar of today's dock (default).
        Bar => "bar",
        /// A small circle.
        Dot => "dot",
        None => "none",
    } default Bar
}

choice_enum! {
    /// `dock.indicator_color`.
    IndicatorColor {
        /// The text colour of the dock (default).
        Ink => "ink",
        /// The accent colour (`accent.color`).
        Accent => "accent",
    } default Ink
}

choice_enum! {
    /// `top_bar.microphone_show`: when the microphone item is in the bar (`docs/audio-items.md` 5.1).
    MicShow {
        /// While an app uses the microphone or it is muted (default).
        Active => "active",
        /// Always.
        Always => "always",
    } default Active
}

choice_enum! {
    /// `dock.multi_window_click`: a left click on an app with two or more windows (`docs/window-switching.md` 2.3).
    MultiWindowClick {
        /// The glass window list (default).
        List => "list",
        /// Activates the most recent window, or minimises them all when the app is in front.
        Recent => "recent",
    } default List
}

choice_enum! {
    /// `launcher.web_engine`: the engine the launcher's `?` opens in the browser (`docs/launcher-extras.md` 3.4).
    WebEngine {
        /// No account, no personalised tracking (default).
        DuckDuckGo => "duckduckgo",
        Google => "google",
        Bing => "bing",
        Brave => "brave",
        Startpage => "startpage",
    } default DuckDuckGo
}
