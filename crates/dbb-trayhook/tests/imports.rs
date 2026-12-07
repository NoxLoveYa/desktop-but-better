//! The DLL imports KnownDLLs only (docs/shell-design.md 6.5). Explorer loads it, and the loader searches the folder of the
//! loading program first for any imported DLL that is not a KnownDLL: a planted `VCRUNTIME140.dll` would run inside
//! explorer. `build.rs` links the C runtime statically; this reads the built DLL's import table and the machine's KnownDLLs
//! list to keep it so, and checks that the DLL exports the hook procedure under the name dbb-shell looks it up by.
//!
//! The parser and the rule are those of `crates/dbb-admin-helper/tests/imports.rs`. Allowed: every KnownDLL (read from the
//! registry now), `kernel32` and `ntdll` (always loaded first), and the `api-ms-win-core-*` API sets (the loader resolves
//! them from its own schema to System32 DLLs, never from a folder). The DLL is built here when the test run did not build
//! it (`cargo test` builds the rlib of a library that is also a cdylib); `cargo test --release -p dbb-trayhook --test
//! imports` checks the release DLL the same way.

#![cfg(windows)]

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::OnceLock;

use windows::{
    core::{w, PWSTR},
    Win32::{
        Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS},
        System::{
            LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_FLAGS},
            Registry::{
                RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
            },
        },
    },
};

const REG_SZ: u32 = 1;

fn u16_at(d: &[u8], at: usize) -> usize {
    u16::from_le_bytes([d[at], d[at + 1]]) as usize
}

fn u32_at(d: &[u8], at: usize) -> usize {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]]) as usize
}

/// The DLL names in the import table and the delay-import table of the PE file `d`.
fn imported_dlls(d: &[u8]) -> Vec<String> {
    let pe = u32_at(d, 0x3C);
    assert_eq!(&d[pe..pe + 4], b"PE\0\0", "not a PE file");
    let sections = u16_at(d, pe + 6);
    let optional = pe + 24;
    let optional_size = u16_at(d, pe + 20);
    let directories = optional
        + if u16_at(d, optional) == 0x20B {
            112
        } else {
            96
        };
    let table = optional + optional_size;
    // (virtual address, size, file offset) of each section.
    let spans: Vec<(usize, usize, usize)> = (0..sections)
        .map(|i| {
            let s = table + 40 * i;
            let (virtual_size, raw_size) = (u32_at(d, s + 8), u32_at(d, s + 16));
            (
                u32_at(d, s + 12),
                virtual_size.max(raw_size),
                u32_at(d, s + 20),
            )
        })
        .collect();
    let offset = |rva: usize| {
        spans
            .iter()
            .find(|(va, size, _)| (*va..va + size).contains(&rva))
            .map(|(va, _, raw)| rva - va + raw)
            .expect("an RVA outside every section")
    };
    let mut names = Vec::new();
    // (directory index, entry size, offset of the name RVA in an entry): import, then delay import.
    for (index, size, name_at) in [(1usize, 20usize, 12usize), (13, 32, 4)] {
        let rva = u32_at(d, directories + 8 * index);
        if rva == 0 {
            continue;
        }
        let mut entry = offset(rva);
        while d[entry..entry + size].iter().any(|b| *b != 0) {
            let start = offset(u32_at(d, entry + name_at));
            let len = d[start..].iter().position(|b| *b == 0).unwrap();
            names.push(String::from_utf8_lossy(&d[start..start + len]).into_owned());
            entry += size;
        }
    }
    names
}

/// The names in `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\KnownDLLs`, lowercase, with `.dll`.
fn known_dlls() -> HashSet<String> {
    let mut key = HKEY::default();
    // SAFETY: a plain call with a constant name; `key` is a live local, closed below.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            w!(r"SYSTEM\CurrentControlSet\Control\Session Manager\KnownDLLs"),
            None,
            KEY_READ,
            &mut key,
        )
    };
    assert_eq!(status, ERROR_SUCCESS, "KnownDLLs could not be opened");
    let mut known = HashSet::new();
    for index in 0.. {
        let (mut name, mut data) = (vec![0u16; 256], vec![0u8; 1024]);
        let (mut name_len, mut data_len, mut kind) = (name.len() as u32, data.len() as u32, 0u32);
        // SAFETY: the buffers are live locals of the lengths passed.
        let status = unsafe {
            RegEnumValueW(
                key,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_len,
                None,
                Some(&mut kind),
                Some(data.as_mut_ptr()),
                Some(&mut data_len),
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        assert_eq!(status, ERROR_SUCCESS, "KnownDLLs value {index}");
        let name = String::from_utf16_lossy(&name[..name_len as usize]);
        // `DllDirectory` and `DllDirectory32` hold folders, not DLL names.
        if kind != REG_SZ || name.to_ascii_lowercase().starts_with("dlldirectory") {
            continue;
        }
        let units: Vec<u16> = (0..data_len as usize / 2)
            .map(|i| u16::from_le_bytes([data[2 * i], data[2 * i + 1]]))
            .take_while(|u| *u != 0)
            .collect();
        let mut dll = String::from_utf16_lossy(&units).to_ascii_lowercase();
        if !dll.ends_with(".dll") {
            dll.push_str(".dll");
        }
        known.insert(dll);
    }
    // SAFETY: opened above, not used again.
    let _ = unsafe { RegCloseKey(key) };
    known
}

/// The imports that no folder-planted DLL could stand in for: not a KnownDLL, not `kernel32`/`ntdll`, not a core API set.
fn violations(imports: &[String], known: &HashSet<String>) -> Vec<String> {
    imports
        .iter()
        .filter(|dll| {
            let dll = dll.to_ascii_lowercase();
            !(known.contains(&dll)
                || dll == "kernel32.dll"
                || dll == "ntdll.dll"
                || dll.starts_with("api-ms-win-core-"))
        })
        .cloned()
        .collect()
}

/// The built DLL of the debug or the release profile, in `target\<profile>`; built now when it is not there (or is older than
/// the sources: a `cargo build` is a no-op when it is current). Both are checked whatever profile the test run uses: the
/// release DLL is the one that ships.
fn built_dll(release: bool) -> PathBuf {
    static DLLS: [OnceLock<PathBuf>; 2] = [OnceLock::new(), OnceLock::new()];
    DLLS[usize::from(release)]
        .get_or_init(|| {
            // The test exe sits somewhere below `target\<profile>` (`deps`, or `build\<package>\<hash>\out`).
            let exe = std::env::current_exe().expect("the test exe");
            let profile = exe
                .ancestors()
                .find(|p| {
                    p.file_name()
                        .is_some_and(|n| n == "debug" || n == "release")
                })
                .expect("the profile folder above the test exe");
            let target = profile.parent().expect("the target folder");
            let mut build = std::process::Command::new(
                std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()),
            );
            build.args(["build", "-p", "dbb-trayhook", "-j", "2"]);
            if release {
                build.arg("--release");
            }
            let status = build.status().expect("cargo build -p dbb-trayhook");
            assert!(status.success(), "cargo build -p dbb-trayhook failed");
            let dll = target
                .join(if release { "release" } else { "debug" })
                .join("dbb_trayhook.dll");
            assert!(dll.is_file(), "{} was not built", dll.display());
            dll
        })
        .clone()
}

