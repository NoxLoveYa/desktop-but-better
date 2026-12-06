use super::*;

use crate::bar::Rect;
use crate::tray::host::taskbar_pos::{block_is_the_calls, fits, own_elevated, plan, Leave, Plan};
use crate::tray::rects::{self, Place};
use dbb_taskbar::os::windows::appbar_wire::{wire_message, WIRE_ABD_SIZE};
use windows::Win32::Foundation::RECT;
use windows::Win32::System::Memory::{PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE};
use windows::Win32::UI::Shell::{
    SHAllocShared, SHFreeShared, SHLockShared, SHUnlockShared, ABE_BOTTOM, ABE_TOP, ABM_GETSTATE,
    ABM_GETTASKBARPOS, APPBARDATA,
};

const OWN: u32 = 4242;
/// The process of an app that asks (not ours).
const APP: u32 = 7777;

fn r(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

/// The top bar of the primary monitor: 37 px of strip.
fn top_bar() -> Place {
    Place {
        strip: r(0, 0, 2560, 37),
        monitor: r(0, 0, 2560, 1440),
    }
}

fn abd(edge: u32) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: HWND(0x10 as *mut c_void),
        uEdge: edge,
        rc: RECT {
            left: 1,
            top: 2,
            right: 3,
            bottom: 4,
        },
        ..Default::default()
    }
}

fn call(message: u32, shared: u64, process: u32) -> Vec<u8> {
    wire_message(message, &abd(ABE_BOTTOM), shared, process)
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .collect()
}

#[test]
fn the_top_bar_is_reported_at_the_top_edge_with_the_strip_of_the_bar() {
    assert_eq!(
        plan(
            &call(ABM_GETTASKBARPOS, 0xc18a, OWN),
            OWN,
            APP,
            false,
            Some(top_bar())
        ),
        Plan::Answer {
            shared: 0xc18a,
            process: OWN,
            hwnd: 0x10,
            edge: ABE_TOP,
            rc: (0, 0, 2560, 37),
        },
        "uEdge is the top, rc the strip (not the monitor, not explorer's bottom rectangle)"
    );
    // The bar of a monitor left of the primary: negative x stays negative.
    let left = Place {
        strip: r(-2560, 0, 0, 37),
        monitor: r(-2560, 0, 0, 1440),
    };
    let Plan::Answer { rc, .. } = plan(
        &call(ABM_GETTASKBARPOS, 1, OWN),
        OWN,
        APP,
        false,
        Some(left),
    ) else {
        panic!("answered");
    };
    assert_eq!(rc, (-2560, 0, 0, 37));
}

#[test]
fn a_call_we_cannot_answer_safely_is_left_to_explorer() {
    let good = call(ABM_GETTASKBARPOS, 0xc18a, OWN);
    let leave = |bytes: &[u8], elevated, place| match plan(bytes, OWN, APP, elevated, place) {
        Plan::Leave(why) => why,
        a => panic!("answered: {a:?}"),
    };
    assert_eq!(
        leave(&call(ABM_GETSTATE, 0, OWN), false, Some(top_bar())),
        Leave::NotOurs,
        "another app bar message"
    );
    assert_eq!(
        leave(
            &call(ABM_GETTASKBARPOS, 0xc18a, OWN + 1),
            false,
            Some(top_bar())
        ),
        Leave::OtherProcess,
        "the handle is said to be valid in a process that is not ours: shell32 never writes that"
    );
    assert_eq!(
        leave(&call(ABM_GETTASKBARPOS, 0xc18a, 4), false, Some(top_bar())),
        Leave::OtherProcess,
        "a process word of the caller's choosing, even a system process"
    );
    assert_eq!(
        leave(&good[..60], false, Some(top_bar())),
        Leave::NotOurs,
        "another layout"
    );
    assert_eq!(
        leave(&call(ABM_GETTASKBARPOS, 0, OWN), false, Some(top_bar())),
        Leave::NoBlock,
        "no shared block"
    );
    assert_eq!(
        leave(&call(ABM_GETTASKBARPOS, 0xc18a, 0), false, Some(top_bar())),
        Leave::NoBlock,
        "no process to lock the handle of"
    );
    assert_eq!(
        leave(&good, true, Some(top_bar())),
        Leave::Elevated,
        "an elevated dbb locks nothing"
    );
    assert_eq!(
        leave(&good, false, None),
        Leave::NoBar,
        "no bar laid out: nothing to report"
    );
}

