use std::sync::atomic::{AtomicUsize, Ordering};

use crate::apps::launch::Target;
use crate::apps::AppId;
use crate::media::source::{
    find_running, open_way, plain_name, resolve, Open, RunningApp, Sources,
};

fn app(id: AppId) -> RunningApp {
    RunningApp { id }
}

const SPOTIFY: &str = r"c:\users\me\appdata\roaming\spotify\spotify.exe";

#[test]
fn a_running_app_is_found_by_aumid_or_by_image_name() {
    let apps = [
        app(AppId::from_path(r"c:\tools\notspotify.exe").unwrap()),
        app(AppId::from_path(SPOTIFY).unwrap()),
        app(AppId::from_aumid("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App").unwrap()),
    ];
    // An AUMID that is an image name: the file name must match whole.
    assert_eq!(find_running("Spotify.exe", &apps), Some(&apps[1]));
    assert_eq!(find_running("  SPOTIFY.EXE ", &apps), Some(&apps[1]));
    assert_eq!(find_running("tify.exe", &apps), None);
    // A real AUMID: the window property, in any case.
    assert_eq!(
        find_running("microsoft.windowscalculator_8wekyb3d8bbwe!app", &apps),
        Some(&apps[2])
    );
    assert_eq!(find_running("Chrome", &apps), None);
    assert_eq!(
        find_running("Spotify", &apps),
        None,
        "no .exe: not an image name"
    );
    assert_eq!(find_running("", &apps), None);
    assert_eq!(find_running("Spotify.exe", &[]), None);
}

#[test]
fn a_running_app_gives_its_icon_and_name_first() {
    let running = app(AppId::from_path(SPOTIFY).unwrap());
    let s = resolve("Spotify.exe", Some(&running), None);
    assert_eq!(s.name, "Spotify", "the image's file name");
    assert_eq!(s.icon, Some(Target::from_path(SPOTIFY)));
    assert_eq!(s.running, Some(running.id.clone()));
    // The apps folder's name, once the worker has it, is the better name; the icon stays the running app's.
    let s = resolve("Spotify.exe", Some(&running), Some("Spotify Music "));
    assert_eq!(s.name, "Spotify Music");
    assert_eq!(s.icon, Some(Target::from_path(SPOTIFY)));
}

#[test]
fn a_running_app_found_by_aumid_draws_its_icon_from_the_aumid() {
    let aumid = "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify";
    let running = app(AppId::from_aumid(aumid).unwrap());
    let s = resolve(aumid, Some(&running), None);
    assert_eq!(s.name, "Spotify");
    assert_eq!(s.icon, Some(Target::from_aumid(aumid)));
    assert_eq!(s.running, Some(running.id));
}

#[test]
fn an_app_that_is_not_running_gets_the_apps_folder_name_and_icon() {
    let s = resolve("Brave.exe", None, Some("Brave"));
    assert_eq!(s.name, "Brave");
    assert_eq!(s.icon, Some(Target::from_aumid("Brave.exe")));
    assert_eq!(s.running, None);
    // A blank answer counts as none.
    let s = resolve("Brave.exe", None, Some("  "));
    assert_eq!((s.name.as_str(), s.icon), ("Brave", None));
}

#[test]
fn the_last_resort_is_the_aumid_without_icon() {
    let s = resolve("Chrome", None, None);
    assert_eq!(s.name, "Chrome");
    assert_eq!(s.icon, None);
    assert_eq!(s.running, None);
}

#[test]
fn the_aumid_as_a_name_loses_exe_and_package_noise() {
    assert_eq!(plain_name("Spotify.exe"), "Spotify");
    assert_eq!(plain_name("  Brave.EXE "), "Brave");
    assert_eq!(plain_name("MSEdge"), "MSEdge");
    assert_eq!(
        plain_name("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"),
        "Spotify"
    );
    assert_eq!(
        plain_name("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
        "Microsoft.WindowsCalculator",
        "the generic app part is not a name"
    );
    assert_eq!(plain_name("Contoso.Player_1234567890abc"), "Contoso.Player");
    assert_eq!(
        plain_name("My_App_name"),
        "My_App_name",
        "not a publisher id"
    );
    assert_eq!(plain_name(""), "Media");
    assert_eq!(plain_name(".exe"), "Media");
    assert_eq!(plain_name("é.exe"), "é");
}

#[test]
fn each_aumid_is_asked_of_the_worker_once() {
    static ASKED: AtomicUsize = AtomicUsize::new(0);
    let mut sources = Sources::new(|_| {
        ASKED.fetch_add(1, Ordering::SeqCst);
        true
    });
    sources.source("A.exe");
    sources.source("A.exe");
    sources.source("B.exe");
    assert_eq!(ASKED.load(Ordering::SeqCst), 2);
    // An answer is cached: no new ask, and the name changes.
    sources.store("A.exe".into(), Some("Player A".into()));
    assert_eq!(sources.source("A.exe").name, "Player A");
    assert_eq!(ASKED.load(Ordering::SeqCst), 2);
    // "Not in the apps folder" is an answer too.
    sources.store("B.exe".into(), None);
    assert_eq!(sources.source("B.exe").name, "B");
    assert_eq!(ASKED.load(Ordering::SeqCst), 2);
}

#[test]
fn an_aumid_the_worker_turned_away_is_asked_again() {
    static ASKED: AtomicUsize = AtomicUsize::new(0);
    let mut sources = Sources::new(|_| {
        ASKED.fetch_add(1, Ordering::SeqCst);
        false
    });
    sources.source("A.exe");
    sources.source("A.exe");
    assert_eq!(ASKED.load(Ordering::SeqCst), 2);
}

#[test]
fn the_running_apps_change_the_source() {
    let mut sources = Sources::new(|_| true);
    assert!(!sources.set_apps(vec![]), "no change");
    assert_eq!(sources.source("Spotify.exe").running, None);
    assert!(sources.set_apps(vec![app(AppId::from_path(SPOTIFY).unwrap())]));
    assert!(!sources.set_apps(vec![app(AppId::from_path(SPOTIFY).unwrap())]));
    let s = sources.source("Spotify.exe");
    assert!(s.running.is_some());
    assert_eq!(s.icon, Some(Target::from_path(SPOTIFY)));
}

#[test]
fn open_brings_a_running_app_forward_else_launches() {
    let spotify = AppId::from_path(SPOTIFY).unwrap();
    let other = AppId::from_path(r"c:\tools\other.exe").unwrap();
    let fronts = [(other.clone(), 7), (spotify.clone(), 42)];
    assert_eq!(open_way(Some(&spotify), &fronts), Open::Focus(42));
    assert_eq!(open_way(Some(&other), &fronts), Open::Focus(7));
    // Not running: the source has no app. Running by the source's word but gone from the snapshot: launch too.
    assert_eq!(open_way(None, &fronts), Open::Launch);
    assert_eq!(open_way(Some(&spotify), &[]), Open::Launch);
}
