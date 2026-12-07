//! Links the helper with `/DEPENDENTLOADFLAG:0x800` (`LOAD_LIBRARY_SEARCH_SYSTEM32`): the libraries the loader brings in
//! before `main` runs are searched in System32 only. The helper runs elevated and may start from a folder the user can
//! write, so a DLL planted next to it must not be loaded. `main` also calls `SetDefaultDllDirectories` for the rest.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
}