#[test]
fn a_call_from_our_own_process_is_never_answered_with_the_top_bar() {
    // Seen on the owner's PC: after a dock click dbb-shell made 6 calls itself and the host told it "the taskbar is the top
    // bar, 29 px". Whatever the block, the bar, the elevation: our own process gets explorer's answer.
    for (elevated, place) in [
        (false, Some(top_bar())),
        (false, None),
        (true, Some(top_bar())),
    ] {
        for shared in [0u64, 0xc18a] {
            assert_eq!(
                plan(
                    &call(ABM_GETTASKBARPOS, shared, OWN),
                    OWN,
                    OWN,
                    elevated,
                    place
                ),
                Plan::Leave(Leave::OwnProcess),
                "shared {shared:#x}, elevated {elevated}, place {place:?}"
            );
        }
    }
    // Another layout is still "not ours" first: nothing is said about it at all.
    assert_eq!(
        plan(
            &call(ABM_GETSTATE, 0, OWN),
            OWN,
            OWN,
            false,
            Some(top_bar())
        ),
        Plan::Leave(Leave::NotOurs)
    );
    // An app's call (any other sender, 0 included: no window to tell) is answered as before.
    for sender in [APP, 0] {
        assert!(matches!(
            plan(
                &call(ABM_GETTASKBARPOS, 0xc18a, OWN),
                OWN,
                sender,
                false,
                Some(top_bar())
            ),
            Plan::Answer { .. }
        ));
    }
}

#[test]
fn a_block_that_is_not_the_calls_own_copy_is_never_written() {
    let mut block = [0u32; WIRE_ABD_SIZE / 4];
    block[0] = WIRE_ABD_SIZE as u32;
    block[1] = 0x10;
    assert!(block_is_the_calls(&block, 0x10));
    assert!(
        !block_is_the_calls(&block, 0x11),
        "word 1 is another window than the call's"
    );
    block[0] = 0x28 + 4;
    assert!(!block_is_the_calls(&block, 0x10), "word 0 is not 40");
    block[0] = 0;
    assert!(!block_is_the_calls(&block, 0x10), "an empty page");
}

#[test]
fn the_answer_is_written_only_into_writable_memory_that_holds_it() {
    let rw = PAGE_READWRITE.0;
    let (base, region) = (0x1000_0000usize, 0x1000usize);
    assert!(fits(base + 8, WIRE_ABD_SIZE, base, region, rw));
    assert!(fits(
        base + region - WIRE_ABD_SIZE,
        WIRE_ABD_SIZE,
        base,
        region,
        rw
    ));
    assert!(
        !fits(
            base + region - WIRE_ABD_SIZE + 1,
            WIRE_ABD_SIZE,
            base,
            region,
            rw
        ),
        "one byte past the end"
    );
    assert!(
        !fits(base - 1, WIRE_ABD_SIZE, base, region, rw),
        "before the region"
    );
    assert!(
        !fits(usize::MAX - 3, WIRE_ABD_SIZE, base, region, rw),
        "no wrap-around"
    );
    assert!(!fits(base, WIRE_ABD_SIZE, base, region, PAGE_READONLY.0));
    assert!(!fits(base, WIRE_ABD_SIZE, base, region, PAGE_NOACCESS.0));
}

/// Reads the 40 bytes of the block as words and frees it, as `SHAppBarMessage` does after the call.
fn read_and_free(block: HANDLE, pid: u32) -> Vec<u32> {
    // SAFETY: the block was made by `SHAllocShared` for this process in the test and is locked, read and freed once.
    unsafe {
        let p = SHLockShared(block, pid);
        assert!(!p.is_null(), "the caller can lock its block again");
        let words = std::slice::from_raw_parts(p as *const u32, WIRE_ABD_SIZE / 4).to_vec();
        let _ = SHUnlockShared(p);
        let _ = SHFreeShared(block, pid);
        words
    }
}

