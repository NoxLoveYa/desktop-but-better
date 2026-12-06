//! Operations on the pinned-apps list (`dock.pinned`) that the Pinned apps page offers: remove, reorder, add a program.

use std::path::Path;

use dbb_config::Pin;

/// The name under which a pin is listed: its own `name`, else the file name of its path without `.exe`, else its AUMID.
pub fn display_name(pin: &Pin) -> String {
    if let Some(n) = pin.name.as_deref().filter(|n| !n.trim().is_empty()) {
        return n.trim().to_string();
    }
    if let Some(stem) = pin.path.as_deref().and_then(|p| Path::new(p).file_stem()) {
        return stem.to_string_lossy().into_owned();
    }
    pin.aumid.clone().unwrap_or_default()
}

/// The second line of a listed pin: where it points.
pub fn detail(pin: &Pin) -> String {
    match (&pin.path, &pin.aumid) {
        (Some(p), _) => p.clone(),
        (None, Some(a)) => a.clone(),
        (None, None) => String::new(),
    }
}

/// A pin for a program the user picked.
pub fn pin_from_path(path: &str) -> Pin {
    let mut pin = Pin {
        path: Some(path.to_string()),
        ..Pin::default()
    };
    pin.name = Some(display_name(&pin));
    pin
}

fn same_target(a: &Pin, b: &Pin) -> bool {
    let path = |p: &Pin| p.path.as_deref().map(str::to_lowercase);
    match (path(a), path(b)) {
        (Some(x), Some(y)) => x == y,
        _ => a.aumid.is_some() && a.aumid == b.aumid,
    }
}

/// Appends `pin` unless the dock already has one with the same target (paths compare without regard to case).
pub fn add(list: &mut Vec<Pin>, pin: Pin) -> bool {
    if list.iter().any(|p| same_target(p, &pin)) {
        return false;
    }
    list.push(pin);
    true
}

pub fn remove(list: &mut Vec<Pin>, i: usize) -> bool {
    if i < list.len() {
        list.remove(i);
        true
    } else {
        false
    }
}

/// Moves item `i` one place towards the start. False at the start or out of range.
pub fn move_up(list: &mut [Pin], i: usize) -> bool {
    if i == 0 || i >= list.len() {
        return false;
    }
    list.swap(i - 1, i);
    true
}

/// Moves item `i` one place towards the end. False at the end or out of range.
pub fn move_down(list: &mut [Pin], i: usize) -> bool {
    if i + 1 >= list.len() {
        return false;
    }
    list.swap(i, i + 1);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path_pin(p: &str) -> Pin {
        Pin {
            path: Some(p.into()),
            ..Pin::default()
        }
    }

    fn names(list: &[Pin]) -> Vec<String> {
        list.iter().map(display_name).collect()
    }

    #[test]
    fn a_pin_is_listed_by_name_then_file_then_aumid() {
        assert_eq!(
            display_name(&Pin {
                name: Some(" Notes ".into()),
                path: Some("c:\\a\\b.exe".into()),
                ..Pin::default()
            }),
            "Notes"
        );
        assert_eq!(
            display_name(&path_pin("C:\\Program Files\\Foo\\foo.exe")),
            "foo"
        );
        assert_eq!(
            display_name(&Pin {
                aumid: Some("Pkg!App".into()),
                ..Pin::default()
            }),
            "Pkg!App"
        );
        assert_eq!(
            display_name(&Pin {
                name: Some("  ".into()),
                path: Some("x.exe".into()),
                ..Pin::default()
            }),
            "x"
        );
        assert_eq!(detail(&path_pin("c:\\x.exe")), "c:\\x.exe");
        assert_eq!(
            detail(&Pin {
                aumid: Some("Pkg!App".into()),
                ..Pin::default()
            }),
            "Pkg!App"
        );
    }

    #[test]
    fn a_picked_program_gets_its_file_name_as_the_name() {
        let p = pin_from_path("C:\\Tools\\Calc.exe");
        assert_eq!(p.path.as_deref(), Some("C:\\Tools\\Calc.exe"));
        assert_eq!(p.name.as_deref(), Some("Calc"));
        assert!(p.aumid.is_none() && p.args.is_none());
    }

    #[test]
    fn add_refuses_a_program_that_is_already_pinned() {
        let mut list = vec![
            path_pin("C:\\Tools\\Calc.exe"),
            Pin {
                aumid: Some("A!B".into()),
                ..Pin::default()
            },
        ];
        assert!(!add(&mut list, path_pin("c:\\tools\\calc.EXE")));
        assert!(!add(
            &mut list,
            Pin {
                aumid: Some("A!B".into()),
                ..Pin::default()
            }
        ));
        assert!(add(&mut list, path_pin("C:\\Tools\\Other.exe")));
        assert_eq!(list.len(), 3);
        // Two pins with neither a shared path nor a shared AUMID are different.
        assert!(add(
            &mut list,
            Pin {
                aumid: Some("A!C".into()),
                ..Pin::default()
            }
        ));
    }

    #[test]
    fn reorder_and_remove_keep_the_other_items_in_order() {
        let mut list: Vec<Pin> = ["a", "b", "c"]
            .iter()
            .map(|n| path_pin(&format!("{n}.exe")))
            .collect();
        assert!(!move_up(&mut list, 0));
        assert!(!move_down(&mut list, 2));
        assert!(!move_up(&mut list, 9) && !move_down(&mut list, 9));
        assert!(move_up(&mut list, 2));
        assert_eq!(names(&list), ["a", "c", "b"]);
        assert!(move_down(&mut list, 0));
        assert_eq!(names(&list), ["c", "a", "b"]);
        assert!(remove(&mut list, 1));
        assert_eq!(names(&list), ["c", "b"]);
        assert!(!remove(&mut list, 5));
        assert_eq!(list.len(), 2);
    }
}
