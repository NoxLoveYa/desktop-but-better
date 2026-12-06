//! Event log: UIA handlers (selection, Name changes, focus, structure) and out-of-context WinEvents, all filtered to
//! one browser. Handlers only read cached values and push a line; names are never stored, only lengths and
//! equality with the selected item.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use windows::{
    core::{implement, Ref, Result},
    Win32::{
        Foundation::HWND,
        System::Com::SAFEARRAY,
        UI::Accessibility::*,
        UI::WindowsAndMessaging::{
            DispatchMessageW, GetMessageW, PostThreadMessageW, TranslateMessage, MSG,
            WINEVENT_OUTOFCONTEXT, WM_QUIT,
        },
    },
};

use crate::uia::{cached_name, ctl_name, disown, Ctx};
use crate::win::window_title;

pub struct Ev {
    pub t_ms: f64,
    pub phase: usize,
    pub src: &'static str,
    pub info: String,
}

pub struct Log {
    start: Instant,
    pub phase: AtomicUsize,
    pub evs: Mutex<Vec<Ev>>,
    pub selected: Mutex<String>,
    pub target_pid: u32,
    pub callbacks: AtomicU64,
}

impl Log {
    pub fn new(target_pid: u32) -> Arc<Self> {
        Arc::new(Log {
            start: Instant::now(),
            phase: AtomicUsize::new(0),
            evs: Mutex::new(Vec::new()),
            selected: Mutex::new(String::new()),
            target_pid,
            callbacks: AtomicU64::new(0),
        })
    }

    pub fn push(&self, src: &'static str, info: String) {
        self.callbacks.fetch_add(1, Ordering::Relaxed);
        let ev = Ev {
            t_ms: self.start.elapsed().as_secs_f64() * 1000.0,
            phase: self.phase.load(Ordering::Relaxed),
            src,
            info,
        };
        self.evs.lock().unwrap().push(ev);
    }
}

/// `Type[class] selected=.. name_len=.. same_as_selected=..`: no name text.
fn describe(log: &Log, e: Option<&IUIAutomationElement>) -> String {
    let Some(e) = e else {
        return "no sender".into();
    };
    // SAFETY: cached reads.
    let (ty, class) = unsafe {
        (
            e.CachedControlType().map(ctl_name).unwrap_or_default(),
            e.CachedClassName()
                .map(|b| b.to_string())
                .unwrap_or_default(),
        )
    };
    let name = cached_name(e);
    let same = !name.is_empty() && name == *log.selected.lock().unwrap();
    format!(
        "{ty}[{class}] name_len={} same_as_selected={same}",
        name.chars().count()
    )
}

#[implement(IUIAutomationEventHandler)]
struct Sel(Arc<Log>);

impl IUIAutomationEventHandler_Impl for Sel_Impl {
    fn HandleAutomationEvent(
        &self,
        sender: Ref<'_, IUIAutomationElement>,
        _id: UIA_EVENT_ID,
    ) -> Result<()> {
        self.0
            .push("uia-selected", describe(&self.0, sender.as_ref()));
        Ok(())
    }
}

#[implement(IUIAutomationPropertyChangedEventHandler)]
struct Prop(Arc<Log>);

impl IUIAutomationPropertyChangedEventHandler_Impl for Prop_Impl {
    fn HandlePropertyChangedEvent(
        &self,
        sender: Ref<'_, IUIAutomationElement>,
        _id: UIA_PROPERTY_ID,
        new: &windows::Win32::System::Variant::VARIANT,
    ) -> Result<()> {
        // The binding's shim frees `new` after this returns; UIA frees it too. See `uia::disown`.
        disown(new);
        self.0.push("uia-name", describe(&self.0, sender.as_ref()));
        // The document's Name is the active tab's title: follow it, so `same_as_selected` means "same as the title
        // before this change".
        if let Some(e) = sender.as_ref() {
            // SAFETY: cached read.
            if unsafe { e.CachedControlType() } == Ok(UIA_DocumentControlTypeId) {
                *self.0.selected.lock().unwrap() = cached_name(e);
            }
        }
        Ok(())
    }
}

#[implement(IUIAutomationFocusChangedEventHandler)]
struct Focus(Arc<Log>);

