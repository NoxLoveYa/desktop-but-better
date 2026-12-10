//! Fixtures are built here with the shell link COM object and `IPersistStream::Save`, then wrapped the way a jump list
//! container holds them (junk header, `CLSID_ShellLink`, the link). No file of a real jump list is used, and nothing
//! is started.

use std::path::PathBuf;

use windows::{
    core::{Interface, HSTRING},
    Win32::{
        Storage::EnhancedStorage::{
            PKEY_AppUserModel_ID, PKEY_AppUserModel_IsDestListSeparator, PKEY_Link_Arguments,
            PKEY_Title,
        },
        System::Com::{
            CoCreateInstance, IPersistStream, StructuredStorage::PROPVARIANT, CLSCTX_INPROC_SERVER,
            STREAM_SEEK_END, STREAM_SEEK_SET,
        },
        UI::Shell::{IShellLinkW, PropertiesSystem::IPropertyStore, SHCreateMemStream, ShellLink},
    },
};

mod indexed;
mod packaged;

use super::pick;
use super::read::{
    is_indirect, load_indirect, parse_container, read_capped, resolve_title, tasks_in,
    MAX_FILE_BYTES, SHELL_LINK_CLSID,
};
use super::Task;
use crate::actions::exec::Apartment;

#[derive(Default)]
struct Spec<'a> {
    path: Option<&'a str>,
    args: Option<&'a str>,
    title: &'a str,
    aumid: Option<&'a str>,
    /// `System.Link.Arguments` as a property, not in the link's string data (as a packaged app's link has it).
    link_args: Option<&'a str>,
    separator: bool,
}

/// One link serialised with `IPersistStream::Save`.
fn link_bytes(s: &Spec) -> Vec<u8> {
    // SAFETY: plain COM calls on objects owned here; the read buffer is as long as the size it is given.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        if let Some(p) = s.path {
            link.SetPath(&HSTRING::from(p)).unwrap();
        }
        if let Some(a) = s.args {
            link.SetArguments(&HSTRING::from(a)).unwrap();
        }
        let store: IPropertyStore = link.cast().unwrap();
        store
            .SetValue(&PKEY_Title, &PROPVARIANT::from(s.title))
            .unwrap();
        if let Some(id) = s.aumid {
            store
                .SetValue(&PKEY_AppUserModel_ID, &PROPVARIANT::from(id))
                .unwrap();
        }
        if let Some(a) = s.link_args {
            store
                .SetValue(&PKEY_Link_Arguments, &PROPVARIANT::from(a))
                .unwrap();
        }
        if s.separator {
            store
                .SetValue(
                    &PKEY_AppUserModel_IsDestListSeparator,
                    &PROPVARIANT::from(true),
                )
                .unwrap();
        }
        store.Commit().unwrap();
        let persist: IPersistStream = link.cast().unwrap();
        let stream = SHCreateMemStream(None).unwrap();
        persist.Save(&stream, true).unwrap();
        let mut len = 0u64;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut len)).unwrap();
        stream.Seek(0, STREAM_SEEK_SET, None).unwrap();
        let mut out = vec![0u8; len as usize];
        let mut read = 0u32;
        stream
            .Read(out.as_mut_ptr().cast(), len as u32, Some(&mut read))
            .ok()
            .unwrap();
        assert_eq!(read as u64, len);
        out
    }
}

/// A container: a junk header, then each entry as `CLSID_ShellLink` and its data, junk between them and a footer.
fn container(entries: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0x11u8; 36];
    for e in entries {
        out.extend(SHELL_LINK_CLSID);
        out.extend(e);
        out.extend([0x22u8; 6]);
    }
    out.extend([0xAB, 0xFB, 0xBF, 0xBA]);
    out
}

fn arc_task() -> Spec<'static> {
    Spec {
        title: "New window",
        args: Some("--arc-new-window"),
        aumid: Some("TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc"),
        ..Spec::default()
    }
}

/// Arc's real link (read-only dump of this PC): an AppsFolder item for the target, so `GetPath` makes up
/// `<folder>\<AUMID>`; the arguments are only the `System.Link.Arguments` property.
fn arc_packaged_link() -> Spec<'static> {
    Spec {
        title: "New window",
        path: Some(r"C:\Users\someone\Desktop\TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc"),
        link_args: Some("--arc-new-window"),
        aumid: Some("TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc"),
        ..Spec::default()
    }
}

