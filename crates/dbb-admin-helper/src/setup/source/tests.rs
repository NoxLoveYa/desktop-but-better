use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};

use super::*;
use crate::fsid::id_of_path;

#[test]
fn network_redirector_devices_are_told_from_local_ones() {
    for network in [
        r"\Device\Mup\server\share\dbb-admin-helper.exe",
        r"\Device\Mup",
        r"\device\mup\server\share\x.exe",
        r"\Device\LanmanRedirector\;Z:0\server\share\x.exe",
        r"\Device\WebDavRedirector\host\x.exe",
        r"\Device\MRxDAV\x.exe",
        r"\Device\VBoxMiniRdr\;Z:\VBoxSvr\share\x.exe",
    ] {
        assert!(is_network_device(network), "{network}");
    }
    for local in [
        r"\Device\HarddiskVolume3\Users\me\x.exe",
        r"\Device\HarddiskVolume3\Mup\x.exe",
        r"\Device\MupLike\x.exe",
        r"\Device\VhdHardDisk{1}\x.exe",
        r"C:\x.exe",
        r"\Dev",
        "",
    ] {
        assert!(!is_network_device(local), "{local}");
    }
}

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dbb-source-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_device_path_becomes_a_global_root_path_and_nothing_else_does() {
    assert_eq!(
        device_path_to_win32(r"\Device\HarddiskVolume3\Users\me\dbb-admin-helper.exe").as_deref(),
        Some(r"\\?\GLOBALROOT\Device\HarddiskVolume3\Users\me\dbb-admin-helper.exe")
    );
    for bad in [
        r"C:\Users\me\x.exe",
        r"\\?\C:\x.exe",
        r"Device\HarddiskVolume3\x.exe",
        "",
        "\\Device\\HarddiskVolume3\\x\n.exe",
    ] {
        assert_eq!(device_path_to_win32(bad), None, "{bad:?}");
    }
}

#[test]
fn the_running_file_is_opened_and_copied_from_the_handle() {
    let source = open_running_image().expect("the running image");
    let exe = std::env::current_exe().unwrap();
    assert_eq!(
        id_of_path(exe.to_str().unwrap()),
        id_of_handle(source.file.as_raw_handle())
    );
    assert_eq!(
        id_of_path(source.dir.to_str().unwrap()),
        id_of_path(exe.parent().unwrap().to_str().unwrap())
    );
    let dir = scratch("copy");
    let dest = dir.join("copy.exe");
    assert_eq!(
        source.copy_to(&dest).unwrap(),
        fs::metadata(&exe).unwrap().len()
    );
    assert_eq!(fs::read(&dest).unwrap(), fs::read(&exe).unwrap());
    // A copy never overwrites or follows what is already there.
    assert!(source.copy_to(&dest).is_err());
    // Reading twice from the same handle gives the whole file both times.
    let again = dir.join("again.exe");
    assert!(source.copy_to(&again).is_ok());
    assert_eq!(fs::read(&again).unwrap(), fs::read(&exe).unwrap());
    let _ = fs::remove_dir_all(&dir);
}

/// The child of [`a_file_renamed_while_it_runs_is_still_the_one_that_is_copied`]: the test program run from a copy that
/// the parent renames and replaces. It waits for the parent's go on stdin (no polling), then reports what it finds.
#[test]
#[ignore = "run by a_file_renamed_while_it_runs_is_still_the_one_that_is_copied, in a renamed copy"]
fn swap_child() {
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    // What a path says (GetModuleFileNameW): the planted file's length.
    let by_path = fs::metadata(std::env::current_exe().unwrap()).map_or(0, |m| m.len());
    let source = match open_running_image() {
        Ok(s) => s,
        Err(e) => {
            println!("RESULT failed: {e}");
            return;
        }
    };
    let moved = PathBuf::from(std::env::var("DBB_SOURCE_MOVED").unwrap());
    let renamed_again = moved.with_extension("again");
    let blocked = fs::rename(&moved, &renamed_again).is_err();
    if !blocked {
        let _ = fs::rename(&renamed_again, &moved);
    }
    let copy = PathBuf::from(std::env::var("DBB_SOURCE_COPY").unwrap());
    let copied = source.copy_to(&copy).unwrap_or(0);
    println!(
        "RESULT ok by_path={by_path} held={} copied={copied} blocked={blocked} dir={}",
        source.file.metadata().unwrap().len(),
        source.dir.display()
    );
}

fn field(line: &str, key: &str) -> String {
    let at = line.find(&format!(" {key}=")).expect(key) + key.len() + 2;
    let rest = &line[at..];
    rest.split(' ').next().unwrap().to_string()
}

#[test]
fn a_file_renamed_while_it_runs_is_still_the_one_that_is_copied() {
    let dir = scratch("swap");
    let child = dir.join("helper.exe");
    fs::copy(std::env::current_exe().unwrap(), &child).unwrap();
    let real_len = fs::metadata(&child).unwrap().len();
    let (moved, copy) = (dir.join("moved.exe"), dir.join("out.bin"));
    let mut process = Command::new(&child)
        .args([
            "--exact",
            "setup::source::tests::swap_child",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("DBB_SOURCE_MOVED", &moved)
        .env("DBB_SOURCE_COPY", &copy)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // The attack: the running file is renamed away and the user's own program is put at its path.
    let mut renamed = fs::rename(&child, &moved);
    for _ in 0..20 {
        if renamed.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        renamed = fs::rename(&child, &moved);
    }
    renamed.expect("a running file can be renamed");
    fs::write(&child, b"evil").unwrap();
    process.stdin.take().unwrap().write_all(b"go\n").unwrap();
    let out = process.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    // libtest prints its own "test ... " prefix on the same line.
    let line = text
        .lines()
        .find_map(|l| l.find("RESULT").map(|at| &l[at..]))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(line.starts_with("RESULT ok"), "{line}");
    // The path now leads to the planted file, the handle to the real one.
    assert_eq!(field(line, "by_path"), "4", "{line}");
    assert_eq!(field(line, "held"), real_len.to_string(), "{line}");
    assert_eq!(field(line, "copied"), real_len.to_string(), "{line}");
    assert_eq!(fs::read(&copy).unwrap(), fs::read(&moved).unwrap());
    assert_ne!(fs::read(&copy).unwrap(), b"evil");
    // While the handle is open the file cannot be renamed again.
    assert_eq!(field(line, "blocked"), "true", "{line}");
    assert!(id_of_path(&field_rest(line, "dir")).is_some());
    let _ = fs::remove_dir_all(&dir);
}

/// What follows `key=` to the end of the line (a path may hold spaces).
fn field_rest(line: &str, key: &str) -> String {
    let at = line.find(&format!(" {key}=")).expect(key) + key.len() + 2;
    line[at..].to_string()
}