impl IUIAutomationFocusChangedEventHandler_Impl for Focus_Impl {
    fn HandleFocusChangedEvent(&self, sender: Ref<'_, IUIAutomationElement>) -> Result<()> {
        // SAFETY: cached read.
        let pid = sender
            .as_ref()
            .and_then(|e| unsafe { e.CachedProcessId().ok() })
            .unwrap_or(0);
        if self.0.target_pid == 0 || pid as u32 == self.0.target_pid {
            self.0.push("uia-focus", describe(&self.0, sender.as_ref()));
        } else {
            self.0.callbacks.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }
}

#[implement(IUIAutomationStructureChangedEventHandler)]
struct Structure(Arc<Log>);

impl IUIAutomationStructureChangedEventHandler_Impl for Structure_Impl {
    fn HandleStructureChangedEvent(
        &self,
        sender: Ref<'_, IUIAutomationElement>,
        kind: StructureChangeType,
        _runtime_id: *const SAFEARRAY,
    ) -> Result<()> {
        self.0.push(
            "uia-structure",
            format!("kind={} {}", kind.0, describe(&self.0, sender.as_ref())),
        );
        Ok(())
    }
}

/// Subscribe to the UIA events listed in `which` ("sel", "name", "focus", "struct") on `root`'s subtree.
pub fn subscribe(
    ctx: &Ctx,
    root: &IUIAutomationElement,
    log: &Arc<Log>,
    which: &[&str],
) -> Result<()> {
    // SAFETY: COM registrations; the handlers live as long as the registration (`RemoveAllEventHandlers`).
    unsafe {
        if which.contains(&"sel") {
            let h: IUIAutomationEventHandler = Sel(log.clone()).into();
            ctx.auto.AddAutomationEventHandler(
                UIA_SelectionItem_ElementSelectedEventId,
                root,
                TreeScope_Subtree,
                &ctx.snap,
                &h,
            )?;
        }
        if which.contains(&"name") {
            let h: IUIAutomationPropertyChangedEventHandler = Prop(log.clone()).into();
            ctx.auto.AddPropertyChangedEventHandlerNativeArray(
                root,
                TreeScope_Subtree,
                &ctx.snap,
                &h,
                &[UIA_NamePropertyId],
            )?;
        }
        if which.contains(&"struct") {
            let h: IUIAutomationStructureChangedEventHandler = Structure(log.clone()).into();
            ctx.auto
                .AddStructureChangedEventHandler(root, TreeScope_Subtree, &ctx.snap, &h)?;
        }
        if which.contains(&"focus") {
            let h: IUIAutomationFocusChangedEventHandler = Focus(log.clone()).into();
            ctx.auto.AddFocusChangedEventHandler(&ctx.snap, &h)?;
        }
    }
    Ok(())
}

static WLOG: OnceLock<(Arc<Log>, isize)> = OnceLock::new();

const EVENT_OBJECT_SELECTION: u32 = 0x8006;
const EVENT_OBJECT_NAMECHANGE: u32 = 0x800C;

unsafe extern "system" fn win_proc(
    _h: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _t: u32,
    _ms: u32,
) {
    let Some((log, top)) = WLOG.get() else { return };
    let src = match (event, id_object) {
        (EVENT_OBJECT_NAMECHANGE, 0) if hwnd.0 as isize == *top => "we-name-window",
        (EVENT_OBJECT_NAMECHANGE, 0) => "we-name-otherwindow",
        (EVENT_OBJECT_NAMECHANGE, _) => "we-name-object",
        (EVENT_OBJECT_SELECTION, _) => "we-selection",
        _ => "we-other",
    };
    let info = if src == "we-name-window" {
        format!("title_len={}", window_title(hwnd).chars().count())
    } else {
        format!("id_object={id_object} id_child={id_child}")
    };
    log.push(src, info);
}

/// Hook thread: NAMECHANGE and SELECTION from every thread of `pid`, out of context, with its own message loop.
/// Returns the thread id to stop it with [`stop_winevents`].
pub fn start_winevents(log: Arc<Log>, top: HWND, pid: u32) -> std::thread::JoinHandle<()> {
    let _ = WLOG.set((log, top.0 as isize));
    std::thread::spawn(move || {
        // SAFETY: hooks are made and removed on this thread, which pumps messages in between.
        unsafe {
            let hooks: Vec<_> = [EVENT_OBJECT_SELECTION, EVENT_OBJECT_NAMECHANGE]
                .into_iter()
                .map(|e| SetWinEventHook(e, e, None, Some(win_proc), pid, 0, WINEVENT_OUTOFCONTEXT))
                .collect();
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            for h in hooks {
                let _ = UnhookWinEvent(h);
            }
        }
    })
}

pub fn stop_winevents(t: std::thread::JoinHandle<()>) {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::System::Threading::GetThreadId;
    // SAFETY: the handle belongs to the live thread; WM_QUIT ends its loop.
    unsafe {
        let id = GetThreadId(windows::Win32::Foundation::HANDLE(t.as_raw_handle()));
        let _ = PostThreadMessageW(id, WM_QUIT, Default::default(), Default::default());
    }
    let _ = t.join();
}
