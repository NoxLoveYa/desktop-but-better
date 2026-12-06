//! The model-to-scene contract on a headless device (no window, no desktop): what `Items::sync` puts into a real
//! `Scene`, that it draws once and then nothing, and what the overlay layer holds. Skipped when there is no DX12
//! adapter.

use super::*;
use crate::glass_window::content::QuadSpec;
use dbb_glass::{Alpha, Fill, RectF};
use std::sync::atomic::AtomicUsize;

/// A top bar window at 100 %: the 37 px strip plus the 4 px film.
const WINDOW: [u32; 2] = [1920, 41];

struct Rig {
    gpu: Gpu,
    scene: Scene,
    items: Items,
    content: Content,
    look: Look,
    window: [u32; 2],
    grow: Option<u32>,
}

fn rig() -> Option<Rig> {
    rig_sized(WINDOW, None)
}

/// A rig for a window of `window` px; with `grow` the canvas is the window grown by it on every side (refraction).
fn rig_sized(window: [u32; 2], grow: Option<u32>) -> Option<Rig> {
    let gpu = Gpu::new(wgpu::Backends::DX12).ok()?;
    let pipelines = LayerPipelines::new(&gpu.device, &gpu.queue);
    let g = grow.unwrap_or(0);
    let backdrop = gpu.target("test canvas", window[0] + 2 * g, window[1] + 2 * g);
    if grow.is_some() {
        // A refraction canvas holds the backdrop: mid grey, opaque.
        let grey = vec![128u8; ((window[0] + 2 * g) * (window[1] + 2 * g) * 4) as usize];
        gpu.queue.write_texture(
            backdrop.as_image_copy(),
            &grey,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some((window[0] + 2 * g) * 4),
                rows_per_image: Some(window[1] + 2 * g),
            },
            wgpu::Extent3d {
                width: window[0] + 2 * g,
                height: window[1] + 2 * g,
                depth_or_array_layers: 1,
            },
        );
    }
    let output = SceneOutput::Layer {
        origin: [g as i32; 2],
        size: window,
        clear: clear(),
    };
    let scene = Scene::new(&gpu, &pipelines, &backdrop, output);
    Some(Rig {
        gpu,
        scene,
        items: Items::default(),
        content: Content::default(),
        look: Look::default(),
        window,
        grow,
    })
}

fn rect(x: f32, w: f32) -> RectF {
    RectF {
        x,
        y: 5.0,
        w,
        h: 32.0,
    }
}

impl Rig {
    fn sync(&mut self) {
        let canvas = Canvas {
            window: self.window,
            grow: self.grow,
        };
        self.items.sync(
            &mut self.scene,
            &self.gpu,
            &self.content,
            &self.look,
            96,
            canvas,
        );
    }

    /// Syncs, prepares, and says whether a frame is owed.
    fn owed(&mut self) -> bool {
        self.sync();
        self.scene.prepare(&self.gpu).expect("prepare")
    }

    fn draw(&mut self) -> Vec<u8> {
        let target = self
            .gpu
            .target("test layer", self.window[0], self.window[1]);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.scene.encode_layer(&mut enc, &view, None);
        self.gpu.queue.submit([enc.finish()]);
        self.gpu.read_rgba8(&target)
    }

    fn alpha(px: &[u8], x: u32, y: u32) -> u8 {
        px[((y * WINDOW[0] + x) * 4 + 3) as usize]
    }
}

// The luma read: no waiting, every rectangle in one buffer.

/// A texture whose texel `(x, y)` is `[x, y, 7, 255]`.
fn gradient(gpu: &Gpu, w: u32, h: u32) -> wgpu::Texture {
    let texture = gpu.backdrop_texture("test backdrop", w, h, BACKDROP_FORMAT);
    let mut data = Vec::new();
    for y in 0..h {
        for x in 0..w {
            data.extend_from_slice(&[x as u8, y as u8, 7, 255]);
        }
    }
    gpu.queue.write_texture(
        texture.as_image_copy(),
        &data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 4),
            rows_per_image: Some(h),
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    texture
}

/// Looks (never waits) until the read is ready; the bound only keeps a broken driver from hanging the test.
fn collect(gpu: &Gpu, rb: Readback) -> Option<(Vec<Vec<u8>>, wgpu::Buffer)> {
    for _ in 0..200_000 {
        match look_at_read(gpu, &rb) {
            ReadLook::Waiting => std::thread::yield_now(),
            ReadLook::Ready => return finish_read(rb),
            ReadLook::Failed => return None,
        }
    }
    panic!("the read never finished");
}

