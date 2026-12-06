use super::*;

fn known(id: u64, ident: usize, aumid: &str) -> Known<'_> {
    Known { id, ident, aumid }
}

/// `pair` with the AUMIDs of the new list given by index.
fn run(old: &[Known<'_>], fresh: &[(usize, &str)]) -> Vec<Option<Match>> {
    let idents: Vec<usize> = fresh.iter().map(|f| f.0).collect();
    pair(old, &idents, |i| fresh[i].1.to_string())
}

#[test]
fn the_same_object_is_the_same_session_whatever_its_aumid() {
    let old = [known(1, 0xA0, "spotify"), known(2, 0xB0, "chrome")];
    let got = run(&old, &[(0xB0, "chrome"), (0xA0, "spotify")]);
    assert_eq!(got, [Some(Match::Same(1)), Some(Match::Same(0))]);
}

#[test]
fn a_new_object_with_the_aumid_of_a_session_that_went_continues_it() {
    let old = [known(1, 0xA0, "spotify")];
    assert_eq!(run(&old, &[(0xA1, "spotify")]), [Some(Match::Rebind(0))]);
}

#[test]
fn a_session_nobody_knows_is_new_and_an_unknown_identity_is_never_matched_by_it() {
    let old = [known(1, 0, "a"), known(2, 0xB0, "b")];
    // Identity 0 on both sides is "unknown", not "equal".
    assert_eq!(run(&old, &[(0, "c")]), [None]);
    assert_eq!(run(&old, &[(0, "a")]), [Some(Match::Rebind(0))]);
}

#[test]
fn sessions_of_one_app_are_paired_in_the_order_they_were_first_seen() {
    // Three windows of one app, tracked in a shuffled list; the manager hands out new objects for all of them.
    let old = [
        known(7, 0x03, "edge"),
        known(2, 0x01, "edge"),
        known(5, 0x02, "edge"),
    ];
    let fresh = [(0x11, "edge"), (0x12, "edge"), (0x13, "edge")];
    assert_eq!(
        run(&old, &fresh),
        [
            Some(Match::Rebind(1)),
            Some(Match::Rebind(2)),
            Some(Match::Rebind(0))
        ],
        "first seen first: id 2, then 5, then 7"
    );
}

#[test]
fn an_identity_match_keeps_its_session_out_of_the_pairing() {
    let old = [known(1, 0x01, "edge"), known(2, 0x02, "edge")];
    // The second window kept its object; the first one's is new: it takes the one left, not session 2.
    let got = run(&old, &[(0x11, "edge"), (0x02, "edge")]);
    assert_eq!(got, [Some(Match::Rebind(0)), Some(Match::Same(1))]);
}

#[test]
fn a_session_that_two_new_ones_could_continue_is_continued_by_one() {
    let old = [known(1, 0x01, "edge")];
    let got = run(&old, &[(0x11, "edge"), (0x12, "edge")]);
    assert_eq!(got, [Some(Match::Rebind(0)), None]);
}

#[test]
fn the_aumid_is_asked_only_for_what_the_identity_did_not_match() {
    let old = [known(1, 0x01, "a")];
    let mut asked = Vec::new();
    let got = pair(&old, &[0x01, 0x22], |i| {
        asked.push(i);
        "b".to_string()
    });
    assert_eq!(got, [Some(Match::Same(0)), None]);
    assert_eq!(asked, [1]);
}

#[test]
fn nothing_tracked_and_nothing_listed_are_empty_matches() {
    assert!(pair(&[], &[], |_| unreachable!()).is_empty());
    assert_eq!(run(&[], &[(0x01, "a")]), [None]);
}
