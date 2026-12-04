//! M1, the host backdrop: Windows.UI.Composition on the mirror window.
//!
//! The mirror is a plain Win32 window; this module gives it a Composition desktop window target
//! with one `SpriteVisual` filled by `Compositor.CreateHostBackdropBrush()` and no effect, and
//! sets `DWMWA_USE_HOSTBACKDROPBRUSH` on the window. DWM then fills the window with the
//! composed desktop behind it ("the app cannot read the pixel data back": the capture of the
//! window is what LB1 tests).
//!
//! Needs a `DispatcherQueue` on the calling thread (made here when the thread has none, and
//! kept alive as long as this value). Everything here runs on the UI thread.

use std::ffi::c_void;

use windows::{
    core::{Interface, BOOL},
    Win32::{
        Foundation::HWND,
        Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH},
        System::WinRT::{
            Composition::ICompositorDesktopInterop, CreateDispatcherQueueController,
            DispatcherQueueOptions, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT,
        },
    },
    System::{DispatcherQueue, DispatcherQueueController},
    UI::Composition::{Compositor, Desktop::DesktopWindowTarget, SpriteVisual},
};
use windows_numerics::Vector2;

use crate::source::PokeMode;

/// The Composition objects behind the mirror window. Dropping it tears them down.
pub struct HostBackdrop {
    /// `None` when the thread already had a dispatcher queue (winit's loop does not make one).
    _controller: Option<DispatcherQueueController>,
    _compositor: Compositor,
    target: DesktopWindowTarget,
    visual: SpriteVisual,
}