#[test]
fn one_read_copies_every_rectangle_and_is_collected_without_waiting() {
    let Ok(gpu) = Gpu::new(wgpu::Backends::DX12) else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    let texture = gradient(&gpu, 80, 60);
    let mut spare = None;
    // Two rectangles of different widths (different padded rows) in one buffer.
    let rb = begin_read(
        &gpu,
        &texture,
        &[[2, 3, 5, 4], [10, 20, 40, 2]],
        &mut spare,
        7,
    )
    .expect("inside the texture");
    assert_eq!(rb.epoch, 7);
    let (pixels, buffer) = collect(&gpu, rb).expect("mapped");
    assert_eq!(pixels.len(), 2);
    assert_eq!(pixels[0].len(), 5 * 4 * 4);
    assert_eq!(
        &pixels[0][..4],
        &[2, 3, 7, 255],
        "the first texel of the first rectangle"
    );
    assert_eq!(
        &pixels[0][(5 + 4) * 4..][..4],
        &[6, 4, 7, 255],
        "row 1, column 4"
    );
    assert_eq!(pixels[1].len(), 40 * 2 * 4);
    assert_eq!(
        &pixels[1][..4],
        &[10, 20, 7, 255],
        "the second rectangle starts where its own rows do"
    );
    assert_eq!(
        &pixels[1][(40 + 39) * 4..][..4],
        &[49, 21, 7, 255],
        "its last texel"
    );

    // The buffer is used again by the next read of the same size or smaller, and not by a bigger one.
    let size = buffer.size();
    spare = Some(buffer);
    let again = begin_read(&gpu, &texture, &[[0, 0, 3, 3]], &mut spare, 8).expect("inside");
    assert!(
        spare.is_none() && again.buffer.size() == size,
        "the spare buffer was reused"
    );
    let (_, buffer) = collect(&gpu, again).expect("mapped");
    spare = Some(buffer);
    let bigger = begin_read(&gpu, &texture, &[[0, 0, 80, 60]], &mut spare, 9).expect("inside");
    assert!(
        bigger.buffer.size() > size,
        "a bigger read makes a bigger buffer"
    );
}

#[test]
fn a_read_outside_the_texture_or_without_rectangles_starts_nothing() {
    let Ok(gpu) = Gpu::new(wgpu::Backends::DX12) else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    let texture = gradient(&gpu, 80, 60);
    let mut spare = None;
    assert!(begin_read(&gpu, &texture, &[], &mut spare, 0).is_none());
    for bad in [[-1, 0, 5, 5], [0, 0, 0, 5], [76, 0, 5, 5], [0, 58, 5, 5]] {
        assert!(
            begin_read(&gpu, &texture, &[[0, 0, 5, 5], bad], &mut spare, 0).is_none(),
            "{bad:?}"
        );
    }
}

// The warm-up slot, on local slots holding a number instead of a device.

fn running() -> Mutex<Warm<u32>> {
    Mutex::new(Warm::Running)
}

#[test]
fn a_running_warm_up_makes_windows_wait_and_a_result_ends_the_wait() {
    let slot = running();
    assert!(is_running(&slot), "windows wait while the worker runs");
    assert_eq!(take(&slot), None);
    assert!(
        is_running(&slot),
        "taking from a running warm-up leaves it running"
    );

    assert!(store(&slot, Ok(7)));
    assert!(!is_running(&slot), "a finished warm-up ends the wait");
    assert_eq!(take(&slot), Some(7));
    assert!(
        matches!(*slot.lock().unwrap(), Warm::Idle),
        "the result is handed over once"
    );
    assert_eq!(take(&slot), None);
}