/// The real thing through the window procedure of an isolated host: a block the caller made for our process, the call as
/// shell32 sends it, the reply `TRUE` and the top bar in the block; and, with no bar laid out, no answer and the block as it
/// was (explorer is asked: none here).
#[test]
fn a_taskbar_position_call_is_answered_in_the_callers_block_and_only_when_a_bar_is_laid_out() {
    if own_elevated() {
        eprintln!("skipped: this test process is elevated, the host answers nothing then");
        return;
    }
    let _one = one_host();
    let mut host = spawn(1, isolated("taskbarpos")).expect("a thread");
    let ours = window_of(&host);
    let own = std::process::id();
    let make_block_with = |patch: &dyn Fn(&mut [u32; 16])| {
        // The caller's copy of its data, as it travels: the first 40 bytes of the wire message.
        let mut data = wire_message(ABM_GETTASKBARPOS, &abd(ABE_BOTTOM), 0, 0);
        patch(&mut data);
        // SAFETY: `data` is a live local of 64 bytes, 40 of them are copied; the block is made for this process, the one the
        // call is sent to.
        let block = unsafe { SHAllocShared(Some(data.as_ptr().cast()), WIRE_ABD_SIZE as u32, own) };
        assert!(!block.is_invalid(), "SHAllocShared for our own process");
        block
    };
    let make_block = || make_block_with(&|_| {});
    let ask_as = |block: HANDLE, process: u32| {
        let words = wire_message(
            ABM_GETTASKBARPOS,
            &abd(ABE_BOTTOM),
            block.0 as usize as u64,
            process,
        );
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        send_copydata(ours, 0, &bytes)
    };
    let ask = |block: HANDLE| ask_as(block, own);
    let as_made = [0x28, 0x10, 0, ABE_BOTTOM, 1, 2, 3, 4, 0, 0];

    // No bar yet.
    let block = make_block();
    assert_eq!(ask(block), 0, "left to explorer (none in an isolated host)");
    assert_eq!(
        read_and_free(block, own),
        as_made,
        "the block is as the caller made it"
    );

    // A bar on the primary monitor.
    rects::publish_place("host-test-pos", top_bar());
    let block = make_block();
    let reply = ask(block);
    let words = read_and_free(block, own);
    assert_eq!(reply, 1, "TRUE");
    assert_eq!(
        words,
        [0x28, 0x10, 0, ABE_TOP, 0, 0, 2560, 37, 0, 0],
        "edge and rectangle replaced, the other words kept"
    );

    // With the bar laid out, three calls that must not touch the block: a process word that is not ours, a block whose
    // window is not the call's, a block whose size word is not 40.
    let block = make_block();
    assert_eq!(ask_as(block, own + 1), 0, "another process word");
    assert_eq!(read_and_free(block, own), as_made, "left as it was");
    let block = make_block_with(&|d| d[1] = 0x99);
    assert_eq!(ask(block), 0, "another window in the block");
    assert_eq!(
        read_and_free(block, own),
        [0x28, 0x99, 0, ABE_BOTTOM, 1, 2, 3, 4, 0, 0],
        "left as it was"
    );
    let block = make_block_with(&|d| d[0] = 0x2c);
    assert_eq!(ask(block), 0, "a block that does not say 40");
    assert_eq!(
        read_and_free(block, own),
        [0x2c, 0x10, 0, ABE_BOTTOM, 1, 2, 3, 4, 0, 0],
        "left as it was"
    );
    rects::forget("host-test-pos");

    host.close();
    assert!(host.wait(Duration::from_secs(5)), "the thread ended");
}

