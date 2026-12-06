use super::*;

const D1: &str = "\\\\.\\DISPLAY1";
const D2: &str = "\\\\.\\DISPLAY2";

fn id(s: &str) -> AppId {
    AppId::from_path(s).unwrap()
}

fn facts(app: &str, title: &str, monitor: &str) -> Facts {
    Facts {
        id: id(app),
        title: title.into(),
        monitor: Some(monitor.into()),
        minimized: false,
    }
}

fn seen(m: &mut Model, h: Hwnd, app: &str, title: &str, monitor: &str) -> Delta {
    m.apply(
        Event::Seen {
            hwnd: h,
            facts: Some(facts(app, title, monitor)),
        },
        0,
    )
}

fn ids(m: &Model) -> Vec<AppId> {
    m.apps().into_iter().map(|a| a.id).collect()
}

fn base() -> Candidate {
    Candidate {
        visible: true,
        class: "Notepad".into(),
        ..Default::default()
    }
}

#[test]
fn the_taskbar_button_rule() {
    assert!(base().counts());
    assert!(!Candidate {
        visible: false,
        ..base()
    }
    .counts());
    assert!(!Candidate {
        owned: true,
        ..base()
    }
    .counts());
    assert!(Candidate {
        owned: true,
        appwindow: true,
        ..base()
    }
    .counts());
    assert!(!Candidate {
        toolwindow: true,
        ..base()
    }
    .counts());
    assert!(Candidate {
        toolwindow: true,
        appwindow: true,
        ..base()
    }
    .counts());
    assert!(!Candidate {
        noactivate: true,
        ..base()
    }
    .counts());
    assert!(!Candidate {
        cloaked: true,
        ..base()
    }
    .counts());
    assert!(!Candidate {
        cloaked: true,
        appwindow: true,
        ..base()
    }
    .counts());
    assert!(!Candidate {
        ours: true,
        ..base()
    }
    .counts());
    for class in SHELL_CLASSES {
        assert!(
            !Candidate {
                class: class.into(),
                ..base()
            }
            .counts(),
            "{class}"
        );
    }
}

#[test]
fn a_shell_host_corewindow_never_counts_even_when_uncloaked_or_appwindow() {
    // Start / Search / ShellExperienceHost while open: visible, uncloaked, unowned.
    let host = Candidate {
        class: "Windows.UI.Core.CoreWindow".into(),
        ..base()
    };
    assert!(!host.counts());
    assert!(!Candidate {
        appwindow: true,
        ..host.clone()
    }
    .counts());
    // The same window cloaked again (Start closed) does not count either.
    assert!(!Candidate {
        cloaked: true,
        ..host
    }
    .counts());
    // A UWP app's window is its frame.
    assert!(Candidate {
        class: "ApplicationFrameWindow".into(),
        ..base()
    }
    .counts());
}

#[test]
fn windows_of_one_identity_form_one_app_most_recent_first() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "one", D1);
    seen(&mut m, 2, "c:\\a.exe", "two", D1);
    seen(&mut m, 3, "c:\\b.exe", "other", D1);
    m.apply(Event::Activated(2), 0);
    let apps = m.apps();
    assert_eq!(apps.len(), 2);
    assert_eq!(apps[0].id, id("c:\\a.exe"));
    assert_eq!(
        apps[0].windows.iter().map(|w| w.hwnd).collect::<Vec<_>>(),
        vec![2, 1]
    );
    assert_eq!(apps[1].windows.len(), 1);
}

#[test]
fn the_app_order_is_first_seen_and_ignores_activation() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "", D1);
    seen(&mut m, 2, "c:\\b.exe", "", D1);
    seen(&mut m, 3, "c:\\c.exe", "", D1);
    m.apply(Event::Activated(3), 0);
    m.apply(Event::Activated(2), 0);
    assert_eq!(
        ids(&m),
        vec![id("c:\\a.exe"), id("c:\\b.exe"), id("c:\\c.exe")]
    );
}

#[test]
fn the_last_window_ends_the_app_and_a_return_goes_to_the_end() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "", D1);
    seen(&mut m, 2, "c:\\b.exe", "", D1);
    let d = m.apply(Event::Destroyed(1), 0);
    assert!(d.dock);
    assert_eq!(ids(&m), vec![id("c:\\b.exe")]);
    seen(&mut m, 3, "c:\\a.exe", "", D1);
    assert_eq!(ids(&m), vec![id("c:\\b.exe"), id("c:\\a.exe")]);
}

#[test]
fn foreground_follows_activation_and_clears_for_windows_we_do_not_track() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "", D1);
    seen(&mut m, 2, "c:\\b.exe", "", D1);
    assert_eq!(m.foreground(), None);
    let d = m.apply(Event::Activated(2), 0);
    assert!(d.dock);
    assert_eq!(m.foreground(), Some(2));
    assert_eq!(m.foreground_app(), Some(&id("c:\\b.exe")));
    assert_eq!(m.apps().iter().filter(|a| a.foreground).count(), 1);
    // Same window again: nothing changes.
    assert!(!m.apply(Event::Activated(2), 0).any());
    // The desktop, or one of our windows.
    assert!(m.apply(Event::Activated(99), 0).dock);
    assert_eq!(m.foreground(), None);
    m.apply(Event::Activated(1), 0);
    m.apply(Event::Destroyed(1), 0);
    assert_eq!(m.foreground(), None);
}

#[test]
fn a_flash_is_attention_until_the_window_is_activated() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "", D1);
    seen(&mut m, 2, "c:\\b.exe", "", D1);
    m.apply(Event::Activated(1), 0);
    // The foreground window does not flash.
    assert!(!m.apply(Event::Flash(1), 0).any());
    assert!(m.apply(Event::Flash(2), 0).dock);
    assert!(m.app(&id("c:\\b.exe")).unwrap().attention);
    assert!(!m.app(&id("c:\\a.exe")).unwrap().attention);
    m.apply(Event::Activated(2), 0);
    assert!(!m.app(&id("c:\\b.exe")).unwrap().attention);
    // An unknown window cannot flash.
    assert!(!m.apply(Event::Flash(7), 0).any());
}

#[test]
fn attention_of_a_second_window_survives_until_that_window_is_activated() {
    let mut m = Model::new();
    seen(&mut m, 1, "c:\\a.exe", "", D1);
    seen(&mut m, 2, "c:\\a.exe", "", D1);
    m.apply(Event::Activated(1), 0);
    m.apply(Event::Flash(2), 0);
    assert!(m.app(&id("c:\\a.exe")).unwrap().attention);
    m.apply(Event::Destroyed(2), 0);
    assert!(!m.app(&id("c:\\a.exe")).unwrap().attention);
}

mod fronts;
mod launches;
mod switch;
