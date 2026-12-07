//! Who may change what the elevated helper runs (docs/window-switching.md 2.8). The install folder and the installed file
//! are read by an elevated process, so only SYSTEM, the Administrators group and TrustedInstaller may be able to write,
//! delete, replace or re-permission them. Pure: the DACL walk lives in `setup`, the verdict on one entry is here.

/// `NT AUTHORITY\SYSTEM`.
pub const SYSTEM_SID: &str = "S-1-5-18";
/// `BUILTIN\Administrators`.
pub const ADMINISTRATORS_SID: &str = "S-1-5-32-544";
/// `NT SERVICE\TrustedInstaller`.
pub const TRUSTED_INSTALLER_SID: &str =
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";
/// `CREATOR OWNER`: only a placeholder the system replaces with the owner of what is created.
pub const CREATOR_OWNER_SID: &str = "S-1-3-0";

const FILE_WRITE_DATA: u32 = 0x0002; // add a file, on a folder
const FILE_APPEND_DATA: u32 = 0x0004; // add a sub-folder, on a folder
const FILE_DELETE_CHILD: u32 = 0x0040;
const DELETE: u32 = 0x0001_0000;
const WRITE_DAC: u32 = 0x0004_0000;
const WRITE_OWNER: u32 = 0x0008_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const GENERIC_ALL: u32 = 0x1000_0000;

/// The access bits that let an account change what is there (write, append, delete, delete a child, rewrite the DACL, take
/// ownership).
pub const WRITE_RIGHTS: u32 = FILE_WRITE_DATA
    | FILE_APPEND_DATA
    | FILE_DELETE_CHILD
    | DELETE
    | WRITE_DAC
    | WRITE_OWNER
    | GENERIC_WRITE
    | GENERIC_ALL;

/// `INHERIT_ONLY_ACE`: the entry does not apply to the object itself, only to what is created in it.
pub const INHERIT_ONLY_ACE: u8 = 0x08;

const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;

/// Whether `sid` may hold write rights: SYSTEM, Administrators, TrustedInstaller.
pub fn is_trusted_sid(sid: &str) -> bool {
    matches!(sid, SYSTEM_SID | ADMINISTRATORS_SID | TRUSTED_INSTALLER_SID)
}

/// A name for the SIDs that matter in a message.
fn describe(sid: &str) -> String {
    let name = match sid {
        "S-1-1-0" => "Everyone",
        "S-1-5-11" => "Authenticated Users",
        "S-1-5-32-545" => "Users",
        CREATOR_OWNER_SID => "CREATOR OWNER",
        _ => return sid.to_string(),
    };
    format!("{name} ({sid})")
}

/// What is wrong with one entry of a DACL, `None` when it is fine. `ace_type` and `flags` are the entry's header, `mask` its
/// access rights, `sid` its trustee as text.
///
/// - An entry that denies narrows access: fine.
/// - An entry that allows is fine for a trusted SID, or when it grants none of [`WRITE_RIGHTS`].
/// - `CREATOR OWNER` with `INHERIT_ONLY_ACE` is fine: it does not apply to the folder, and in what is created it becomes an
///   entry for that file's owner, which the check of the created file (owner and entries) covers.
/// - Any other kind of entry that can allow (conditional, object, compound) cannot be read here and is refused.
pub fn ace_problem(ace_type: u8, flags: u8, mask: u32, sid: &str) -> Option<String> {
    match ace_type {
        // Denies (plain, object, conditional, conditional object): they only take access away.
        1 | 6 | 10 | 12 => None,
        ACCESS_ALLOWED_ACE_TYPE => {
            if is_trusted_sid(sid) || mask & WRITE_RIGHTS == 0 {
                return None;
            }
            if sid == CREATOR_OWNER_SID && flags & INHERIT_ONLY_ACE != 0 {
                return None;
            }
            Some(format!(
                "{} may change it (rights {:#x})",
                describe(sid),
                mask & WRITE_RIGHTS
            ))
        }
        other => Some(format!(
            "an access entry of type {other}, which cannot be checked"
        )),
    }
}

/// What is wrong with the owner: the owner can always rewrite the DACL, so it must be trusted too.
pub fn owner_problem(sid: &str) -> Option<String> {
    (!is_trusted_sid(sid)).then(|| format!("it is owned by {}", describe(sid)))
}

#[cfg(test)]
mod tests;
