use windows::Win32::{
    Foundation::{LocalFree, HLOCAL},
    System::Threading::{GetCurrentThread, GetThreadDescription},
};

use super::*;

/// The description of the calling thread.
fn thread_name() -> String {
    // SAFETY: a plain call on the current thread; the returned string is ours and freed with `LocalFree`.
    let name = unsafe { GetThreadDescription(GetCurrentThread()) }.expect("GetThreadDescription");
    // SAFETY: `name` is a NUL-terminated wide string until it is freed.
    let text = unsafe { name.to_string() }.unwrap_or_default();
    // SAFETY: the buffer was allocated by `GetThreadDescription` and is not used again.
    unsafe { LocalFree(Some(HLOCAL(name.0.cast()))) };
    text
}

#[test]
fn a_pool_thread_is_named_once_on_its_first_frame() {
    let name = std::thread::spawn(|| {
        assert_eq!(thread_name(), "", "an unnamed thread to begin with");
        name_pool_thread();
        name_pool_thread();
        thread_name()
    })
    .join()
    .expect("thread");
    assert_eq!(name, "dbb-capture-pool");
}
