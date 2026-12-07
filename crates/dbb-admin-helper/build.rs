//! Link settings of the helper exe, which runs elevated and may start from a folder the user can write: no DLL planted
//! next to it may ever be loaded.
//!
//! - The exe imports KnownDLLs only (and `ntdll`, `kernel32` and the `api-ms-win-core-*` API sets, which the loader
//!   resolves from System32), checked by `tests/imports.rs`. A DLL that is not a KnownDLL is searched for by the loader in
//!   the exe's own folder first, and whether `/DEPENDENTLOADFLAG` protects an exe's static imports is not documented to
//!   hold. So the C runtime is linked statically for this binary (`libcmt`, `libvcruntime`, `libucrt` instead of
//!   `VCRUNTIME140.dll` and `api-ms-win-crt-*`), and the code uses `K32GetMappedFileNameW` from `kernel32` instead of
//!   `psapi.dll`.
//! - `/DEPENDENTLOADFLAG:0x800` (`LOAD_LIBRARY_SEARCH_SYSTEM32`) stays as defence in depth: the libraries the loader
//!   brings in before `main` runs are searched in System32 only. `main` also calls `SetDefaultDllDirectories` for the
//!   rest.
//!
//! `+crt-static` cannot be set for one binary through Cargo, and `.cargo/config.toml` is shared by every crate, so the
//! default libraries are swapped here with link arguments for this crate's binaries only.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
        for lib in ["msvcrt", "vcruntime", "ucrt"] {
            println!("cargo:rustc-link-arg-bins=/NODEFAULTLIB:{lib}.lib");
        }
        for lib in ["libcmt", "libvcruntime", "libucrt"] {
            println!("cargo:rustc-link-arg-bins=/DEFAULTLIB:{lib}.lib");
        }
    }
}