#[test]
fn a_failed_warm_up_is_retried_once_then_fails_and_never_hands_over_a_device() {
    let slot = running();
    let retries = AtomicU8::new(1);
    assert_eq!(
        failure(&slot, &retries),
        WarmFailure::None,
        "running: nothing failed"
    );
    assert!(store(&slot, Err("no adapter".into())));
    assert!(!is_running(&slot), "failed or not, the wait is over");
    assert!(
        has_failed(&slot),
        "windows do not build a device of their own meanwhile"
    );
    assert_eq!(take(&slot), None, "no device handed over");
    assert!(has_failed(&slot), "take leaves the failure for the app");

    assert_eq!(failure(&slot, &retries), WarmFailure::Retried);
    assert!(is_running(&slot), "the worker runs again: windows wait");
    assert_eq!(
        failure(&slot, &retries),
        WarmFailure::None,
        "one retry per failure"
    );

    assert!(store(&slot, Err("no adapter".into())));
    assert_eq!(
        failure(&slot, &retries),
        WarmFailure::Failed,
        "the second failure ends the UI"
    );
    assert!(has_failed(&slot) && !is_running(&slot));
    assert_eq!(
        failure(&slot, &retries),
        WarmFailure::Failed,
        "and stays failed"
    );
    assert_eq!(take(&slot), None);
}

#[test]
fn a_retried_warm_up_that_succeeds_hands_over_its_device() {
    let slot = running();
    let retries = AtomicU8::new(1);
    assert!(store(&slot, Err("driver".into())));
    assert_eq!(failure(&slot, &retries), WarmFailure::Retried);
    assert!(store(&slot, Ok(4)));
    assert!(!has_failed(&slot));
    assert_eq!(take(&slot), Some(4));
}

#[test]
fn the_deadlines_start_over_when_the_machine_sleeps_or_wakes_during_a_warm_up() {
    assert_eq!(warm_restart(true), Some(WARM_SLOW_MS));
    assert_eq!(
        warm_restart(false),
        None,
        "nothing to restart once it ended"
    );
}

#[test]
fn a_slow_warm_up_is_waited_for_then_stuck_ends_the_ui_and_a_finished_one_is_left_alone() {
    // The first deadline of a start with a cold driver cache: log it, keep waiting for the rest of the 60 s.
    assert_eq!(
        warm_step(true, false),
        WarmStep::Slow {
            rearm_ms: WARM_FATAL_MS - WARM_SLOW_MS
        }
    );
    // The second: stuck. Never "build the device on the UI thread": the only ways out are the result or the exit.
    assert_eq!(warm_step(true, true), WarmStep::Fatal);
    // Finished at any point (even right before the timer fired): nothing happens.
    assert_eq!(warm_step(false, false), WarmStep::Over);
    assert_eq!(warm_step(false, true), WarmStep::Over);
}

#[test]
fn a_slow_result_is_still_taken_after_the_slow_deadline() {
    // 17.5 s on the worker: the wait is not abandoned at the first deadline, so the device is used.
    let slot = running();
    assert!(is_running(&slot), "still waiting after the slow deadline");
    assert!(store(&slot, Ok(7)));
    assert!(!is_running(&slot));
    assert_eq!(take(&slot), Some(7));
}

#[test]
fn an_abandoned_warm_up_ends_the_wait_and_drops_a_late_result() {
    let slot = running();
    assert!(abandon(&slot), "it was still running");
    assert!(
        !is_running(&slot),
        "windows stop waiting and take the synchronous path"
    );
    assert!(
        !store(&slot, Ok(1)),
        "a worker finishing late has nowhere to put its device"
    );
    assert!(matches!(*slot.lock().unwrap(), Warm::Abandoned));
    assert_eq!(take(&slot), None);
    assert!(
        matches!(*slot.lock().unwrap(), Warm::Abandoned),
        "taking does not undo the abandonment"
    );
    assert!(!abandon(&slot), "nothing left to abandon");
}

#[test]
fn abandoning_after_the_result_arrived_keeps_the_result() {
    let slot = running();
    assert!(store(&slot, Ok(3)));
    assert!(!abandon(&slot));
    assert_eq!(take(&slot), Some(3));
}

static NOTIFIED: AtomicUsize = AtomicUsize::new(0);
fn notify() {
    NOTIFIED.fetch_add(1, Ordering::SeqCst);
}

#[test]
fn the_finisher_stores_the_result_and_tells_the_ui_once() {
    let slot = running();
    let before = NOTIFIED.load(Ordering::SeqCst);
    Finisher::new(&slot, notify).finish(Ok(5));
    assert_eq!(
        NOTIFIED.load(Ordering::SeqCst),
        before + 1,
        "finish notifies once, its drop does not"
    );
    assert_eq!(take(&slot), Some(5));
}

