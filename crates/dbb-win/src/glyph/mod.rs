//! Our own glyph set: icons drawn from vector primitives (rounded rectangles, circles, arcs,
//! strokes, polygons) and rasterised to antialiased coverage at any size. No font and no image
//! asset is involved, so nothing here comes from Apple or Microsoft.
//!
//! A [`GlyphImage`] has the same format as a [`crate::text::TextImage`]: straight-alpha RGBA,
//! white with the coverage as alpha, so an icon is a quad's image and the quad's fill is the
//! icon colour. Other code can build its own drawings from [`shape::Shape`] and
//! [`raster::coverage`].

mod launcher;
mod media;
pub mod raster;
mod set;
pub mod shape;

#[cfg(test)]
mod tests;

/// The first glyph set. The directional glyphs share one drawing, turned by quarter turns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Glyph {
    /// Check mark (menu rows, the active window).
    Check,
    /// Chevron pointing right (submenus, the tray).
    ChevronRight,
    /// Chevron pointing down.
    ChevronDown,
    /// Chevron pointing left.
    ChevronLeft,
    /// Chevron pointing up.
    ChevronUp,
    /// A window outline with a title bar (window list, New window).
    Window,
    /// A bar low in the box.
    Minimise,
    /// A cross.
    Close,
    /// A power symbol.
    Quit,
    /// A plus sign.
    Plus,
    /// A push pin.
    Pin,
    /// A push pin with a slash.
    Unpin,
    /// A folder (Show in Explorer).
    Folder,
    /// A gear.
    Gear,
    /// A sun with rays.
    Sun,
    /// A crescent.
    Moon,
    /// A circular arrow.
    Restart,
    /// A circled "i".
    Info,
    /// A bell (notifications).
    Bell,
    /// Arrow pointing right.
    ArrowRight,
    /// Arrow pointing down.
    ArrowDown,
    /// Arrow pointing left.
    ArrowLeft,
    /// Arrow pointing up.
    ArrowUp,
    /// Four flat squares in two rows (the top bar's logo: Start). Our own drawing, not a Microsoft asset.
    Windows,
    /// A ring with its right half filled (appearance, light and dark).
    Contrast,
    /// A screen outline with a filled strip along its top edge (the top bar).
    TopBar,
    /// A wide, low rounded outline (the dock).
    DockBar,
    /// A hammer (advanced settings).
    Hammer,
    /// A ring with a cross inside (Force quit).
    ForceQuit,
    /// A loudspeaker without waves (the volume item at 0 %).
    Speaker0,
    /// A loudspeaker with one wave.
    Speaker1,
    /// A loudspeaker with two waves.
    Speaker2,
    /// A loudspeaker with three waves.
    Speaker3,
    /// A loudspeaker with a cross (muted).
    SpeakerMuted,
    /// A Wi-Fi dot without arcs (the network item, connected, no signal).
    Wifi0,
    /// A Wi-Fi dot with one arc.
    Wifi1,
    /// A Wi-Fi dot with two arcs.
    Wifi2,
    /// A Wi-Fi dot with three arcs.
    Wifi3,
    /// A box over a bar over three boxes (a wired connection).
    Ethernet,
    /// The Wi-Fi fan crossed out (no connection).
    NetworkOff,
    /// A globe with an exclamation badge (connected, no internet).
    NoInternet,
    /// A padlock (a secured Wi-Fi network).
    Lock,
    /// A battery outline filled a fifth (the battery item at 20 % and under, down to 11 %).
    Battery1,
    /// A battery filled two fifths.
    Battery2,
    /// A battery filled three fifths.
    Battery3,
    /// A battery filled four fifths.
    Battery4,
    /// A full battery.
    Battery5,
    /// An empty battery outline with an exclamation mark (10 % and under, not charging).
    BatteryCritical,
    /// A full battery with a plug (on mains power, not charging).
    BatteryPlugged,
    /// A battery filled a fifth with a lightning bolt (charging).
    BatteryCharging1,
    /// A battery filled two fifths with a bolt.
    BatteryCharging2,
    /// A battery filled three fifths with a bolt.
    BatteryCharging3,
    /// A battery filled four fifths with a bolt.
    BatteryCharging4,
    /// A full battery with a bolt.
    BatteryCharging5,
    /// A bar and a triangle pointing left (previous track).
    MediaPrevious,
    /// A triangle pointing right, optically centred (play).
    MediaPlay,
    /// Two bars (pause).
    MediaPause,
    /// A triangle pointing right and a bar (next track).
    MediaNext,
    /// Two crossing arrows.
    Shuffle,
    /// Two arrows round a loop.
    Repeat,
    /// The repeat loop with a "1" in it (repeat the track).
    RepeatOne,
    /// An eighth note (a track without a cover).
    MusicNote,
    /// A magnifier (the launcher's search field and the Settings search).
    Search,
    /// A door frame with an arrow leaving it (sign out).
    SignOut,
    /// A big and a small "z" (sleep).
    Sleep,
    /// The restart arrow with a down-arrow badge (update and restart).
    UpdateRestart,
    /// The power symbol with a down-arrow badge (update and shut down).
    UpdateShutDown,
    /// A calculator (the launcher's calculator row).
    Calculator,
    /// A page with a folded corner (a file without a type icon).
    File,
    /// Three sliders (a Control Panel item).
    ControlPanel,
    /// The Bluetooth rune (the radio is on, nothing connected).
    Bluetooth,
    /// The rune crossed out (the radio is off).
    BluetoothOff,
    /// The rune between two dots (a device is connected).
    BluetoothConnected,
    /// A game controller outline.
    Gamepad,
    /// A mouse outline with its wheel.
    Mouse,
    /// A keyboard outline with keys (a keyboard device, not the layout item).
    KeyboardDevice,
    /// A phone outline.
    Phone,
    /// A rounded square with a dot (a device of no known kind).
    DeviceOther,
    /// A microphone (the microphone item; the device row of an input).
    Mic,
    /// A microphone cut by a slash (muted).
    MicMuted,
    /// Headband and two ear cups (an output device kind).
    Headphones,
    /// Headphones with a boom microphone.
    Headset,
    /// A loudspeaker cabinet with a tweeter and a woofer (the built-in or analogue speakers).
    SpeakerDevice,
    /// A monitor on a stand (an output on a display). Named `Monitor`, not `Display`, so it does not read as the
    /// display item (brightness).
    Monitor,
    /// A digital connector with pins (a digital output).
    Digital,
    /// A diamond over two chevrons, like layers (a virtual device).
    Virtual,
    /// A screen with cast waves (a remote device).
    Remote,
    /// An eye (show a hidden device).
    Eye,
    /// An eye with a slash (hide a device).
    EyeSlash,
    /// A ring with a slash (ignore an app).
    Ignore,
    /// A counter-clockwise circular arrow (stop ignoring).
    Restore,
    /// A disc with its left half filled and its right half outlined, ringed by eight short rays (the display item).
    Brightness,
    /// A chip: a square outline with a filled square inside and pins on its four sides (the stats item's CPU).
    StatCpu,
    /// A graphics card: an outline with two fan rings and a bar under it (the stats item's GPU).
    StatGpu,
    /// A memory stick: an outline with chips, teeth and a notch (the stats item's RAM).
    StatMemory,
    /// A thermometer: a tube over a bulb, with two ticks (the stats item's GPU temperature).
    StatTemp,
}

