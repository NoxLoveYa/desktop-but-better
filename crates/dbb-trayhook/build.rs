//! Link settings of the DLL, which explorer loads: no DLL planted next to it may ever be loaded because of it.
//!
//! Same rules as `dbb-admin-helper`'s `build.rs` (read its header): the DLL imports KnownDLLs only (and `ntdll`,
//! `kernel32` and the `api-ms-win-core-*` API sets), checked by `tests/imports.rs`; the C runtime is linked statically so
//! `VCRUNTIME140.dll` and the `api-ms-win-crt-*` sets are not imported, and `/DEPENDENTLOADFLAG:0x800` makes the loader
//! search System32 only for what the DLL imports. `.cargo/config.toml` is shared by every crate, so the default libraries
//! are swapped here with link arguments for this crate's DLL only.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-cdylib=/DEPENDENTLOADFLAG:0x800");
        for lib in ["msvcrt", "vcruntime", "ucrt"] {
            println!("cargo:rustc-link-arg-cdylib=/NODEFAULTLIB:{lib}.lib");
        }
        for lib in ["libcmt", "libvcruntime", "libucrt"] {
            println!("cargo:rustc-link-arg-cdylib=/DEFAULTLIB:{lib}.lib");
        }
    }
}
