//! Who may talk to the helper, and what setup registered. Pure: the helper reads the facts (the client's session and
//! image path) and asks these functions.

/// What the helper learned about the program on the other end of the pipe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Client {
    /// `ProcessIdToSessionId` of the client; `None` when it could not be read.
    pub session: Option<u32>,
    /// `QueryFullProcessImageNameW` of the client; `None` when it could not be read.
    pub image: Option<String>,
}

/// What setup registered, plus the helper's own session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expected {
    /// The helper's own session: a client of another session is refused.
    pub session: u32,
    /// The `dbb-shell.exe` registered at setup (full path).
    pub client_image: String,
}

/// Why a client is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reject {
    SessionUnknown,
    OtherSession { client: u32, ours: u32 },
    ImageUnknown,
    OtherImage { client: String, registered: String },
}

impl std::fmt::Display for Reject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Reject::SessionUnknown => f.write_str("the client's session could not be read"),
            Reject::OtherSession { client, ours } => {
                write!(f, "the client is in session {client}, the helper in {ours}")
            }
            Reject::ImageUnknown => f.write_str("the client's program could not be read"),
            // The advice first: a reply is cut at `protocol::MAX_DETAIL` bytes, and the paths are long.
            Reject::OtherImage { client, registered } => write!(
                f,
                "not the program registered at setup (switch the setting off and on to register it again); client {client}, registered {registered}"
            ),
        }
    }
}

/// A path with its separators unified, a `\\?\` prefix gone and a trailing separator gone; the case is kept (the Windows
/// comparison, [`crate::fsid::same_path_text`], folds it by the file system's own rules).
pub fn tidy_path(p: &str) -> String {
    let p = p.trim().replace('/', "\\");
    let p = p.strip_prefix(r"\\?\").unwrap_or(&p);
    p.trim_end_matches('\\').to_string()
}

/// A path as compared in tests on any OS: [`tidy_path`] with the case folded.
pub fn normalize_path(p: &str) -> String {
    tidy_path(p).to_lowercase()
}

/// Whether two paths name the same file as far as text can tell (pure; the helper compares file identity first, see
/// [`crate::fsid::same_image`]).
pub fn same_path(a: &str, b: &str) -> bool {
    let (a, b) = (normalize_path(a), normalize_path(b));
    !a.is_empty() && a == b
}

/// Whether the process behind a pipe runs with administrator rights, from its token: `TokenIsElevated`, and when the
/// integrity level could be read, at least high (`SECURITY_MANDATORY_HIGH_RID`). A program that made the pipe name
/// in the helper's place without elevation (a stand-in) is neither.
pub fn server_token_ok(elevated: bool, integrity_rid: Option<u32>) -> bool {
    const HIGH_RID: u32 = 0x3000;
    elevated && integrity_rid.is_none_or(|rid| rid >= HIGH_RID)
}

/// Accepts the client when it is in the helper's session and runs the registered `dbb-shell.exe` (by text).
pub fn check(client: &Client, expected: &Expected) -> Result<(), Reject> {
    check_with(client, expected, same_path)
}

/// [`check`] with the comparison of the client's image and the registered one chosen by the caller: the helper compares
/// file identity first, so a rename or another spelling of the path cannot confuse it. This stops a program that is not
/// the registered one by accident; it does not stop code of the same user, which can run the registered file itself.
pub fn check_with(
    client: &Client,
    expected: &Expected,
    same_image: impl Fn(&str, &str) -> bool,
) -> Result<(), Reject> {
    match client.session {
        None => return Err(Reject::SessionUnknown),
        Some(s) if s != expected.session => {
            return Err(Reject::OtherSession {
                client: s,
                ours: expected.session,
            })
        }
        Some(_) => {}
    }
    let Some(image) = &client.image else {
        return Err(Reject::ImageUnknown);
    };
    if same_image(image, &expected.client_image) {
        Ok(())
    } else {
        Err(Reject::OtherImage {
            client: image.clone(),
            registered: expected.client_image.clone(),
        })
    }
}
#[cfg(test)]
mod tests;