impl Glyph {
    /// Every glyph, in the order of the enum.
    pub const ALL: [Glyph; 96] = [
        Self::Check,
        Self::ChevronRight,
        Self::ChevronDown,
        Self::ChevronLeft,
        Self::ChevronUp,
        Self::Window,
        Self::Minimise,
        Self::Close,
        Self::Quit,
        Self::Plus,
        Self::Pin,
        Self::Unpin,
        Self::Folder,
        Self::Gear,
        Self::Sun,
        Self::Moon,
        Self::Restart,
        Self::Info,
        Self::Bell,
        Self::ArrowRight,
        Self::ArrowDown,
        Self::ArrowLeft,
        Self::ArrowUp,
        Self::Windows,
        Self::Contrast,
        Self::TopBar,
        Self::DockBar,
        Self::Hammer,
        Self::ForceQuit,
        Self::Speaker0,
        Self::Speaker1,
        Self::Speaker2,
        Self::Speaker3,
        Self::SpeakerMuted,
        Self::Wifi0,
        Self::Wifi1,
        Self::Wifi2,
        Self::Wifi3,
        Self::Ethernet,
        Self::NetworkOff,
        Self::NoInternet,
        Self::Lock,
        Self::Battery1,
        Self::Battery2,
        Self::Battery3,
        Self::Battery4,
        Self::Battery5,
        Self::BatteryCritical,
        Self::BatteryPlugged,
        Self::BatteryCharging1,
        Self::BatteryCharging2,
        Self::BatteryCharging3,
        Self::BatteryCharging4,
        Self::BatteryCharging5,
        Self::MediaPrevious,
        Self::MediaPlay,
        Self::MediaPause,
        Self::MediaNext,
        Self::Shuffle,
        Self::Repeat,
        Self::RepeatOne,
        Self::MusicNote,
        Self::Search,
        Self::SignOut,
        Self::Sleep,
        Self::UpdateRestart,
        Self::UpdateShutDown,
        Self::Calculator,
        Self::File,
        Self::ControlPanel,
        Self::Bluetooth,
        Self::BluetoothOff,
        Self::BluetoothConnected,
        Self::Gamepad,
        Self::Mouse,
        Self::KeyboardDevice,
        Self::Phone,
        Self::DeviceOther,
        Self::Mic,
        Self::MicMuted,
        Self::Headphones,
        Self::Headset,
        Self::SpeakerDevice,
        Self::Monitor,
        Self::Digital,
        Self::Virtual,
        Self::Remote,
        Self::Eye,
        Self::EyeSlash,
        Self::Ignore,
        Self::Restore,
        Self::Brightness,
        Self::StatCpu,
        Self::StatGpu,
        Self::StatMemory,
        Self::StatTemp,
    ];
}

/// Straight-alpha RGBA8, white with the glyph coverage as alpha.
pub struct GlyphImage {
    /// `px * px` pixels, row by row from the top.
    pub rgba: Vec<u8>,
    /// Width and height in pixels: both are `px`.
    pub size: [u32; 2],
}

/// Coverage (0 to 255) of `glyph` on a `px` by `px` image. `px` is clamped to `1..=2048`.
pub fn coverage(glyph: Glyph, px: u32) -> Vec<u8> {
    raster::coverage(&glyph.ops(), set::GRID, px)
}

/// Rasterises `glyph` into a square image `px` pixels on a side. The drawing fills the image
/// except for the margin of its design (at least 1.5/24 of the side), so no ink touches the
/// border. `None` for a zero size.
pub fn rasterize(glyph: Glyph, px: u32) -> Option<GlyphImage> {
    if px == 0 {
        return None;
    }
    let px = px.min(2048);
    let rgba = coverage(glyph, px)
        .into_iter()
        .flat_map(|a| [255, 255, 255, a])
        .collect();
    Some(GlyphImage {
        rgba,
        size: [px, px],
    })
}
