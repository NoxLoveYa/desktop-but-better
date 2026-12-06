//! The preset folder (`docs/settings-presets.md` 2.8): one JSON file per preset, written atomically. Paths come in as
//! arguments (the settings window passes `settings_dir()\presets`); nothing here watches the folder or keeps state.

use std::fmt;
use std::path::{Path, PathBuf};

use super::{
    builtin, clean_name, import_json, to_json, ImportError, Imported, Preset, MAX_JSON_BYTES,
};
use crate::atomic_write;

/// Most files that `list` reads.
pub const MAX_FILES: usize = 200;
/// Longest file name stem made from a preset name.
const MAX_SLUG: usize = 48;
/// How many `-2`, `-3` and so on `save` tries before it gives up.
const MAX_SUFFIX: u32 = 999;

/// One `*.json` file of the folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub path: PathBuf,
    /// The file name, with its extension.
    pub file_name: String,
    /// The preset, or why the file is not one (the window greys it out and offers Delete).
    pub item: Result<Imported, ImportError>,
}

impl Listed {
    /// What the list shows: the preset's name, or the file name when the file is not a preset.
    pub fn display_name(&self) -> &str {
        self.item.as_ref().map_or(&self.file_name, |i| &i.name)
    }
}

/// Why a folder operation failed.
#[derive(Debug)]
pub enum FolderError {
    /// The name is empty after cleaning.
    BadName,
    /// The name is one of a built-in preset.
    Reserved,
    /// Another preset has the name (ignoring case); the file is given. Ask "Replace “X”?" and call again with `replace`.
    NameTaken(PathBuf),
    /// The file is not directly in the folder, or is not a `.json` file.
    NotInFolder,
    /// The file is not a preset.
    Invalid(ImportError),
    /// A file operation failed.
    Write(crate::Error),
    Fs {
        path: PathBuf,
        source: std::io::Error,
    },
}

impl fmt::Display for FolderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadName => f.write_str("A preset needs a name."),
            Self::Reserved => f.write_str("That name belongs to a built-in preset."),
            Self::NameTaken(_) => f.write_str("A preset with that name exists."),
            Self::NotInFolder => f.write_str("That file is not in the presets folder."),
            Self::Invalid(e) => e.fmt(f),
            Self::Write(e) => e.fmt(f),
            Self::Fs { path, source } => write!(f, "{}: {source}", path.display()),
        }
    }
}

impl std::error::Error for FolderError {}

fn is_json_name(name: &str) -> bool {
    name.len() > ".json".len() && name.to_ascii_lowercase().ends_with(".json")
}

/// Reads one file as a preset. A file over `MAX_JSON_BYTES` is refused before it is read.
fn load(path: &Path) -> Result<Imported, ImportError> {
    let unreadable = || ImportError::NotPreset("the file cannot be read".into());
    let len = std::fs::metadata(path).map_err(|_| unreadable())?.len();
    if len > MAX_JSON_BYTES as u64 {
        return Err(ImportError::TooLarge);
    }
    let bytes = std::fs::read(path).map_err(|_| unreadable())?;
    let text =
        String::from_utf8(bytes).map_err(|_| ImportError::NotPreset("it is not text".into()))?;
    import_json(&text)
}

/// Every `*.json` file of `dir` (at most `MAX_FILES`, in file name order, the others are not read), sorted by the name
/// shown, ignoring case. A missing folder is an empty list.
pub fn list(dir: &Path) -> Vec<Listed> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = read
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_json_name(n))
        .collect();
    names.sort();
    names.truncate(MAX_FILES);
    let mut out: Vec<Listed> = names
        .into_iter()
        .map(|file_name| {
            let path = dir.join(&file_name);
            Listed {
                item: load(&path),
                path,
                file_name,
            }
        })
        .collect();
    out.sort_by_cached_key(|l| l.display_name().to_lowercase());
    out
}

