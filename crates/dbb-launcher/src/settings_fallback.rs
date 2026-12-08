//! The built-in list of ms-settings pages, the v1 source of the Settings rows (§4.3). The Settings XML files only add
//! keywords to these pages; they never create a row.
//!
//! Pages and URIs come from Microsoft's documented `ms-settings:` URI list ("Launch the Windows Settings app"). The
//! names and keywords are English and live only in this file, so a translation is one table. One entry per Windows 11
//! page: `regionformatting` and `regionlanguage` open the same page, so only `regionlanguage` is listed.

/// One page: its `ms-settings:` URI, its English name and extra search words (lower case).
pub type Page = (&'static str, &'static str, &'static [&'static str]);

/// Every built-in page, in the order of the Settings app's own sections.
pub fn pages() -> &'static [Page] {
    PAGES
}

const PAGES: &[Page] = &[
    (
        "ms-settings:about",
        "About",
        &["pc name", "specs", "device", "version", "windows version"],
    ),
    (
        "ms-settings:display",
        "Display",
        &[
            "screen",
            "resolution",
            "scale",
            "monitor",
            "brightness",
            "refresh rate",
        ],
    ),
    (
        "ms-settings:nightlight",
        "Night light",
        &["blue light", "warm", "color temperature"],
    ),
    (
        "ms-settings:sound",
        "Sound",
        &[
            "volume",
            "audio",
            "speakers",
            "microphone",
            "output",
            "input",
        ],
    ),
    (
        "ms-settings:notifications",
        "Notifications",
        &["alerts", "focus assist", "do not disturb"],
    ),
    (
        "ms-settings:powersleep",
        "Power & battery",
        &["battery", "power plan", "screen timeout", "sleep"],
    ),
    (
        "ms-settings:apps-volume",
        "Volume mixer",
        &["app volume", "per-app volume", "mixer", "sound levels"],
    ),
    (
        "ms-settings:storagesense",
        "Storage",
        &["disk", "space", "storage sense", "cleanup", "drives"],
    ),
    (
        "ms-settings:multitasking",
        "Multitasking",
        &["snap", "virtual desktops", "windows layout"],
    ),
    (
        "ms-settings:clipboard",
        "Clipboard",
        &["history", "paste", "sync"],
    ),
    (
        "ms-settings:remotedesktop",
        "Remote Desktop",
        &["rdp", "remote access"],
    ),
    (
        "ms-settings:bluetooth",
        "Bluetooth & devices",
        &["pair", "devices", "wireless", "connect"],
    ),
    (
        "ms-settings:printers",
        "Printers & scanners",
        &["print", "scan", "printer"],
    ),
    (
        "ms-settings:mousetouchpad",
        "Mouse",
        &["pointer", "cursor", "scroll", "buttons", "touchpad"],
    ),
    (
        "ms-settings:devices-touchpad",
        "Touchpad",
        &["gestures", "tap", "scroll"],
    ),
    (
        "ms-settings:typing",
        "Typing",
        &["autocorrect", "spelling", "text suggestions"],
    ),
    (
        "ms-settings:pen",
        "Pen & Windows Ink",
        &["stylus", "ink", "handwriting"],
    ),
    (
        "ms-settings:autoplay",
        "AutoPlay",
        &["removable", "media", "memory card"],
    ),
    (
        "ms-settings:usb",
        "USB",
        &["usb devices", "connected devices"],
    ),
    (
        "ms-settings:network-status",
        "Network & internet",
        &["connection", "status", "adapter", "internet"],
    ),
    (
        "ms-settings:network-wifi",
        "Wi-Fi",
        &["wireless", "wifi", "networks", "hotspot"],
    ),
    (
        "ms-settings:network-ethernet",
        "Ethernet",
        &["cable", "lan", "wired"],
    ),
    (
        "ms-settings:network-vpn",
        "VPN",
        &["virtual private network", "tunnel"],
    ),
    (
        "ms-settings:network-airplanemode",
        "Airplane mode",
        &["flight mode", "wireless off"],
    ),
    (
        "ms-settings:network-mobilehotspot",
        "Mobile hotspot",
        &["share internet", "tethering"],
    ),
    (
        "ms-settings:network-proxy",
        "Proxy",
        &["proxy server", "manual proxy"],
    ),
    (
        "ms-settings:personalization",
        "Personalization",
        &["customize", "appearance", "look"],
    ),
    (
        "ms-settings:personalization-background",
        "Background",
        &["wallpaper", "desktop picture", "slideshow"],
    ),
    (
        "ms-settings:personalization-colors",
        "Colors",
        &["accent", "dark mode", "light mode", "transparency"],
    ),
    (
        "ms-settings:themes",
        "Themes",
        &["theme", "contrast", "sounds", "cursor"],
    ),
    (
        "ms-settings:lockscreen",
        "Lock screen",
        &["screensaver", "login screen", "spotlight"],
    ),
    (
        "ms-settings:personalization-start",
        "Start",
        &["start menu", "pinned", "recommended", "layout"],
    ),
    (
        "ms-settings:taskbar",
        "Taskbar",
        &["icons", "alignment", "search box", "system tray", "widgets"],
    ),
    ("ms-settings:fonts", "Fonts", &["typeface", "install font"]),
    (
        "ms-settings:appsfeatures",
        "Installed apps",
        &["uninstall", "programs", "apps and features", "remove"],
    ),
    (
        "ms-settings:defaultapps",
        "Default apps",
        &["file types", "browser", "open with", "associations"],
    ),
    (
        "ms-settings:optionalfeatures",
        "Optional features",
        &["add feature", "windows features"],
    ),
    (
        "ms-settings:startupapps",
        "Startup apps",
        &["autostart", "boot", "run at login", "startup programs"],
    ),
    (
        "ms-settings:maps",
        "Offline maps",
        &["download maps", "map storage"],
    ),
    (
        "ms-settings:yourinfo",
        "Your info",
        &["account", "profile picture", "name", "avatar"],
    ),
    (
        "ms-settings:emailandaccounts",
        "Email & accounts",
        &["add account", "mail", "calendar", "microsoft account"],
    ),
    (
        "ms-settings:signinoptions",
        "Sign-in options",
        &["password", "pin", "windows hello", "fingerprint", "face"],
    ),
    (
        "ms-settings:otherusers",
        "Other users",
        &["family", "add user", "guest", "accounts"],
    ),
    (
        "ms-settings:workplace",
        "Access work or school",
        &["work account", "school account", "domain", "mdm"],
    ),
    (
        "ms-settings:backup",
        "Windows Backup",
        &["back up", "restore", "onedrive", "files"],
    ),
    (
        "ms-settings:dateandtime",
        "Date & time",
        &["clock", "time zone", "calendar", "sync clock"],
    ),
    (
        "ms-settings:regionlanguage",
        "Language & region",
        &[
            "region",
            "country",
            "regional format",
            "units",
            "currency",
            "display language",
            "keyboard layout",
            "input",
        ],
    ),
    (
        "ms-settings:speech",
        "Speech",
        &["voice", "microphone", "recognition", "text to speech"],
    ),
    (
        "ms-settings:gaming-gamebar",
        "Game Bar",
        &["xbox", "record", "capture", "overlay"],
    ),
    (
        "ms-settings:gaming-gamemode",
        "Game Mode",
        &["performance", "games", "fps"],
    ),
    (
        "ms-settings:easeofaccess-display",
        "Accessibility: text size",
        &["magnify", "larger text", "ease of access"],
    ),
    (
        "ms-settings:easeofaccess-narrator",
        "Narrator",
        &["screen reader", "accessibility"],
    ),
    (
        "ms-settings:easeofaccess-keyboard",
        "Accessibility: keyboard",
        &["sticky keys", "filter keys", "on-screen"],
    ),
    (
        "ms-settings:privacy",
        "Privacy & security",
        &["permissions", "tracking", "telemetry", "diagnostics"],
    ),
    (
        "ms-settings:privacy-webcam",
        "Camera privacy",
        &["webcam", "camera access", "permission"],
    ),
    (
        "ms-settings:privacy-microphone",
        "Microphone privacy",
        &["mic access", "permission", "recording"],
    ),
    (
        "ms-settings:privacy-location",
        "Location",
        &["gps", "location access", "permission"],
    ),
    (
        "ms-settings:windowsdefender",
        "Windows Security",
        &["antivirus", "firewall", "defender", "virus", "protection"],
    ),
    (
        "ms-settings:findmydevice",
        "Find my device",
        &["locate", "lost", "track"],
    ),
    (
        "ms-settings:developers",
        "For developers",
        &["developer mode", "dev drive", "sudo"],
    ),
    (
        "ms-settings:windowsupdate",
        "Windows Update",
        &["updates", "patch", "download", "install", "restart"],
    ),
    (
        "ms-settings:delivery-optimization",
        "Delivery Optimization",
        &["update sharing", "bandwidth"],
    ),
    (
        "ms-settings:troubleshoot",
        "Troubleshoot",
        &["fix", "problem", "diagnose", "repair"],
    ),
    (
        "ms-settings:recovery",
        "Recovery",
        &["reset pc", "restore", "advanced startup", "reinstall"],
    ),
    (
        "ms-settings:activation",
        "Activation",
        &["product key", "license", "genuine"],
    ),
];
