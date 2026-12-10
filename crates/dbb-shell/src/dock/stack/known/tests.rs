use super::*;
use dbb_config::StackSort;

const ALL: [KnownFolder; 7] = [
    KnownFolder::Downloads,
    KnownFolder::Documents,
    KnownFolder::Desktop,
    KnownFolder::Pictures,
    KnownFolder::Music,
    KnownFolder::Videos,
    KnownFolder::Home,
];

fn stack(known: Option<KnownFolder>, path: Option<&str>) -> Stack {
    Stack {
        known,
        path: path.map(String::from),
        sort: StackSort::Added,
        name: None,
    }
}

#[test]
fn every_known_folder_has_its_own_shell_id() {
    for (i, a) in ALL.iter().enumerate() {
        for b in &ALL[i + 1..] {
            assert_ne!(folder_id(*a), folder_id(*b), "{a:?} and {b:?}");
        }
    }
}

#[test]
fn the_profile_folder_resolves_to_an_absolute_path() {
    // A read-only shell call: no window, no disk wait beyond the registry.
    let home = known_path(KnownFolder::Home).expect("the profile folder");
    assert!(home.is_absolute());
}

#[test]
fn a_known_folder_wins_over_a_path_and_a_path_is_used_as_written() {
    let both = stack(Some(KnownFolder::Home), Some(r"C:\elsewhere"));
    assert_eq!(folder_of(&both), known_path(KnownFolder::Home));
    let own = stack(None, Some(r"D:\Projects\Out"));
    assert_eq!(folder_of(&own), Some(PathBuf::from(r"D:\Projects\Out")));
    assert_eq!(folder_of(&stack(None, None)), None);
}
