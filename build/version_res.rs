// Shared by the `build.rs` of `dbb`, `dbb-shell` and `dbb-settings` (`include!`d, not a crate): writes a compiled
// Windows resource (`.res`) with a `VERSIONINFO` block into `OUT_DIR` and tells the linker to take it. No resource
// compiler (`rc.exe`, `windres`) and no crate are needed: the `.res` format and `VS_VERSIONINFO` are written here
// directly. Windows reads the app name the top bar shows from `FileDescription` (docs/shell-design.md 6.4,
// `top_bar::names`).
// 
// Layout references: Microsoft's "VS_VERSIONINFO structure", "VS_FIXEDFILEINFO", "StringFileInfo", "VarFileInfo" and
// the `.res` entry header ("Resource Compiler" file format: `DataSize`, `HeaderSize`, `TYPE`, `NAME`, ...).

use std::{env, fs, path::PathBuf};

/// UTF-16 units of `s` followed by a NUL, as bytes.
fn wide(s: &str) -> Vec<u8> {
    s.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect()
}

fn align4(b: &mut Vec<u8>) {
    while !b.len().is_multiple_of(4) {
        b.push(0);
    }
}

/// One `VS_VERSIONINFO`-style block: `wLength`, `wValueLength`, `wType`, the key, then the value and the children,
/// each starting on a DWORD boundary. `wLength` covers everything up to the end of the last child.
fn block(key: &str, value_len: u16, text: bool, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend([0, 0]); // wLength, set below
    b.extend(value_len.to_le_bytes());
    b.extend(u16::from(text).to_le_bytes());
    b.extend(wide(key));
    align4(&mut b);
    b.extend(value);
    for child in children {
        align4(&mut b);
        b.extend(child);
    }
    let len = b.len() as u16;
    b[0..2].copy_from_slice(&len.to_le_bytes());
    b
}

/// `1.2.3` (or `1.2.3-x`) as four numbers.
fn version_parts(version: &str) -> [u16; 4] {
    let mut parts = [0u16; 4];
    for (slot, piece) in parts.iter_mut().zip(version.split(['.', '-', '+'])) {
        *slot = piece.parse().unwrap_or(0);
    }
    parts
}

/// The `VS_VERSIONINFO` data of an application: fixed numbers, a `040904B0` (English, Unicode) string table, and the
/// `Translation` entry that names it.
pub fn version_info(description: &str, original_filename: &str, version: &str) -> Vec<u8> {
    let [a, b, c, d] = version_parts(version);
    let (ms, ls) = ((u32::from(a) << 16) | u32::from(b), (u32::from(c) << 16) | u32::from(d));
    let mut fixed = Vec::new();
    for v in [
        0xFEEF_04BD, // dwSignature
        0x0001_0000, // dwStrucVersion
        ms,          // dwFileVersionMS
        ls,          // dwFileVersionLS
        ms,          // dwProductVersionMS
        ls,          // dwProductVersionLS
        0x3F,        // dwFileFlagsMask
        0,           // dwFileFlags
        0x0004_0004, // dwFileOS: VOS_NT_WINDOWS32
        1,           // dwFileType: VFT_APP
        0,           // dwFileSubtype
        0,           // dwFileDateMS
        0,           // dwFileDateLS
    ] {
        fixed.extend(u32::to_le_bytes(v));
    }

    let stem = original_filename.strip_suffix(".exe").unwrap_or(original_filename);
    let strings: Vec<Vec<u8>> = [
        ("FileDescription", description),
        ("FileVersion", version),
        ("InternalName", stem),
        ("OriginalFilename", original_filename),
        ("ProductName", "desktop-but-better"),
        ("ProductVersion", version),
    ]
    .iter()
    .map(|(key, value)| {
        let text = wide(value);
        block(key, (text.len() / 2) as u16, true, &text, &[])
    })
    .collect();
    let table = block("040904B0", 0, true, &[], &strings);
    let string_info = block("StringFileInfo", 0, true, &[], &[table]);
    let translation = block("Translation", 4, false, &0x04B0_0409u32.to_le_bytes(), &[]);
    let var_info = block("VarFileInfo", 0, true, &[], &[translation]);
    block("VS_VERSION_INFO", fixed.len() as u16, false, &fixed, &[string_info, var_info])
}

/// A `.res` file with one `RT_VERSION` resource (id 1, English), after the mandatory empty first entry.
pub fn res_file(version_data: &[u8]) -> Vec<u8> {
    fn entry(data: &[u8], type_id: u16, name_id: u16, language: u16, memory_flags: u16) -> Vec<u8> {
        let mut e = Vec::new();
        e.extend((data.len() as u32).to_le_bytes()); // DataSize
        e.extend(32u32.to_le_bytes()); // HeaderSize
        for v in [0xFFFFu16, type_id, 0xFFFF, name_id] {
            e.extend(v.to_le_bytes()); // TYPE and NAME as ordinals
        }
        e.extend(0u32.to_le_bytes()); // DataVersion
        e.extend(memory_flags.to_le_bytes());
        e.extend(language.to_le_bytes());
        e.extend(0u32.to_le_bytes()); // Version
        e.extend(0u32.to_le_bytes()); // Characteristics
        e.extend(data);
        align4(&mut e);
        e
    }
    // The first entry of every .res file is empty (type 0, name 0).
    let mut file = entry(&[], 0, 0, 0, 0);
    // RT_VERSION is 16; the flags are MOVEABLE | PURE (what rc.exe writes).
    file.extend(entry(version_data, 16, 1, 0x0409, 0x0030));
    file
}

/// Writes the resource for the binary `original_filename` (described as `description`) and links it. Windows MSVC
/// targets only; any other target gets nothing.
#[allow(dead_code)] // a build script of a package with several binaries uses `emit_bin` instead
pub fn emit(description: &str, original_filename: &str) {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../build/version_res.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") || env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set for build scripts")).join("version.res");
    fs::write(&out, res_file(&version_info(description, original_filename, &version))).expect("write the version resource");
    // For every target of the package: the binary, and the test executables (their FileDescription is checked).
    println!("cargo:rustc-link-arg={}", out.display());
}

/// [`emit`] for one binary `bin` of a package that has several: each binary links its own resource, and nothing else
/// does. Not every build script uses both functions.
#[allow(dead_code)]
pub fn emit_bin(bin: &str, description: &str, original_filename: &str) {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../build/version_res.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") || env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set for build scripts")).join(format!("{bin}.res"));
    fs::write(&out, res_file(&version_info(description, original_filename, &version))).expect("write the version resource");
    println!("cargo:rustc-link-arg-bin={bin}={}", out.display());
}
