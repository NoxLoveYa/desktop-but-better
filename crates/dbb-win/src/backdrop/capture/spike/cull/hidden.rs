//! Measurement (ignored tests): whether a window that repaints keeps the mirror busy when its thumbnail is registered but
//! not visible (`DWM_THUMBNAIL_PROPERTIES::fVisible = false`), as against not registered at all.
//!
//! The scene is the first test's: `A` repaints every 16 ms under the opaque `B` and `C` that cover the region together. The
//! mirror frames a second are counted with `A` registered and visible (no cull), not registered, registered hidden and
//! registered with no property set. A hidden thumbnail that costs no frames lets the tracker keep every culled window
//! registered and uncover one by setting `fVisible`, not by registering it again (what `ThumbSet` does with
//! `WinEntry::culled`).
//!
//! * `a_hidden_thumbnail_of_a_repainting_window`: `A` is a GDI window.
//! * `a_hidden_thumbnail_of_a_flip_model_window`: `A` presents a flip-model swap chain (wgpu on DX12) continuously, as a
//!   game or a browser does; also with ten hidden thumbnails of it. (`dwm.exe` cannot be opened for its CPU time from a
//!   normal process: `OpenProcess` is denied, so no DWM CPU is measured.)
//!
//! `cargo test -p dbb-win --lib capture::spike::cull::hidden -- --ignored --nocapture --test-threads 1`

use std::{
    num::NonZeroIsize,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::JoinHandle,
};

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, Win32WindowHandle, WindowHandle, WindowsDisplayHandle,
};
use windows::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{
        DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
        DWM_THUMBNAIL_PROPERTIES,
    },
    UI::WindowsAndMessaging::DestroyWindow,
};

use super::{per_monitor_aware, pump, window, Mirror, Spec};
use crate::{
    backdrop::{
        geometry::Region,
        thumbs::{Posing, ThumbSet},
        windows_set::{window_rect, WinEntry},
    },
    monitor::secondary_monitor,
    surface::opaque_surface,
};

/// How `A` is registered.
#[derive(Clone, Copy, Debug)]
enum Registered {
    /// Not at all.
    No,
    /// Registered and shown over the whole region (no cull).
    Visible,
    /// Registered with `fVisible = false`.
    Hidden,
    /// Registered ten times with `fVisible = false`.
    Hidden10,
    /// Registered and left as DWM makes it, no property set.
    Untouched,
}

impl Registered {
    /// How many hidden or untouched registrations of `A` there are, and whether they are hidden.
    fn by_hand(self) -> (usize, bool) {
        match self {
            Registered::No | Registered::Visible => (0, false),
            Registered::Hidden => (1, true),
            Registered::Hidden10 => (10, true),
            Registered::Untouched => (1, false),
        }
    }
}

fn entry(h: HWND) -> WinEntry {
    WinEntry {
        hwnd: h.0 as isize,
        rect: window_rect(h.0 as isize).expect("rect"),
        culled: false,
    }
}

/// Registers `a` on `dest` by hand, hidden when `hide`.
fn register_by_hand(dest: HWND, a: HWND, hide: bool) -> isize {
    // SAFETY: two live windows of ours; the caller unregisters the handle.
    let handle = unsafe { DwmRegisterThumbnail(dest, a) }.expect("register A");
    if hide {
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: 0x8,
            fVisible: false.into(),
            ..Default::default()
        };
        // SAFETY: a live thumbnail of ours and a valid description.
        unsafe { DwmUpdateThumbnailProperties(handle, &props) }.expect("hide A");
    }
    handle
}

/// The mirror frames a second over 4 s with `A` registered as `how`, `B` and `C` always shown.
fn frames_per_s(mirror: &Mirror, region: Region, [a, b, c]: [HWND; 3], how: Registered) -> f64 {
    let dest = mirror.dest;
    let mut set = ThumbSet::new(dest.0 as isize, region, true);
    let (count, hide) = how.by_hand();
    let raw: Vec<isize> = (0..count)
        .map(|_| register_by_hand(dest, a, hide))
        .collect();
    let mut shown = vec![entry(b), entry(c)];
    if matches!(how, Registered::Visible) {
        shown.insert(0, entry(a));
    }
    set.apply(&shown, &Posing::none());
    pump(500);
    *mirror.frames.lock().unwrap() = 0;
    pump(4000);
    let frames = *mirror.frames.lock().unwrap();
    drop(set);
    for handle in raw {
        // SAFETY: registered above, unregistered once.
        let _ = unsafe { DwmUnregisterThumbnail(handle) };
    }
    pump(200);
    frames as f64 / 4.0
}

