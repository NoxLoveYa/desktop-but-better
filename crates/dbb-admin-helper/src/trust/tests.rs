use super::*;

const USERS: &str = "S-1-5-32-545";
const USER: &str = "S-1-5-21-1-2-3-1001";

/// `FILE_GENERIC_READ | FILE_GENERIC_EXECUTE` as a folder has it for Users in Program Files.
const READ_EXECUTE: u32 = 0x1200a9;
const FULL: u32 = 0x1f01ff;

#[test]
fn the_three_trusted_accounts_may_hold_any_right() {
    for sid in [SYSTEM_SID, ADMINISTRATORS_SID, TRUSTED_INSTALLER_SID] {
        assert_eq!(ace_problem(0, 0, FULL, sid), None, "{sid}");
        assert_eq!(owner_problem(sid), None, "{sid}");
    }
}

#[test]
fn users_with_read_and_execute_are_fine_as_in_program_files() {
    assert_eq!(ace_problem(0, 0, READ_EXECUTE, USERS), None);
    assert_eq!(ace_problem(0, 0x03, READ_EXECUTE, "S-1-15-2-1"), None);
}

#[test]
fn each_write_class_right_is_a_problem_for_anyone_else() {
    for (name, bit) in [
        ("write", 0x2u32),
        ("append", 0x4),
        ("delete child", 0x40),
        ("delete", 0x10000),
        ("write dac", 0x40000),
        ("write owner", 0x80000),
        ("generic write", 0x4000_0000),
        ("generic all", 0x1000_0000),
    ] {
        for sid in [USERS, USER, "S-1-1-0", "S-1-5-11"] {
            let p = ace_problem(0, 0, READ_EXECUTE | bit, sid);
            assert!(p.is_some(), "{name} for {sid}");
            assert!(p.unwrap().contains(sid), "{name}: the message names {sid}");
        }
    }
}

#[test]
fn rights_that_change_nothing_are_fine() {
    // read attributes, write attributes, read EA, synchronize, read control.
    assert_eq!(
        ace_problem(0, 0, 0x80 | 0x100 | 0x8 | 0x10_0000 | 0x2_0000, USER),
        None
    );
}

#[test]
fn a_deny_entry_is_never_a_problem() {
    for t in [1u8, 6, 10, 12] {
        assert_eq!(ace_problem(t, 0, FULL, USERS), None, "{t}");
    }
}

#[test]
fn an_entry_that_cannot_be_read_is_refused() {
    // object, conditional and conditional object allows, and a type nobody knows.
    for t in [4u8, 5, 9, 11, 200] {
        assert!(ace_problem(t, 0, READ_EXECUTE, SYSTEM_SID).is_some(), "{t}");
    }
}

#[test]
fn creator_owner_is_fine_only_when_inherit_only() {
    assert_eq!(ace_problem(0, 0x08 | 0x03, FULL, CREATOR_OWNER_SID), None);
    assert!(ace_problem(0, 0x03, FULL, CREATOR_OWNER_SID).is_some());
    // The exception is CREATOR OWNER's alone.
    assert!(ace_problem(0, 0x08 | 0x03, FULL, USERS).is_some());
    assert!(ace_problem(0, 0x08 | 0x03, FULL, USER).is_some());
}

#[test]
fn an_owner_other_than_the_trusted_accounts_is_a_problem() {
    assert!(owner_problem(USER).unwrap().contains(USER));
    assert!(owner_problem(USERS).is_some());
    assert!(owner_problem(CREATOR_OWNER_SID).is_some());
}
