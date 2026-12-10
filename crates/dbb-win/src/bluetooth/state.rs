//! The state the Bluetooth item and its popover show, and the pure rules that build it: the kind of a device, the
//! battery byte, the name and the order of the rows.

/// The longest device name kept, in characters.
pub const MAX_NAME: usize = 64;

/// What the radio is doing (`Windows.Devices.Radios.RadioState`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RadioState {
    /// The first read is pending, or the Bluetooth service does not answer.
    #[default]
    Unknown,
    On,
    Off,
    /// Off and not switchable: airplane mode, or a hardware switch.
    Disabled,
}

/// Whether this process may switch the radio (`Radio::RequestAccessAsync`; reading is always allowed).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Access {
    #[default]
    Unknown,
    Allowed,
    /// Denied by the user ("Let apps control device radios") or by the system.
    Denied,
}

/// What a device is, for its glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Headphones,
    Keyboard,
    Mouse,
    Gamepad,
    Phone,
    Other,
}

/// What a connect or disconnect asked for here is doing to a device. Only set while the popover is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Link {
    #[default]
    Idle,
    Connecting,
    Disconnecting,
    /// The request was refused, or nothing changed before the deadline. Shown for a few seconds.
    Failed,
}

/// One paired device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// The device watcher's id (what [`connect`](super::connect) takes).
    pub id: String,
    /// Cleaned and capped at [`MAX_NAME`] characters. May be empty.
    pub name: String,
    pub kind: Kind,
    pub connected: bool,
    /// 0 to 100. Read only while the popover is open.
    pub battery: Option<u8>,
    /// The device has an audio endpoint, so Connect and Disconnect work. Known only while the popover is open.
    pub audio: bool,
    pub link: Link,
}

/// What the top bar and the popover show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// A Bluetooth adapter and its radio were found. `false`: the item stays hidden.
    pub available: bool,
    pub radio: RadioState,
    pub access: Access,
    /// The popover is open: batteries, `audio` and `link` are read and kept up to date.
    pub detailed: bool,
    /// Counts the `set_radio` calls that failed, so the switch can snap back (a failure changes nothing else).
    pub set_failed: u32,
    /// The paired devices, connected first, then by name ([`order`]). Empty unless the radio is on.
    pub devices: Vec<Device>,
}

impl State {
    pub(super) const fn empty() -> Self {
        Self {
            available: false,
            radio: RadioState::Unknown,
            access: Access::Unknown,
            detailed: false,
            set_failed: 0,
            devices: Vec::new(),
        }
    }

    /// At least one paired device is connected (always `false` while the radio is not on).
    pub fn any_connected(&self) -> bool {
        self.radio == RadioState::On && self.devices.iter().any(|d| d.connected)
    }
}

// --- pure parts ---------------------------------------------------------------------------------------------------

/// The kind of a device from its Class of Device (classic: `cod_major`, `cod_minor`) or its appearance (LE).
///
/// `cod_minor` is read as the raw Class-of-Device bits (docs 5.2: bits 6..7 pointing device, bits 2..5 subtype). Windows
/// may hand the minor class without its two low bits (`System.Devices.Aep.Bluetooth.Cod.Minor`) [U: no paired
/// peripheral was at hand to see which], so a minor that says nothing as raw bits is read that way too.
pub fn kind_of(cod_major: Option<u32>, cod_minor: Option<u32>, appearance: Option<u32>) -> Kind {
    match cod_major {
        Some(4) => return Kind::Headphones,
        Some(2) => return Kind::Phone,
        Some(5) => {
            let minor = cod_minor.unwrap_or(0);
            return match peripheral(minor) {
                Kind::Other => peripheral(minor << 2),
                kind => kind,
            };
        }
        _ => {}
    }
    match appearance {
        Some(0x03C1) => Kind::Keyboard,
        Some(0x03C2) => Kind::Mouse,
        Some(0x03C3 | 0x03C4) => Kind::Gamepad,
        // Category 0x25 (wearable audio) is 0x0940..=0x097F, headphones 0x0941..=0x0943 among them.
        Some(a) if a >> 6 == 0x25 => Kind::Headphones,
        _ => Kind::Other,
    }
}

/// A peripheral (major class 5) by the raw minor bits.
fn peripheral(minor: u32) -> Kind {
    match ((minor >> 6) & 3, (minor >> 2) & 0xF) {
        (1, _) => Kind::Keyboard,
        (2, _) => Kind::Mouse,
        (_, 1 | 2) => Kind::Gamepad,
        _ => Kind::Other,
    }
}

/// A battery level that a device or the system reported: 0 to 100, anything else is ignored.
pub fn battery_of(raw: u32) -> Option<u8> {
    u8::try_from(raw).ok().filter(|level| *level <= 100)
}

/// A device name for the popover: control characters become spaces, runs of white space one space, cut at [`MAX_NAME`]
/// characters.
pub fn clean_name(raw: &str) -> String {
    let spaced: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let joined = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(MAX_NAME).collect()
}

/// An id of an LE device (the watcher's ids start with the protocol: `BluetoothLE#...` or `Bluetooth#...`).
pub(super) fn is_le(id: &str) -> bool {
    id.starts_with("BluetoothLE#")
}

/// The order of the rows: connected first, then by name (case-insensitive), then by id so that it never flickers.
pub fn order(devices: &mut [Device]) {
    devices.sort_by_cached_key(|d| (!d.connected, d.name.to_lowercase(), d.id.clone()));
}