/// `A` at 700 x 400, `B` and `C` over the region together, and the region, on the monitor at `(x, y)`.
fn scene(x: i32, y: i32, a_repaints: bool) -> ([HWND; 3], Region) {
    let popup = |dx, dy, w, h, colour, animated| {
        window(Spec {
            x: x + dx,
            y: y + dy,
            w,
            h,
            colour,
            animated,
            framed: false,
        })
    };
    let a = popup(50, 150, 700, 400, 0x30_8040, a_repaints);
    let b = popup(100, 200, 300, 300, 0x20_20C0, false);
    let c = popup(380, 200, 300, 300, 0xC0_4020, false);
    let region = Region {
        x: x + 300,
        y: y + 300,
        w: 200,
        h: 100,
    };
    ([a, b, c], region)
}

fn report(how: Registered, source: &str, frames_per_s: f64) {
    println!(
        "[cull] A {how:<10?}: {frames_per_s:.1} mirror frames/s while {source} repaints under B and C"
    );
}

fn destroy(windows: [HWND; 3]) {
    // SAFETY: our own windows, destroyed on the thread that made them.
    unsafe {
        for h in windows {
            let _ = DestroyWindow(h);
        }
    }
}

#[test]
#[ignore = "opens windows on the secondary monitor and captures a mirror; run by hand"]
fn a_hidden_thumbnail_of_a_repainting_window() {
    per_monitor_aware();
    let Some(mon) = secondary_monitor() else {
        println!("[cull] no secondary monitor: nothing measured");
        return;
    };
    let (windows, region) = scene(mon.x, mon.y, true);
    let mirror = Mirror::start(region);
    for how in [
        Registered::Visible,
        Registered::No,
        Registered::Hidden,
        Registered::Untouched,
        Registered::No,
        Registered::Hidden,
    ] {
        report(how, "A", frames_per_s(&mirror, region, windows, how));
    }
    drop(mirror);
    destroy(windows);
}

/// A window handle for wgpu.
struct Raw(isize);

impl HasWindowHandle for Raw {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let hwnd = NonZeroIsize::new(self.0).ok_or(HandleError::Unavailable)?;
        // SAFETY: the window outlives the surface in this test.
        Ok(unsafe {
            WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(hwnd)))
        })
    }
}

impl HasDisplayHandle for Raw {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        // SAFETY: the Windows display handle carries nothing.
        Ok(unsafe {
            DisplayHandle::borrow_raw(RawDisplayHandle::Windows(WindowsDisplayHandle::new()))
        })
    }
}

/// A window that presents a flip-model swap chain (wgpu's DX12 surface of a window) without pause, vsynced, from its own
/// thread, until dropped.
struct Presenter {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Presenter {
    fn start(window: HWND, size: [u32; 2]) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let hwnd = window.0 as isize;
        let thread = std::thread::spawn(move || {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends: wgpu::Backends::DX12,
                ..wgpu::InstanceDescriptor::new_without_display_handle()
            });
            let adapter =
                pollster::block_on(instance.request_adapter(&Default::default())).expect("adapter");
            let (device, queue) =
                pollster::block_on(adapter.request_device(&Default::default())).expect("device");
            let (surface, _) =
                opaque_surface(&instance, &adapter, &device, Raw(hwnd), size).expect("surface");
            let mut n = 0u32;
            while !flag.load(Ordering::SeqCst) {
                match surface.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(frame)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                        n = n.wrapping_add(1);
                        let view = frame
                            .texture
                            .create_view(&wgpu::TextureViewDescriptor::default());
                        let mut encoder = device
                            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("flip spike"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: &view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color {
                                        r: f64::from(n % 256) / 255.0,
                                        g: 0.5,
                                        b: 0.25,
                                        a: 1.0,
                                    }),
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            depth_stencil_attachment: None,
                            timestamp_writes: None,
                            occlusion_query_set: None,
                            multiview_mask: None,
                        }));
                        queue.submit([encoder.finish()]);
                        queue.present(frame);
                    }
                    wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                        surface.reconfigure(&device)
                    }
                    _ => {}
                }
            }
        });
        Self {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Presenter {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[test]
#[ignore = "opens windows on the secondary monitor and captures a mirror; run by hand"]
fn a_hidden_thumbnail_of_a_flip_model_window() {
    per_monitor_aware();
    let Some(mon) = secondary_monitor() else {
        println!("[cull] no secondary monitor: nothing measured");
        return;
    };
    let (windows, region) = scene(mon.x, mon.y, false);
    let presenter = Presenter::start(windows[0], [700, 400]);
    pump(1000);
    let mirror = Mirror::start(region);
    for how in [
        Registered::Visible,
        Registered::No,
        Registered::Hidden,
        Registered::Hidden10,
        Registered::Untouched,
        Registered::No,
        Registered::Hidden,
        Registered::Hidden10,
    ] {
        report(
            how,
            "flip-model A",
            frames_per_s(&mirror, region, windows, how),
        );
    }
    drop(mirror);
    drop(presenter);
    destroy(windows);
}