fn firefox_tasks() -> Vec<Spec<'static>> {
    let exe = r"C:\Program Files\Mozilla Firefox\firefox.exe";
    vec![
        Spec {
            title: "Open a new browser window",
            path: Some(exe),
            args: Some("-browser"),
            ..Spec::default()
        },
        Spec {
            title: "Open a new tab",
            path: Some(exe),
            args: Some("-new-tab about:blank"),
            ..Spec::default()
        },
        Spec {
            title: "Open a new private window",
            path: Some(exe),
            args: Some("-private-window"),
            ..Spec::default()
        },
    ]
}

/// `pick::pick_new_window` with no indirect title to resolve.
fn pick_new_window<'a>(
    tasks: &'a [Task],
    aumid: Option<&str>,
    image: Option<&str>,
) -> Option<&'a Task> {
    pick::pick_new_window(tasks, aumid, image, |_| None)
}

fn task(title: &str, path: Option<&str>, args: Option<&str>, aumid: Option<&str>) -> Task {
    Task {
        title: title.into(),
        path: path.map(Into::into),
        args: args.map(Into::into),
        dir: None,
        aumid: aumid.map(Into::into),
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dbb-jumplist-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const ARC: &str = "TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc";
const FIREFOX: &str = r"C:\Program Files\Mozilla Firefox\firefox.exe";

#[test]
fn a_container_gives_its_links_with_title_path_arguments_and_aumid() {
    let _com = Apartment::enter();
    let entries: Vec<Vec<u8>> = std::iter::once(arc_task())
        .chain(firefox_tasks())
        .map(|s| link_bytes(&s))
        .collect();
    let tasks = parse_container(&container(&entries));
    assert_eq!(tasks.len(), 4);
    assert_eq!(tasks[0].title, "New window");
    assert_eq!(tasks[0].args.as_deref(), Some("--arc-new-window"));
    assert_eq!(tasks[0].aumid.as_deref(), Some(ARC));
    assert_eq!(tasks[0].path, None);
    assert_eq!(tasks[1].title, "Open a new browser window");
    assert_eq!(tasks[1].path.as_deref(), Some(FIREFOX));
    assert_eq!(tasks[1].args.as_deref(), Some("-browser"));
    assert_eq!(tasks[1].aumid, None);
}

#[test]
fn a_separator_is_not_a_task() {
    let _com = Apartment::enter();
    let sep = link_bytes(&Spec {
        separator: true,
        ..Spec::default()
    });
    let entries = [link_bytes(&arc_task()), sep];
    let tasks = parse_container(&container(&entries));
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].title, "New window");
}

#[test]
fn a_broken_link_is_skipped_and_the_others_are_kept() {
    let _com = Apartment::enter();
    let good = link_bytes(&arc_task());
    let broken = vec![0x5Au8; 300];
    let truncated = good[..30].to_vec(); // cut inside the header
    let tasks = parse_container(&container(&[
        broken,
        good.clone(),
        truncated,
        Vec::new(),
        good,
    ]));
    assert_eq!(tasks.len(), 2);
    assert!(parse_container(b"not a jump list").is_empty());
    assert!(parse_container(&[]).is_empty());
}

#[test]
fn an_arc_like_task_is_found_by_the_aumid_without_case() {
    let tasks = [
        task("Tab", None, Some("--arc-new-tab"), Some(ARC)),
        task("New window", None, Some("--arc-new-window"), Some(ARC)),
        task("New window", None, Some("--x"), Some("Other.App!App")),
    ];
    let picked = pick_new_window(&tasks, Some(&ARC.to_uppercase()), None).unwrap();
    assert_eq!(picked.args.as_deref(), Some("--arc-new-window"));
    assert_eq!(picked.aumid.as_deref(), Some(ARC));
}

#[test]
fn a_firefox_like_task_is_found_by_the_image_path_and_the_private_one_is_never_picked() {
    let tasks: Vec<Task> = firefox_tasks()
        .iter()
        .map(|s| task(s.title, s.path, s.args, None))
        .collect();
    let image = FIREFOX.to_lowercase().replace('\\', "/");
    let picked = pick_new_window(&tasks, Some("308046B0AF4A39CB"), Some(&image)).unwrap();
    assert_eq!(picked.args.as_deref(), Some("-browser"));

    // Only the private task and a tab task are left: no pick.
    let private_only = [tasks[1].clone(), tasks[2].clone()];
    assert_eq!(pick_new_window(&private_only, None, Some(FIREFOX)), None);
    // Whatever the title or the arguments, a private, incognito or InPrivate task is out.
    for (title, args) in [
        ("New private window", None),
        ("New Incognito window", None),
        ("New InPrivate window", None),
        ("Window", Some("--new-window --incognito")),
        ("Window", Some("-private-window -browser")),
    ] {
        let t = [task(title, Some(FIREFOX), args, None)];
        assert_eq!(
            pick_new_window(&t, None, Some(FIREFOX)),
            None,
            "{title} {args:?}"
        );
    }
}