#[test]
fn a_worker_that_panics_leaves_an_error_not_a_running_slot() {
    let slot = running();
    let before = NOTIFIED.load(Ordering::SeqCst);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _finisher = Finisher::new(&slot, notify);
        panic!("driver crash");
    }));
    assert!(caught.is_err());
    assert!(!is_running(&slot), "the wait is over");
    assert!(matches!(&*slot.lock().unwrap(), Warm::Ready(Err(e)) if e == "panicked"));
    assert_eq!(
        NOTIFIED.load(Ordering::SeqCst),
        before + 1,
        "and the UI was told"
    );
    assert_eq!(take(&slot), None);
    assert!(has_failed(&slot), "a panic is a failed warm-up");
}

#[test]
fn a_worker_finishing_after_the_deadline_leaves_the_slot_abandoned() {
    let slot = running();
    assert!(abandon(&slot));
    Finisher::new(&slot, notify).finish(Ok(9));
    assert!(matches!(*slot.lock().unwrap(), Warm::Abandoned));
    assert_eq!(take(&slot), None);

    // A panic after the deadline does not bring the slot back to life either.
    let slot = running();
    assert!(abandon(&slot));
    drop(Finisher::new(&slot, notify));
    assert!(matches!(*slot.lock().unwrap(), Warm::Abandoned));
}

#[test]
fn a_display_change_flags_the_device_lost_only_for_another_known_adapter_not_tried_before() {
    let lost = Arc::new(AtomicBool::new(false));
    let mut active = Active {
        luid: Some(1),
        lost: lost.clone(),
        tried: None,
    };
    assert!(
        !active.on_pick(Some(1)),
        "the monitors are on the device's adapter"
    );
    assert!(
        !active.on_pick(None),
        "nothing drives the monitors: keep the device"
    );
    assert!(!lost.load(Ordering::Acquire));
    assert!(
        active.on_pick(Some(2)),
        "the monitors moved to another card"
    );
    assert!(
        lost.load(Ordering::Acquire),
        "the windows build a new device"
    );
    // The rebuilt device (tracked again with what was tried) is still on adapter 1: wgpu cannot use adapter 2.
    let lost = Arc::new(AtomicBool::new(false));
    let mut again = Active {
        luid: Some(1),
        lost: lost.clone(),
        tried: active.tried,
    };
    assert!(!again.on_pick(Some(2)), "the same pick is not tried twice");
    assert!(again.on_pick(Some(3)), "a different pick is");
    assert!(lost.load(Ordering::Acquire));
    // A device whose adapter is unknown is never replaced.
    let mut unknown = Active {
        luid: None,
        lost: Arc::new(AtomicBool::new(false)),
        tried: None,
    };
    assert!(!unknown.on_pick(Some(2)));
}

#[test]
fn an_uncaptured_error_is_logged_once_per_distinct_message() {
    let seen = ErrorsOnce::default();
    assert!(seen.first_time("a"));
    assert!(!seen.first_time("a"));
    assert!(seen.first_time("b"));
    assert!(!seen.first_time("b"));
    assert!(!seen.first_time("a"));
}

#[test]
fn two_islands_draw_in_one_pass_and_an_unchanged_model_draws_nothing() {
    let Some(mut rig) = rig() else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    rig.content.set_piece(0, rect(6.0, 220.0), 16.0);
    rig.content.set_piece(1, rect(870.0, 180.0), 16.0);
    assert!(rig.owed(), "the first frame is owed");
    let stats = rig.scene.stats();
    assert_eq!(
        (stats.passes, stats.dependent_glass, stats.textures_created),
        (1, 0, 0),
        "overlay: one pass, no blur"
    );

    let px = rig.draw();
    assert!(
        Rig::alpha(&px, 116, 5) > 0,
        "the hairline on the top row of the left island"
    );
    assert_eq!(
        &px[((20 * WINDOW[0] + 116) * 4) as usize..][..4],
        &[0, 0, 0, 0],
        "the body is DWM's: nothing drawn inside"
    );
    assert!(Rig::alpha(&px, 116, 37) > 0, "the film under the island");
    assert_eq!(Rig::alpha(&px, 400, 20), 0, "nothing between the islands");

    // The same model again: no frame. This is the "0 presents while idle" of the milestone.
    assert!(!rig.owed());
    assert!(!rig.owed());
    // One pixel wider: a frame, rewritten in place (no texture made).
    rig.content.set_piece(0, rect(6.0, 221.0), 16.0);
    assert!(rig.owed());
    assert_eq!(rig.scene.stats().textures_created, 0);
    assert!(!rig.owed());
}

