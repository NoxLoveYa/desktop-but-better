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
