use super::*;

#[test]
fn command_codes_round_trip_and_unknown_codes_are_ignored() {
    for c in [
        Command::Rebuild,
        Command::Region,
        Command::Pause,
        Command::Resume,
        Command::Tick,
    ] {
        assert_eq!(Command::from_code(c.code()), Some(c));
    }
    assert_eq!(Command::from_code(0), None);
    assert_eq!(Command::from_code(99), None);
}