#[test]
fn a_title_is_tried_before_the_arguments_and_the_arguments_are_a_fallback() {
    let tasks = [
        task("Compose", Some(FIREFOX), Some("--new-window"), None),
        task("New window", Some(FIREFOX), Some("--other"), None),
    ];
    assert_eq!(
        pick_new_window(&tasks, None, Some(FIREFOX))
            .unwrap()
            .args
            .as_deref(),
        Some("--other")
    );
    assert_eq!(
        pick_new_window(&tasks[..1], None, Some(FIREFOX))
            .unwrap()
            .args
            .as_deref(),
        Some("--new-window")
    );
}

#[test]
fn no_matching_app_or_no_new_window_task_gives_none() {
    let tasks = [
        task("New window", None, Some("--arc-new-window"), Some(ARC)),
        task(
            "Open a new browser window",
            Some(FIREFOX),
            Some("-browser"),
            None,
        ),
        task("Settings", Some(r"C:\a\b.exe"), None, None),
        task("New window", None, None, None), // nothing to run
    ];
    assert_eq!(
        pick_new_window(&tasks, Some("Other!App"), Some(r"C:\z\z.exe")),
        None
    );
    assert_eq!(pick_new_window(&tasks, None, None), None);
    assert_eq!(pick_new_window(&tasks, None, Some(r"C:\a\b.exe")), None);
    assert_eq!(pick_new_window(&[], Some(ARC), Some(FIREFOX)), None);
}

#[test]
fn an_indirect_title_is_resolved_and_kept_when_it_cannot_be() {
    assert!(is_indirect(
        "@{Pkg_1.0_x64__abc?ms-resource://Pkg/Resources/NewWindow}"
    ));
    assert!(is_indirect(r"@%SystemRoot%\system32\shell32.dll,-4161"));
    assert!(is_indirect("ms-resource:NewWindow"));
    assert!(!is_indirect("New window"));

    let resolve = |s: &str| (s == "ms-resource:NewWindow").then(|| "New window".to_string());
    assert_eq!(
        resolve_title("ms-resource:NewWindow".into(), resolve),
        "New window"
    );
    assert_eq!(
        resolve_title("ms-resource:Other".into(), resolve),
        "ms-resource:Other"
    );
    // A plain title never goes through the resolver.
    assert_eq!(resolve_title("Tab".into(), |_| panic!("called")), "Tab");

    // The real resolver gives nothing for a file that does not exist.
    assert_eq!(load_indirect(r"@C:\dbb-no-such-dir\none.dll,-1"), None);

    // The pick resolves the title of a task of the app, and sees the text.
    let tasks = [task("ms-resource:NewWindow", None, Some("--x"), Some(ARC))];
    assert!(pick::pick_new_window(&tasks, Some(ARC), None, resolve).is_some());
}

#[test]
fn an_indirect_title_is_resolved_only_for_the_tasks_of_the_app() {
    let tasks = [
        task(
            "@{Other?ms-resource://Other/New}",
            None,
            None,
            Some("Other!App"),
        ),
        task("@shell32.dll,-1", Some(r"C:\z\z.exe"), None, None),
        task("@{Arc?ms-resource://Arc/NewWindow}", None, None, Some(ARC)),
        task("Plain", None, Some("--arc-new-tab"), Some(ARC)),
    ];
    let asked = std::cell::RefCell::new(Vec::new());
    let resolve = |s: &str| {
        asked.borrow_mut().push(s.to_string());
        Some("New window".to_string())
    };
    let picked = pick::pick_new_window(&tasks, Some(ARC), None, resolve).unwrap();
    assert_eq!(picked.title, "@{Arc?ms-resource://Arc/NewWindow}");
    assert_eq!(
        *asked.borrow(),
        ["@{Arc?ms-resource://Arc/NewWindow}"],
        "no task of another app is resolved, and a plain title never is"
    );
}

const PWA: &str = "Chrome.PWA.mail";
const CHROME: &str = r"C:\Program Files\Google\Chrome\Application\chrome.exe";

