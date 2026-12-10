//! The drop target of a dock window (`docs/dock-extras.md` 2.2): answers from the [`DropZones`] snapshot and reports
//! through a callback that only posts.

use std::cell::Cell;

use windows::{
    core::implement,
    Win32::{
        Foundation::{HWND, POINTL},
        System::{
            Com::IDataObject,
            Ole::{
                IDropTarget, IDropTarget_Impl, RegisterDragDrop, RevokeDragDrop, DROPEFFECT,
                DROPEFFECT_NONE,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
    },
};

use super::{
    data, drop_kind, effect_for, DropEffect, DropEvent, DropZones, Notify, SharedZones, ZoneKind,
};

/// A registered drop target; dropping it revokes the registration. Not `Send`: revoke on the thread that registered.
pub struct DropReg {
    hwnd: HWND,
}

impl Drop for DropReg {
    fn drop(&mut self) {
        // SAFETY: the window was registered by `register_drop`; a window destroyed before us already lost it, and the
        // error is then only a code.
        let _ = unsafe { RevokeDragDrop(self.hwnd) };
    }
}

/// Registers one drop target on `hwnd`. The thread must be OLE-initialised (`OleInitialize`) and run a message loop.
/// `notify` posts; it never touches app state.
pub fn register_drop(hwnd: HWND, zones: SharedZones, notify: Notify) -> Result<DropReg, String> {
    let target: IDropTarget = Target {
        zones,
        notify,
        files: Cell::new(false),
        last: Cell::new(None),
    }
    .into();
    // SAFETY: `hwnd` is a window of this thread; OLE keeps its own reference to the target until the revoke.
    unsafe { RegisterDragDrop(hwnd, &target) }
        .map_err(|e| format!("RegisterDragDrop failed: {e}"))?;
    Ok(DropReg { hwnd })
}

#[implement(IDropTarget)]
struct Target {
    zones: SharedZones,
    notify: Notify,
    /// The data of the current drag holds file system items (read once, at `DragEnter`).
    files: Cell<bool>,
    /// The zone last reported, so `Over` goes out only on a change.
    last: Cell<Option<ZoneKind>>,
}

impl Target {
    /// The zone and effect at a screen point; posts `Over` when the zone changed. Never panics when the dock rewrites
    /// the zones at the same moment: the borrow is tried, and a busy snapshot answers "nothing".
    fn answer(&self, pt: &POINTL, allowed: u32) -> DropEffect {
        let (kind, wanted) = match self.zones.try_borrow() {
            Ok(zones) => effect_for(&zones, (pt.x, pt.y), self.files.get()),
            Err(_) => effect_for(&DropZones::default(), (pt.x, pt.y), false),
        };
        if kind != self.last.replace(kind) {
            (self.notify)(DropEvent::Over {
                x: pt.x,
                y: pt.y,
                kind,
            });
        }
        wanted.fit(allowed)
    }
}

/// The effects the source allows, read from the in/out effect OLE passes.
fn allowed_of(pdweffect: *mut DROPEFFECT) -> u32 {
    // SAFETY: OLE passes a valid pointer to the effects the source allows; null is treated as "none allowed".
    unsafe { pdweffect.as_ref() }.map_or(0, |e| e.0)
}

fn set_effect(pdweffect: *mut DROPEFFECT, effect: DropEffect) {
    // SAFETY: as in `allowed_of`; the pointer is written only when it is not null.
    if let Some(slot) = unsafe { pdweffect.as_mut() } {
        *slot = DROPEFFECT(effect.raw());
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        pdataobj: windows::core::Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        self.files
            .set(pdataobj.as_ref().is_some_and(data::has_files));
        self.last.set(None);
        (self.notify)(DropEvent::Enter);
        let effect = self.answer(pt, allowed_of(pdweffect));
        set_effect(pdweffect, effect);
        Ok(())
    }

    fn DragOver(
        &self,
        _keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let effect = self.answer(pt, allowed_of(pdweffect));
        set_effect(pdweffect, effect);
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.files.set(false);
        self.last.set(None);
        (self.notify)(DropEvent::Leave);
        Ok(())
    }

    fn Drop(
        &self,
        pdataobj: windows::core::Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let allowed = allowed_of(pdweffect);
        let paths = pdataobj.as_ref().map(data::paths_of).unwrap_or_default();
        let kind = match self.zones.try_borrow() {
            Ok(zones) => drop_kind(&zones, (pt.x, pt.y), !paths.is_empty(), allowed),
            Err(_) => None,
        };
        if let Some(kind) = kind {
            (self.notify)(DropEvent::Drop { kind, paths });
        }
        // The source never deletes anything itself: the deletion is ours and goes to the bin.
        // SAFETY: as in `set_effect`.
        if let Some(slot) = unsafe { pdweffect.as_mut() } {
            *slot = DROPEFFECT_NONE;
        }
        // A drop ends the drag without a `DragLeave`: the autohide machine lets go here.
        self.files.set(false);
        self.last.set(None);
        (self.notify)(DropEvent::Leave);
        Ok(())
    }
}