#[test]
fn a_piece_without_room_has_no_overlay_and_is_not_an_error() {
    let Some(mut rig) = rig() else { return };
    // Flush with the window edge: the draw rect would leave the canvas, which the scene refuses.
    rig.content.set_piece(
        0,
        RectF {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 41.0,
        },
        16.0,
    );
    rig.content.set_piece(1, rect(300.0, 100.0), 16.0);
    assert!(rig.owed());
    assert_eq!(rig.items.glass[0], None);
    assert!(rig.items.glass[1].is_some());
    // Back inside: the overlay appears.
    rig.content.set_piece(0, rect(6.0, 100.0), 16.0);
    assert!(rig.owed());
    assert!(rig.items.glass[0].is_some());
}

#[test]
fn a_flat_piece_draws_no_edge_even_flush_with_the_window_and_a_plate_beside_it_still_does() {
    let Some(mut rig) = rig() else { return };
    // The top bar's strip: the whole window, square. Its sprite is the glass; the overlay has nothing to add.
    let whole = RectF {
        x: 0.0,
        y: 0.0,
        w: WINDOW[0] as f32,
        h: WINDOW[1] as f32,
    };
    rig.content.set_piece(0, whole, 0.0);
    assert!(rig.content.set_piece_flat(0, true));
    // A plate inside it is normal glass.
    rig.content.set_piece(
        1,
        RectF {
            x: 100.0,
            y: 6.0,
            w: 120.0,
            h: 28.0,
        },
        14.0,
    );
    assert!(rig.owed());
    assert_eq!(rig.items.glass[0], None, "no overlay for a flat piece");
    assert!(rig.items.glass[1].is_some(), "the plate keeps its rim");
    let px = rig.draw();
    for (x, y) in [
        (0, 0),
        (WINDOW[0] - 1, 0),
        (0, WINDOW[1] - 1),
        (WINDOW[0] - 1, WINDOW[1] - 1),
        (500, 0),
        (500, WINDOW[1] - 1),
    ] {
        assert_eq!(
            Rig::alpha(&px, x, y),
            0,
            "nothing at the edge of the strip, ({x}, {y})"
        );
    }
    assert!(Rig::alpha(&px, 160, 6) > 0, "the plate's hairline");
    // Back to normal glass: flush with the window it has no room, as before.
    assert!(rig.content.set_piece_flat(0, false));
    rig.owed();
    assert_eq!(rig.items.glass[0], None);
    // The flat flag is not reset by moving the piece.
    assert!(rig.content.set_piece_flat(0, true));
    rig.content.set_piece(
        0,
        RectF {
            w: whole.w - 1.0,
            ..whole
        },
        0.0,
    );
    assert!(rig.content.pieces[0].flat);
}

/// The top bar's glass pieces as the bar makes them: the strip when `strip` (flat, the whole window), then a plate for
/// every element (the hover rectangles of the real layout, all toggles on, drawn in as `compose::plates` does).
fn top_bar_pieces(strip: bool) -> Vec<(RectF, f32, bool)> {
    use crate::top_bar::compose::{self, Inputs, Measure};
    use crate::top_bar::tray_row::TrayRow;
    use dbb_win::{glyph::Glyph, text::TextStyle};

    struct Ruler;
    impl Measure for Ruler {
        fn image(&self, text: &str, _: TextStyle) -> Option<[i32; 2]> {
            (!text.is_empty()).then(|| [7 * text.chars().count() as i32 + 4, 21])
        }
    }
    let inputs = Inputs {
        window_w: TOP_BAR[0] as i32,
        strip_h: TOP_BAR[1] as i32,
        dpi: 96,
        name: Some("Finder".into()),
        title: Some("Documents".into()),
        clock: "Fri 4 Dec 21:42".into(),
        bell: true,
        volume: Some(Glyph::Speaker2),
        network: Some(Glyph::Wifi3),
        battery: Some(crate::battery::Item {
            glyph: Glyph::Battery4,
            text: "83%".into(),
        }),
        tray: Some(TrayRow {
            expanded: false,
            icons: 3,
        }),
    };
    let frame = compose::compose(&inputs, &Ruler);
    let all = dbb_config::ItemBackground {
        windows: true,
        app: true,
        clock: true,
        tray: true,
        volume: true,
        network: true,
        battery: true,
        bell: true,
    };
    let plates = compose::plates(&frame, &all, TOP_BAR[1] as i32, 96);
    let rect = |p: &crate::bar::Piece| RectF {
        x: p.rect.left as f32,
        y: p.rect.top as f32,
        w: p.rect.width() as f32,
        h: p.rect.height() as f32,
    };
    let strip = compose::background(strip, TOP_BAR[0] as i32, TOP_BAR[1] as i32);
    strip
        .iter()
        .map(|p| (rect(p), p.radius as f32, true))
        .chain(
            plates
                .iter()
                .map(|(_, p)| (rect(p), p.radius as f32, false)),
        )
        .collect()
}