#[test]
fn a_task_with_the_aumid_but_a_foreign_path_is_rejected() {
    // The same AUMID, but it starts another program: never run for this app.
    let tasks = [task(
        "New window",
        Some(r"C:\evil\other.exe"),
        Some("--new-window"),
        Some(ARC),
    )];
    assert_eq!(pick_new_window(&tasks, Some(ARC), None), None);
    assert_eq!(pick_new_window(&tasks, Some(ARC), Some(CHROME)), None);
    // With no path, it is the app's.
    let no_path = [task("New window", None, None, Some(ARC))];
    assert!(pick_new_window(&no_path, Some(ARC), Some(CHROME)).is_some());
    assert!(pick_new_window(&no_path, Some(ARC), None).is_some());
    // With the app's own image (any case, either slash), it is too.
    let own_path = [task(
        "New window",
        Some(&CHROME.to_uppercase()),
        None,
        Some(ARC),
    )];
    let slashes = CHROME.replace('\\', "/");
    assert!(pick_new_window(&own_path, Some(ARC), Some(&slashes)).is_some());
    // The app's image is not known: a task with a path is not proved to be the app's.
    assert_eq!(pick_new_window(&own_path, Some(ARC), None), None);
}

#[test]
fn a_web_app_with_its_own_aumid_does_not_get_the_browsers_task() {
    // The browser's task starts the same image the web app runs from, but carries the browser's AUMID.
    let tasks = [task(
        "New window",
        Some(CHROME),
        Some("--new-window"),
        Some("Chrome"),
    )];
    assert_eq!(pick_new_window(&tasks, Some(PWA), Some(CHROME)), None);
    // The browser itself, with its AUMID, has it; so does a browser whose tasks have no AUMID.
    assert!(pick_new_window(&tasks, Some("Chrome"), Some(CHROME)).is_some());
    let no_aumid = [task("New window", Some(CHROME), Some("--new-window"), None)];
    assert!(pick_new_window(&no_aumid, Some("Chrome"), Some(CHROME)).is_some());
    // An app without an AUMID cannot say that a task with one is its own.
    assert_eq!(pick_new_window(&tasks, None, Some(CHROME)), None);
}

#[test]
fn a_new_window_task_that_is_private_by_its_arguments_or_its_title_is_never_picked() {
    let by_aumid = [
        task("New window", None, Some("--incognito"), Some(ARC)),
        task(
            "New window",
            None,
            Some("--inprivate --new-window"),
            Some(ARC),
        ),
        task("New private window", None, Some("--new-window"), Some(ARC)),
    ];
    assert_eq!(pick_new_window(&by_aumid, Some(ARC), None), None);
    let by_image = [
        task("New window", Some(FIREFOX), Some("-private-window"), None),
        task(
            "Open a new window",
            Some(FIREFOX),
            Some("--incognito"),
            None,
        ),
        task("Window", Some(FIREFOX), Some("--new-window"), None),
    ];
    // The last one is not private; the first two are out although their titles say "new window".
    assert_eq!(
        pick_new_window(&by_image, None, Some(FIREFOX))
            .unwrap()
            .title,
        "Window"
    );
    assert_eq!(pick_new_window(&by_image[..2], None, Some(FIREFOX)), None);
    // An indirect title is judged by its text.
    let indirect = [task("ms-resource:Private", None, Some("--x"), Some(ARC))];
    let private = |_: &str| Some("New private window".to_string());
    assert!(pick::pick_new_window(&indirect, Some(ARC), None, private).is_none());
}

#[test]
fn a_file_is_read_up_to_the_cap_and_the_folder_scan_takes_only_jump_list_files() {
    let _com = Apartment::enter();
    let dir = temp_dir("scan");
    // A jump list file whose second link lies past the cap, a plain one, and a file that is no jump list.
    let mut big = container(&[link_bytes(&arc_task())]);
    big.resize(MAX_FILE_BYTES as usize + 100, 0);
    big.extend(SHELL_LINK_CLSID);
    big.extend(link_bytes(&arc_task()));
    std::fs::write(dir.join("a.customDestinations-ms"), &big).unwrap();
    let firefox = container(&[link_bytes(&firefox_tasks().remove(0))]);
    std::fs::write(dir.join("b.CUSTOMDESTINATIONS-MS"), &firefox).unwrap();
    std::fs::write(dir.join("c.automaticDestinations-ms"), &firefox).unwrap();

    assert_eq!(
        read_capped(&dir.join("a.customDestinations-ms"))
            .unwrap()
            .len(),
        MAX_FILE_BYTES as usize
    );
    let tasks = tasks_in(&dir);
    assert_eq!(tasks.len(), 2, "{tasks:?}");
    assert_eq!(tasks[0].aumid.as_deref(), Some(ARC));
    assert_eq!(tasks[1].args.as_deref(), Some("-browser"));
    // The whole chain: scan, then pick.
    let picked = pick_new_window(&tasks, None, Some(FIREFOX)).unwrap();
    assert_eq!(picked.title, "Open a new browser window");
    assert!(tasks_in(&dir.join("missing")).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