impl HostBackdrop {
    /// Attaches a host-backdrop sprite, as large as the window, to `hwnd`.
    pub fn attach(hwnd: isize, size: (u32, u32), poke: PokeMode) -> Result<Self, String> {
        let err = |what: &'static str| move |e: windows::core::Error| format!("{what}: {e}");
        let hwnd = HWND(hwnd as *mut c_void);

        let controller = match DispatcherQueue::GetForCurrentThread() {
            Ok(_) => None,
            Err(_) => {
                let options = DispatcherQueueOptions {
                    dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
                    threadType: DQTYPE_THREAD_CURRENT,
                    apartmentType: DQTAT_COM_NONE,
                };
                Some(
                    unsafe { CreateDispatcherQueueController(options) }
                        .map_err(err("CreateDispatcherQueueController"))?,
                )
            }
        };

        let on = BOOL::from(true);
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                &on as *const BOOL as *const c_void,
                std::mem::size_of::<BOOL>() as u32,
            )
        }
        .map_err(err("DWMWA_USE_HOSTBACKDROPBRUSH"))?;

        let compositor = Compositor::new().map_err(err("Compositor::new"))?;
        let interop: ICompositorDesktopInterop = compositor
            .cast()
            .map_err(err("cast to ICompositorDesktopInterop"))?;
        // `true`: the mirror is a topmost window (as the glass).
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, true) }
            .map_err(err("CreateDesktopWindowTarget"))?;
        let visual = compositor
            .CreateSpriteVisual()
            .map_err(err("CreateSpriteVisual"))?;
        visual
            .SetSize(Vector2 {
                X: size.0 as f32,
                Y: size.1 as f32,
            })
            .map_err(err("visual size"))?;
        // `LB_BRUSH` selects controls for the LB1 report, to tell "the capture cannot see
        // this window's Composition content" from "the capture cannot see the host backdrop":
        //  * `solid`: a plain opaque orange sprite instead of the host backdrop;
        //  * `orange-under-host`: an orange sprite with the host backdrop sprite on top. Where
        //    DWM paints the host backdrop (an opaque copy of the desktop behind) the orange is
        //    hidden; where it paints nothing, the orange shows. The screen and the capture
        //    can then be compared.
        let control = std::env::var("LB_BRUSH").unwrap_or_default();
        let orange = windows::UI::Color {
            A: 255,
            R: 255,
            G: 128,
            B: 0,
        };
        if control == "orange-under-host" {
            let root = compositor
                .CreateContainerVisual()
                .map_err(err("CreateContainerVisual"))?;
            let size = Vector2 {
                X: size.0 as f32,
                Y: size.1 as f32,
            };
            root.SetSize(size).map_err(err("root size"))?;
            let under = compositor
                .CreateSpriteVisual()
                .map_err(err("CreateSpriteVisual"))?;
            under.SetSize(size).map_err(err("under size"))?;
            under
                .SetBrush(
                    &compositor
                        .CreateColorBrushWithColor(orange)
                        .map_err(err("CreateColorBrushWithColor"))?,
                )
                .map_err(err("SetBrush"))?;
            visual.SetSize(size).map_err(err("visual size"))?;
            visual
                .SetBrush(
                    &compositor
                        .CreateHostBackdropBrush()
                        .map_err(err("CreateHostBackdropBrush"))?,
                )
                .map_err(err("SetBrush"))?;
            let children = root.Children().map_err(err("Children"))?;
            children.InsertAtTop(&under).map_err(err("InsertAtTop"))?;
            children.InsertAtTop(&visual).map_err(err("InsertAtTop"))?;
            target.SetRoot(&root).map_err(err("SetRoot"))?;
            println!("mirror brush: CONTROL orange sprite under the host backdrop sprite (LB_BRUSH=orange-under-host)");
            return Ok(Self {
                _controller: controller,
                _compositor: compositor,
                target,
                visual,
            });
        }
        if control == "solid" {
            let brush = compositor
                .CreateColorBrushWithColor(orange)
                .map_err(err("CreateColorBrushWithColor"))?;
            visual.SetBrush(&brush).map_err(err("SetBrush"))?;
            println!("mirror brush: CONTROL solid orange (LB_BRUSH=solid), not the host backdrop");
        } else {
            let brush = compositor
                .CreateHostBackdropBrush()
                .map_err(err("CreateHostBackdropBrush"))?;
            visual.SetBrush(&brush).map_err(err("SetBrush"))?;
            println!("mirror brush: host backdrop, no effect");
        }
        // `--poke` dirties the window on purpose through a 1x1 nearly transparent sprite in
        // its last pixel (off the monitor for a bar that spans it), to find out whether the
        // capture then delivers frames with a current host backdrop:
        //  * `once`: one change 400 ms after start;
        //  * `every`: a Composition animation that changes the sprite on every DWM frame.
        if poke != PokeMode::None {
            let root = compositor
                .CreateContainerVisual()
                .map_err(err("CreateContainerVisual"))?;
            root.SetSize(Vector2 {
                X: size.0 as f32,
                Y: size.1 as f32,
            })
            .map_err(err("root size"))?;
            let dot = compositor
                .CreateSpriteVisual()
                .map_err(err("CreateSpriteVisual"))?;
            dot.SetSize(Vector2 { X: 1.0, Y: 1.0 })
                .map_err(err("dot size"))?;
            dot.SetOffset(windows_numerics::Vector3 {
                X: size.0 as f32 - 1.0,
                Y: size.1 as f32 - 1.0,
                Z: 0.0,
            })
            .map_err(err("dot offset"))?;
            dot.SetBrush(
                &compositor
                    .CreateColorBrushWithColor(windows::UI::Color {
                        A: 255,
                        R: 0,
                        G: 0,
                        B: 0,
                    })
                    .map_err(err("dot brush"))?,
            )
            .map_err(err("dot SetBrush"))?;
            dot.SetOpacity(0.0).map_err(err("dot opacity"))?;
            let children = root.Children().map_err(err("Children"))?;
            children.InsertAtTop(&visual).map_err(err("InsertAtTop"))?;
            children.InsertAtTop(&dot).map_err(err("InsertAtTop"))?;
            target.SetRoot(&root).map_err(err("SetRoot"))?;
            if poke == PokeMode::Every {
                let animation = compositor
                    .CreateScalarKeyFrameAnimation()
                    .map_err(err("CreateScalarKeyFrameAnimation"))?;
                animation.InsertKeyFrame(0.0, 0.0).map_err(err("keyframe"))?;
                animation.InsertKeyFrame(1.0, 0.02).map_err(err("keyframe"))?;
                animation
                    .SetDuration(windows::Foundation::TimeSpan { Duration: 10_000_000 })
                    .map_err(err("duration"))?;
                animation
                    .SetIterationBehavior(windows::UI::Composition::AnimationIterationBehavior::Forever)
                    .map_err(err("iteration"))?;
                animation
                    .SetDirection(windows::UI::Composition::AnimationDirection::Alternate)
                    .map_err(err("direction"))?;
                dot.StartAnimation(windows::core::h!("Opacity"), &animation)
                    .map_err(err("StartAnimation"))?;
                println!("mirror poke: animation on a 1x1 pixel, one change per DWM frame (--poke every)");
            } else {
                let dot = dot.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(400));
                    let _ = dot.SetOpacity(0.02);
                });
                println!("mirror poke: one change after 400 ms (--poke once)");
            }
        } else {
            target.SetRoot(&visual).map_err(err("SetRoot"))?;
        }
        Ok(Self {
            _controller: controller,
            _compositor: compositor,
            target,
            visual,
        })
    }

    /// The window changed size: the sprite follows.
    pub fn resize(&self, size: (u32, u32)) {
        let _ = self.visual.SetSize(Vector2 {
            X: size.0 as f32,
            Y: size.1 as f32,
        });
    }
}

impl Drop for HostBackdrop {
    fn drop(&mut self) {
        let _ = self.target.SetRoot(None::<&windows::UI::Composition::Visual>);
    }
}