/// A top bar window (37 px, no film) in refraction: the canvas is the window grown by `GROW`.
const TOP_BAR: [u32; 2] = [1920, 37];

/// Plans the pieces of a top bar in refraction with the plates (and the strip) reading the plain backdrop or not, and
/// returns what the scene planned: `(dependent glass, passes, textures made)`.
fn plan_top_bar(rig: &mut Rig, strip: bool, reads_backdrop: bool) -> (u32, u32, u32) {
    rig.items.reset_glass(&mut rig.scene);
    rig.content.truncate_pieces(0);
    for (i, (rect, radius, flat)) in top_bar_pieces(strip).into_iter().enumerate() {
        rig.content.set_piece(i, rect, radius);
        rig.content.set_piece_flat(i, flat);
        rig.content.set_piece_reads_backdrop(i, reads_backdrop);
    }
    assert!(rig.owed());
    assert!(
        rig.items.glass.iter().all(Option::is_some),
        "every piece has its glass"
    );
    let s = rig.scene.stats();
    (s.dependent_glass, s.passes, s.textures_created)
}

#[test]
fn the_top_bar_plates_and_strip_read_the_backdrop_and_none_is_dependent() {
    let Some(mut rig) = rig_sized(TOP_BAR, Some(GROW)) else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    for strip in [false, true] {
        // The control: plates that touch each other, or lie on the strip, are dependent glass without the flag.
        let (before, passes_before, textures_before) = plan_top_bar(&mut rig, strip, false);
        assert!(before > 0, "strip {strip}: the layout does make dependent glass when the pieces do not ask for the backdrop");
        let (dependent, passes, textures) = plan_top_bar(&mut rig, strip, true);
        eprintln!("top bar, strip {strip}: dependent {before} -> {dependent}, passes {passes_before} -> {passes}, textures {textures_before} -> {textures}");
        assert_eq!(dependent, 0, "strip {strip}");
        // One blur (two passes) per piece and one pass for the layer: no work texture, no composite blur.
        let pieces = top_bar_pieces(strip).len() as u32;
        assert_eq!(passes, 2 * pieces + 1, "strip {strip}");
        assert!(
            passes < passes_before && textures <= textures_before,
            "strip {strip}"
        );
    }
    rig.gpu.wait();
    assert_eq!(rig.gpu.error_count(), 0, "wgpu reported errors");
}

