use super::*;
use crate::sweep::{AppBarRestore, StateClaim};

fn done(confirmed: bool) -> EndSession {
    EndSession::Restored(AppBarRestore {
        target: false,
        confirmed,
    })
}

#[test]
fn a_restart_manager_close_gives_the_claim_back_unless_the_worker_confirmed_or_timed_out() {
    // Failed (Ok(Err)) or never ran: the main thread's restore retries.
    assert!(gives_claim_back(true, Some(None)));
    // Returned, not confirmed.
    assert!(gives_claim_back(true, Some(Some(&done(false)))));
    let kept = EndSession::RestoredFileKept(AppBarRestore {
        target: false,
        confirmed: false,
    });
    assert!(gives_claim_back(true, Some(Some(&kept))));
    // Confirmed, or skipped because the file is not ours: done.
    assert!(!gives_claim_back(true, Some(Some(&done(true)))));
    assert!(!gives_claim_back(
        true,
        Some(Some(&EndSession::Skipped(StateClaim::Gone)))
    ));
    assert!(!gives_claim_back(
        true,
        Some(Some(&EndSession::Skipped(StateClaim::Other)))
    ));
    // A timeout: the worker may still be inside SHAppBarMessage.
    assert!(!gives_claim_back(true, None));
    // A real logoff: the process ends, nothing to retry.
    assert!(!gives_claim_back(false, Some(None)));
    assert!(!gives_claim_back(false, Some(Some(&done(false)))));
}