/// The file name stem of a preset name: ASCII letters and digits in lower case, every other run of characters one `-`,
/// at most 48 characters; `preset` when nothing is left. A Windows device name (`con`, `nul`, `com1`, …) gets `-preset`
/// after it, since a file of that name opens the device.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            if gap && !out.is_empty() {
                out.push('-');
            }
            gap = false;
            out.push(c.to_ascii_lowercase());
        } else {
            gap = true;
        }
    }
    out.truncate(MAX_SLUG);
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "preset".into()
    } else if is_device_name(&out) {
        format!("{out}-preset")
    } else {
        out
    }
}

fn is_device_name(stem: &str) -> bool {
    matches!(stem, "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

/// The first free `slug.json`, `slug-2.json`, …
fn free_path(dir: &Path, slug: &str) -> Result<PathBuf, FolderError> {
    let first = dir.join(format!("{slug}.json"));
    if !first.exists() {
        return Ok(first);
    }
    (2..=MAX_SUFFIX)
        .map(|n| dir.join(format!("{slug}-{n}.json")))
        .find(|p| !p.exists())
        .ok_or_else(|| FolderError::Fs {
            path: first,
            source: std::io::Error::other("no free file name"),
        })
}

/// The file of the preset called `name` (ignoring case), other than the file `except`.
fn find_named(dir: &Path, name: &str, except: Option<&str>) -> Option<PathBuf> {
    let wanted = name.to_lowercase();
    list(dir).into_iter().find_map(|l| {
        let same = l
            .item
            .as_ref()
            .is_ok_and(|i| i.name.to_lowercase() == wanted);
        (same && Some(l.file_name.as_str()) != except).then_some(l.path)
    })
}

/// Checks a name for a new or renamed preset: cleaned, not empty, not a built-in's.
fn checked_name(raw: &str) -> Result<String, FolderError> {
    let name = clean_name(raw);
    if name.is_empty() {
        return Err(FolderError::BadName);
    }
    if builtin::is_builtin_name(&name) {
        return Err(FolderError::Reserved);
    }
    Ok(name)
}

/// Writes `p` as a new file `slug.json` (`slug-2.json` when taken). When a preset of the same name exists (ignoring case)
/// the call fails with `NameTaken`, or, with `replace`, writes over that file. Returns the file.
pub fn save(dir: &Path, p: &Preset, replace: bool) -> Result<PathBuf, FolderError> {
    let name = checked_name(&p.name)?;
    let preset = Preset::new(name.clone(), p.settings.clone());
    let path = match find_named(dir, &name, None) {
        Some(taken) if !replace => return Err(FolderError::NameTaken(taken)),
        Some(taken) => taken,
        None => free_path(dir, &slug(&name))?,
    };
    atomic_write(&path, &to_json(&preset)).map_err(FolderError::Write)?;
    Ok(path)
}

/// The file name of `file` when it is a `.json` file directly in `dir`.
fn file_in(dir: &Path, file: &Path) -> Result<String, FolderError> {
    let name = file.file_name().and_then(|n| n.to_str());
    match name {
        Some(n) if file.parent() == Some(dir) && is_json_name(n) => Ok(n.to_string()),
        _ => Err(FolderError::NotInFolder),
    }
}

/// Rewrites `name` inside `file` (atomically); the file name stays. A name that another preset has fails with
/// `NameTaken`, or, with `replace`, deletes that other file once the rename is written.
pub fn rename(dir: &Path, file: &Path, new_name: &str, replace: bool) -> Result<(), FolderError> {
    let file_name = file_in(dir, file)?;
    let name = checked_name(new_name)?;
    let current = load(file).map_err(FolderError::Invalid)?;
    let other = find_named(dir, &name, Some(&file_name));
    if let Some(taken) = other.clone().filter(|_| !replace) {
        return Err(FolderError::NameTaken(taken));
    }
    let renamed = Preset::new(name, current.preset.settings);
    atomic_write(file, &to_json(&renamed)).map_err(FolderError::Write)?;
    if let Some(other) = other {
        remove(&other)?;
    }
    Ok(())
}

/// Removes the file of a preset (or of a file that is not one).
pub fn delete(dir: &Path, file: &Path) -> Result<(), FolderError> {
    file_in(dir, file)?;
    remove(file)
}

fn remove(path: &Path) -> Result<(), FolderError> {
    std::fs::remove_file(path).map_err(|source| FolderError::Fs {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests;