#[test]
fn the_flat_strips_corner_pixels_are_those_of_its_interior() {
    // The owner's bar (scale 0.75: 28 px high, refraction, strip and a plate): the strip's own glass leaves no bright
    // or seamed pixel at a corner. A white square seen there came from the backdrop (a window in the mirror), not
    // from the strip.
    const W: [u32; 2] = [2560, 28];
    for plate in [false, true] {
        let Some(mut rig) = rig_sized(W, Some(32)) else {
            return;
        };
        rig.content.set_piece(
            0,
            RectF {
                x: 0.0,
                y: 0.0,
                w: W[0] as f32,
                h: W[1] as f32,
            },
            0.0,
        );
        rig.content.set_piece_flat(0, true);
        rig.content.set_piece_reads_backdrop(0, true);
        if plate {
            rig.content.set_piece(
                1,
                RectF {
                    x: 1200.0,
                    y: 2.0,
                    w: 120.0,
                    h: 24.0,
                },
                12.0,
            );
            rig.content.set_piece_reads_backdrop(1, true);
        }
        assert!(rig.owed());
        let target = rig.gpu.target("probe layer", W[0], W[1]);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = rig
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        rig.scene.encode_layer(&mut enc, &view, None);
        rig.gpu.queue.submit([enc.finish()]);
        let px = rig.gpu.read_rgba8(&target);
        let at = |x: u32, y: u32| {
            let i = ((y * W[0] + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        let inner = at(100, 14);
        assert_eq!(inner[3], 255, "plate {plate}: the strip is opaque");
        for (x, y) in [
            (0, 0),
            (1, 0),
            (0, 1),
            (8, 8),
            (W[0] - 1, 0),
            (0, W[1] - 1),
            (W[0] - 1, W[1] - 1),
            (100, 0),
            (100, W[1] - 1),
        ] {
            assert_eq!(at(x, y), inner, "plate {plate}: corner pixel ({x}, {y})");
        }
    }
}

#[test]
fn a_dropped_piece_leaves_the_scene() {
    let Some(mut rig) = rig() else { return };
    rig.content.set_piece(0, rect(6.0, 220.0), 16.0);
    rig.content.set_piece(1, rect(870.0, 180.0), 16.0);
    assert!(rig.owed());
    rig.content.truncate_pieces(1);
    assert!(rig.owed());
    assert_eq!(rig.items.glass.len(), 1);
    let px = rig.draw();
    assert_eq!(
        Rig::alpha(&px, 960, 5),
        0,
        "the second island's hairline is gone"
    );
}

#[test]
fn images_and_quads_follow_the_model_and_go_in_the_right_order() {
    let Some(mut rig) = rig() else { return };
    let white = vec![255u8; 8 * 8 * 4];
    rig.content
        .set_image(0, &white, 8, 8, Alpha::Straight)
        .unwrap();
    rig.content.set_quad(
        3,
        QuadSpec {
            z: 100,
            rect: RectF {
                x: 40.0,
                y: 10.0,
                w: 8.0,
                h: 8.0,
            },
            radius: 2.0,
            fill: Fill::Solid([1.0; 4]),
            image: Some(0),
            opacity: 1.0,
        },
    );
    rig.content.set_piece(0, rect(6.0, 220.0), 16.0);
    assert!(rig.owed());
    let px = rig.draw();
    assert_eq!(
        Rig::alpha(&px, 44, 14),
        255,
        "the icon is drawn over the glass"
    );
    assert!(!rig.owed());

    // The icon changes: one more frame. The quad then goes, and the image with it (quad first).
    rig.content
        .set_image(0, &vec![0u8; 8 * 8 * 4], 8, 8, Alpha::Straight)
        .unwrap();
    assert!(rig.owed());
    rig.content.clear_quad(3);
    rig.content.clear_image(0);
    assert!(rig.owed());
    assert!(rig.items.quads.is_empty() && rig.items.images.is_empty());
    let px = rig.draw();
    assert_eq!(Rig::alpha(&px, 44, 14), 0);
    rig.gpu.wait();
    assert_eq!(rig.gpu.error_count(), 0, "wgpu reported errors");
}

// Refraction: full glass over a backdrop texture bigger than the window, and animated glass that allocates nothing.

const DOCK_WINDOW: [u32; 2] = [700, 150];
const GROW: u32 = 40;

/// The dock's glass at width `w`, `h` high, centred in the window and 6 px above its bottom edge; its bounds are the
/// widest the dock gets (what `dock::ui` gives `set_glass_bounds`).
fn dock_piece(rig: &mut Rig, w: f32, h: f32) {
    let x = ((DOCK_WINDOW[0] as f32 - w) / 2.0).round();
    rig.content.set_piece(
        0,
        RectF {
            x,
            y: 144.0 - h,
            w,
            h,
        },
        20.0,
    );
    rig.content.set_piece_bounds(
        0,
        Some(RectF {
            x: 50.0,
            y: 90.0,
            w: 600.0,
            h: 54.0,
        }),
    );
}

#[test]
fn the_magnifying_dock_in_refraction_allocates_nothing_after_its_first_frame() {
    let Some(mut rig) = rig_sized(DOCK_WINDOW, Some(GROW)) else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    dock_piece(&mut rig, 400.0, 54.0);
    assert!(rig.owed(), "the first frame is owed");
    let first = rig.scene.stats();
    assert!(
        first.textures_created > 0,
        "the blur chain is made once: {first:?}"
    );
    assert_eq!(first.dependent_glass, 0);

    let mut retargeted = 0;
    for w in (402..=600).step_by(2).chain((300..=598).rev().step_by(5)) {
        dock_piece(&mut rig, w as f32, 54.0);
        assert!(rig.owed(), "width {w}");
        let s = rig.scene.stats();
        assert_eq!(
            (s.textures_created, s.gpu_objects_created),
            (0, 0),
            "width {w}: {s:?}"
        );
        retargeted += s.blur_retargeted;
    }
    assert!(
        retargeted > 100,
        "the chain followed the glass instead of being rebuilt: {retargeted}"
    );
    // Nothing moves: no frame at all.
    assert!(!rig.owed());
    rig.gpu.wait();
    assert_eq!(rig.gpu.error_count(), 0, "wgpu reported errors");
}

#[test]
fn the_height_of_an_animated_glass_does_not_rebuild_the_blur_either() {
    let Some(mut rig) = rig_sized(DOCK_WINDOW, Some(GROW)) else {
        return;
    };
    dock_piece(&mut rig, 400.0, 54.0);
    assert!(rig.owed());
    for h in [52.0, 50.0, 48.0, 54.0, 46.0] {
        dock_piece(&mut rig, 400.0, h);
        assert!(rig.owed(), "height {h}");
        let s = rig.scene.stats();
        assert_eq!(
            (s.textures_created, s.gpu_objects_created),
            (0, 0),
            "height {h}: {s:?}"
        );
    }
}

/// The control of the two tests above: the same animation with the blur left to `resolve` (sigma follows the height)
/// rebuilds the chain, so the tests do see an allocation when there is one.
#[test]
fn unpinned_glass_rebuilds_its_blur_when_its_height_changes() {
    let Some(mut rig) = rig_sized(DOCK_WINDOW, Some(GROW)) else {
        return;
    };
    let look = Look::default();
    let unpinned = |h: f32| {
        crate::glass_window::look::glass_params(&look, [400.0, h], 20.0, 96, 40).expect("fits")
    };
    let id = rig.scene.insert(
        0,
        ItemKind::Glass(GlassItem {
            centre: [GROW as i32 + 350, GROW as i32 + 117],
            params: unpinned(54.0),
        }),
    );
    assert!(rig.scene.prepare(&rig.gpu).unwrap());
    let mut created = 0;
    for h in [52.0, 50.0, 48.0] {
        rig.scene.set_glass(
            id,
            &GlassItem {
                centre: [GROW as i32 + 350, GROW as i32 + 117],
                params: unpinned(h),
            },
        );
        assert!(rig.scene.prepare(&rig.gpu).unwrap());
        created += rig.scene.stats().textures_created;
    }
    assert!(
        created > 0,
        "an unpinned height change makes new blur textures"
    );
}

#[test]
fn refraction_draws_the_body_that_option_b_leaves_to_dwm() {
    let Some(mut rig) = rig_sized(DOCK_WINDOW, Some(GROW)) else {
        return;
    };
    dock_piece(&mut rig, 400.0, 54.0);
    assert!(rig.owed());
    let px = rig.draw();
    let at = |x: u32, y: u32| &px[((y * DOCK_WINDOW[0] + x) * 4) as usize..][..4];
    // The middle of the glass (window pixels): drawn, over the grey backdrop, opaque.
    assert_eq!(at(350, 117)[3], 255, "refraction draws the body");
    assert!(
        at(350, 117)[0] > 40,
        "a veiled grey, not black: {:?}",
        at(350, 117)
    );
    // Outside the glass and its shadow, nothing.
    assert_eq!(at(5, 5)[3], 0);
    rig.gpu.wait();
    assert_eq!(rig.gpu.error_count(), 0, "wgpu reported errors");
}

#[test]
fn switching_the_item_kind_makes_the_glass_again_without_leaking_items() {
    let Some(mut rig) = rig_sized(DOCK_WINDOW, Some(GROW)) else {
        return;
    };
    for _ in 0..20 {
        dock_piece(&mut rig, 400.0, 54.0);
        assert!(rig.owed());
        assert_eq!(rig.items.glass.iter().flatten().count(), 1);
        rig.items.reset_glass(&mut rig.scene);
        assert!(rig.items.glass.is_empty(), "every glass item is removed");
    }
}
