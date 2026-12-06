//! The browsers whose window title lacks the active tab (Arc and Dia: it is always just the app name). Chrome, Edge and
//! Firefox put the tab in the window title; the window title path shows it and they are not here.

use crate::apps::AppId;

/// Image names (lower case) of the browsers that hide the tab title.
const EXES: [&str; 2] = ["arc.exe", "dia.exe"];
/// Package family prefixes (lower case, as an AppId keeps an AUMID) of the same browsers: `TheBrowserCompany.Arc_*`,
/// `TheBrowserCompany.Dia_*`.
const PACKAGES: [&str; 2] = ["thebrowsercompany.arc_", "thebrowsercompany.dia_"];

fn exe_matches(path: &str) -> bool {
    let name = path.trim().rsplit(['\\', '/']).next().unwrap_or("");
    EXES.iter().any(|e| name.eq_ignore_ascii_case(e))
}

/// Whether the app `id` is one of those browsers. `image` gives the process image path when the id alone cannot say (an
/// AUMID of another package, or no identity): it is asked at most once and only then.
pub(super) fn is_tab_browser(id: &AppId, image: impl FnOnce() -> Option<String>) -> bool {
    match id {
        AppId::Path(p) => exe_matches(p),
        AppId::Aumid(a) => {
            PACKAGES.iter().any(|p| a.starts_with(p)) || image().is_some_and(|p| exe_matches(&p))
        }
        AppId::Process(_) => image().is_some_and(|p| exe_matches(&p)),
    }
}