fn check_imports(dll: &std::path::Path) {
    let imports = imported_dlls(&std::fs::read(dll).expect("the built DLL"));
    // Shown with `--nocapture`: the list the rule is checked against.
    eprintln!("{} imports: {imports:?}", dll.display());
    assert!(
        imports
            .iter()
            .any(|d| d.eq_ignore_ascii_case("kernel32.dll")),
        "the parser found no kernel32 in {}: {imports:?}",
        dll.display()
    );
    assert!(
        imports.iter().any(|d| d.eq_ignore_ascii_case("user32.dll")),
        "the hook calls user32: {imports:?}"
    );
    let bad = violations(&imports, &known_dlls());
    assert!(
        bad.is_empty(),
        "{} imports DLLs that are not KnownDLLs: {bad:?} (all imports: {imports:?})",
        dll.display()
    );
}

#[test]
fn the_built_dll_imports_known_dlls_only() {
    check_imports(&built_dll(false));
}

#[test]
fn the_release_dll_imports_known_dlls_only() {
    check_imports(&built_dll(true));
}

/// Texts of Rust's panic machinery. The release profile aborts on a panic, which would end explorer; the hook has no
/// panicking path, so none of these may be in the DLL (they are only linked when some code can reach a panic).
const PANIC_TEXTS: [&str; 5] = [
    "panicked at",
    "called `Result::unwrap()`",
    "called `Option::unwrap()`",
    "index out of bounds",
    "attempt to ",
];

#[test]
fn the_release_dll_has_no_panic_machinery() {
    let dll = built_dll(true);
    let bytes = std::fs::read(&dll).expect("the release DLL");
    let found: Vec<&str> = PANIC_TEXTS
        .iter()
        .copied()
        .filter(|text| bytes.windows(text.len()).any(|w| w == text.as_bytes()))
        .collect();
    assert!(
        found.is_empty(),
        "{} contains panic texts {found:?}: some code in the hook can panic",
        dll.display()
    );
}

#[test]
fn the_panic_scan_finds_a_panic_text() {
    let mut bytes = vec![0u8; 64];
    bytes.extend_from_slice(b"thread 'x' panicked at src/lib.rs:1:1");
    assert!(PANIC_TEXTS
        .iter()
        .any(|text| bytes.windows(text.len()).any(|w| w == text.as_bytes())));
}

#[test]
fn a_planted_runtime_or_psapi_would_be_caught() {
    let known: HashSet<String> = ["kernel32.dll", "advapi32.dll", "user32.dll"]
        .map(String::from)
        .into();
    let imports: Vec<String> = [
        "KERNEL32.dll",
        "USER32.dll",
        "ntdll.dll",
        "api-ms-win-core-synch-l1-2-0.dll",
        "VCRUNTIME140.dll",
        "api-ms-win-crt-runtime-l1-1-0.dll",
        "psapi.dll",
    ]
    .map(String::from)
    .into();
    assert_eq!(
        violations(&imports, &known),
        [
            "VCRUNTIME140.dll",
            "api-ms-win-crt-runtime-l1-1-0.dll",
            "psapi.dll"
        ]
    );
}

/// Loading the DLL into this process is harmless (the hook only runs when installed on a thread) and shows the export is
/// there under the name `dbb-shell` asks for.
#[test]
fn the_built_dll_exports_the_hook_procedure_by_name() {
    let dll = built_dll(false);
    let wide: Vec<u16> = dll
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: a NUL-terminated path; the DLL has no `DllMain` work of its own.
    let module = unsafe {
        LoadLibraryExW(
            windows::core::PCWSTR(wide.as_ptr()),
            None,
            LOAD_LIBRARY_FLAGS(0),
        )
    };
    let module = module.expect("the DLL loads");
    let name = std::ffi::CString::new(dbb_trayhook::HOOK_EXPORT).unwrap();
    // SAFETY: `module` is loaded and `name` is NUL-terminated.
    let proc = unsafe { GetProcAddress(module, windows::core::PCSTR(name.as_ptr().cast())) };
    assert!(
        proc.is_some(),
        "no export named {}",
        dbb_trayhook::HOOK_EXPORT
    );
}
