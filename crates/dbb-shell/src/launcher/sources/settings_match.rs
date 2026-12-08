//! Which built-in Settings page a page of the Settings app's own index belongs to (`docs/start-launcher.md` 4.3).
//!
//! The index files name a page by a page id (`SettingsPagePowerAndBattery`) or by a deep link (`Microsoft.System`).
//! This table, read on the build PC's index (Windows 11 build 26300), says which `ms-settings:` page of
//! `settings_fallback` each stands for. It only decides whose keywords a resolved string joins; the id is never
//! opened. A page id the table does not know adds nothing, and a name that no longer exists is harmless.

use dbb_launcher::settings_fallback;

/// (page id or deep link of the index, `ms-settings:` URI of the built-in page).
const MATCHES: &[(&str, &str)] = &[
    ("SettingsPageAbout", "ms-settings:about"),
    ("Microsoft.System", "ms-settings:about"),
    ("SettingsPagePCSystemDisplay", "ms-settings:display"),
    ("SettingsPageAudio", "ms-settings:sound"),
    ("SettingsPageAppsNotifications", "ms-settings:notifications"),
    ("SettingsPagePowerAndBattery", "ms-settings:powersleep"),
    (
        "SettingsPageStorageSenseStorageOverview",
        "ms-settings:storagesense",
    ),
    ("SettingsPageMultiTasking", "ms-settings:multitasking"),
    ("SettingsPageClipboard", "ms-settings:clipboard"),
    ("SettingsPageRemoteDesktop", "ms-settings:remotedesktop"),
    ("SettingsPagePCSystemBluetooth", "ms-settings:bluetooth"),
    ("SettingsPageDevicesPrinters", "ms-settings:printers"),
    (
        "SettingsPageDevicesTouchpad",
        "ms-settings:devices-touchpad",
    ),
    ("SettingsPagePersonalizationTextInput", "ms-settings:typing"),
    ("SettingsPageDevicesPen", "ms-settings:pen"),
    ("SettingsPagePCSystemAutoPlay", "ms-settings:autoplay"),
    ("Microsoft.AutoPlay", "ms-settings:autoplay"),
    ("SettingsPageUsb", "ms-settings:usb"),
    ("SettingsPageNetworkWiFi", "ms-settings:network-wifi"),
    (
        "SettingsPageNetworkEthernet",
        "ms-settings:network-ethernet",
    ),
    ("SettingsPageNetworkVPN", "ms-settings:network-vpn"),
    (
        "SettingsPageNetworkAirplaneMode",
        "ms-settings:network-airplanemode",
    ),
    (
        "SettingsPageNetworkMobileHotspot",
        "ms-settings:network-mobilehotspot",
    ),
    ("SettingsPageNetworkProxy", "ms-settings:network-proxy"),
    (
        "SettingsPageBackground",
        "ms-settings:personalization-background",
    ),
    ("SettingsPageColors", "ms-settings:personalization-colors"),
    ("SettingsPageThemes", "ms-settings:themes"),
    ("SettingsPageLockScreen", "ms-settings:lockscreen"),
    ("SettingsPageStart", "ms-settings:personalization-start"),
    ("SettingsPageTaskbar", "ms-settings:taskbar"),
    ("SettingsPageFonts", "ms-settings:fonts"),
    ("SettingsPageAppsDefaults", "ms-settings:defaultapps"),
    (
        "SettingsPageOptionalFeatures",
        "ms-settings:optionalfeatures",
    ),
    ("SettingsPageStartup", "ms-settings:startupapps"),
    ("SettingsPageMaps", "ms-settings:maps"),
    (
        "SettingsPageAccountsEmailApp",
        "ms-settings:emailandaccounts",
    ),
    ("SettingsPageSignInOptions", "ms-settings:signinoptions"),
    ("SettingsPageOtherUsers", "ms-settings:otherusers"),
    ("SettingsPageWorkAccess", "ms-settings:workplace"),
    ("SettingsPageTimeRegionDateTime", "ms-settings:dateandtime"),
    (
        "SettingsPageTimeRegionLanguage",
        "ms-settings:regionlanguage",
    ),
    ("SettingsPageSpeech", "ms-settings:speech"),
    ("SettingsPageGameBar", "ms-settings:gaming-gamebar"),
    ("SettingsPageGameMode", "ms-settings:gaming-gamemode"),
    (
        "SettingsPageEaseOfAccessNarrator",
        "ms-settings:easeofaccess-narrator",
    ),
    (
        "SettingsPageEaseOfAccessKeyboard",
        "ms-settings:easeofaccess-keyboard",
    ),
    ("SettingsPagePrivacyGeneral", "ms-settings:privacy"),
    ("SettingsPagePrivacyWebcam", "ms-settings:privacy-webcam"),
    (
        "SettingsPagePrivacyMicrophone",
        "ms-settings:privacy-microphone",
    ),
    (
        "SettingsPagePrivacyLocation",
        "ms-settings:privacy-location",
    ),
    ("SettingsPageWindowsDefender", "ms-settings:windowsdefender"),
    ("SettingsPageFindMyDevice", "ms-settings:findmydevice"),
    ("SettingsPageTroubleshoot", "ms-settings:troubleshoot"),
    ("Microsoft.Recovery", "ms-settings:recovery"),
    ("SettingsPageActivate", "ms-settings:activation"),
];

/// The built-in page (its `ms-settings:` URI) an index page named by `id` belongs to. A page whose id is itself an
/// `ms-settings:` URI of the built-in list matches that page. Case-insensitive; `None` when the table does not know
/// the id.
pub(super) fn match_page(id: &str) -> Option<&'static str> {
    let id = id.trim();
    let listed = |uri: &str| {
        settings_fallback::pages()
            .iter()
            .find(|(u, _, _)| u.eq_ignore_ascii_case(uri))
            .map(|(u, _, _)| *u)
    };
    if id
        .get(..12)
        .is_some_and(|p| p.eq_ignore_ascii_case("ms-settings:"))
    {
        return listed(id);
    }
    MATCHES
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(id))
        .and_then(|(_, uri)| listed(uri))
}

#[cfg(test)]
mod tests;