/// The same call made by a **real other process**, as shell32 makes it: the block comes from `SHAllocShared` (shlwapi ordinal
/// 7) in a PowerShell process for ours, the handle is a real one valid in our process, and `SHLockShared(handle, our pid)`
/// maps it. (The in-process test above gets a pointer back from `SHAllocShared`, which is not a handle.) Spawns PowerShell
/// and compiles a small P/Invoke class: run by hand with `cargo test -p dbb-shell cross_process -- --ignored --nocapture`.
#[test]
#[ignore = "spawns powershell; run by hand"]
fn cross_process_block_from_another_process_is_locked_written_and_read_back_by_the_caller() {
    const SCRIPT: &str = r##"
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices;
public static class W {
  [DllImport("shlwapi.dll", EntryPoint="#7")] public static extern IntPtr SHAllocShared(byte[] d, uint size, uint pid);
  [DllImport("shlwapi.dll", EntryPoint="#8")] public static extern IntPtr SHLockShared(IntPtr h, uint pid);
  [DllImport("shlwapi.dll", EntryPoint="#9")] public static extern bool SHUnlockShared(IntPtr p);
  [DllImport("shlwapi.dll", EntryPoint="#10")] public static extern bool SHFreeShared(IntPtr h, uint pid);
  [StructLayout(LayoutKind.Sequential)] public struct CDS { public UIntPtr dwData; public uint cbData; public IntPtr lpData; }
  [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, ref CDS l);
}
'@
$host_hwnd = [IntPtr][int64]$env:DBB_T_HWND
$host_pid = [uint32]$env:DBB_T_PID
$data = New-Object byte[] 40
[BitConverter]::GetBytes([uint32]40).CopyTo($data, 0)
[BitConverter]::GetBytes([uint32]3).CopyTo($data, 12)
$h = [W]::SHAllocShared($data, 40, $host_pid)
$words = New-Object uint32[] 16
$words[0] = 40; $words[3] = 3; $words[10] = 5
$words[12] = [uint32]($h.ToInt64() -band 0xFFFFFFFF); $words[13] = [uint32]($h.ToInt64() -shr 32)
$words[14] = $host_pid
$bytes = New-Object byte[] 64
[Buffer]::BlockCopy($words, 0, $bytes, 0, 64)
$mem = [Runtime.InteropServices.Marshal]::AllocHGlobal(64)
[Runtime.InteropServices.Marshal]::Copy($bytes, 0, $mem, 64)
$cds = New-Object W+CDS
$cds.dwData = [UIntPtr]::Zero; $cds.cbData = 64; $cds.lpData = $mem
$r = [W]::SendMessage($host_hwnd, 0x4A, [IntPtr]0x1234, [ref]$cds)
$p = [W]::SHLockShared($h, $host_pid)
$out = New-Object uint32[] 10
if ($p -ne [IntPtr]::Zero) {
  $b = New-Object byte[] 40
  [Runtime.InteropServices.Marshal]::Copy($p, $b, 0, 40)
  [Buffer]::BlockCopy($b, 0, $out, 0, 40)
  [void][W]::SHUnlockShared($p)
}
[void][W]::SHFreeShared($h, $host_pid)
"reply=$($r.ToInt64()) handle=0x$($h.ToString('x')) words=" + (($out | ForEach-Object { $_ }) -join ',')
"##;
    if own_elevated() {
        eprintln!("skipped: this test process is elevated");
        return;
    }
    let _one = one_host();
    let mut host = spawn(1, isolated("crossproc")).expect("a thread");
    let ours = window_of(&host);
    rects::publish_place("host-test-pos", top_bar());
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("DBB_T_HWND", (ours.0 as usize).to_string())
        .env("DBB_T_PID", std::process::id().to_string())
        .output()
        .expect("powershell");
    rects::forget("host-test-pos");
    host.close();
    assert!(host.wait(Duration::from_secs(5)), "the thread ended");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    eprintln!("powershell: {text}{}", String::from_utf8_lossy(&out.stderr));
    // reply TRUE; the block: size, hWnd 0, callback 0, edge top, rc = the strip, lParam 0.
    assert!(text.contains("reply=1 "), "{text}");
    assert!(text.contains("words=40,0,0,1,0,0,2560,37,0,0"), "{text}");
}
