//! Laying a bar out from its state and placing its window.

use dbb_config::Settings;

use super::media_state::media_inputs;
use super::paint::paint;
use super::paint_media::paint_media;
use super::paint_tray::{MotionPaint, TrayPaint};
use super::plates::{ink_of, place, strip_line};
use super::tray_rects;
use super::{BarState, FrontView, Gdi, Geometry, Status};
use crate::bar::window::BarWindow;
use crate::top_bar::compose::{self, Inputs, Item};
use crate::top_bar::style;
use crate::top_bar::tray_motion;
use crate::top_bar::tray_row::TrayRow;

// --- drawing ----------------------------------------------------------------------------------------------------------

/// Lays the bar out from its state (when something it depends on changed), draws the content into the window and places
/// the window with the mouse areas of the items.
pub(super) fn present(
    st: &mut BarState,
    bar: &mut BarWindow,
    settings: &Settings,
    clock_text: &str,
    front: Option<&FrontView>,
    status: &Status,
) {
    let Some(g) = st.geometry else { return };
    let still = compose_frame(st, g, settings, clock_text, front, status);
    let icons = status.tray.as_ref().map_or(&[][..], |t| t.icons.as_slice());
    // The row's new layout starts a run (or is drawn at once), then the pictures of what it shows are kept for the icons that
    // leave the list on their way out.
    let layout = st
        .frame
        .as_ref()
        .and_then(|f| tray_motion::layout_of(f, icons));
    st.motion.retarget(layout, still);
    st.motion.remember(icons);
    let Some(at_rest) = st.frame.as_ref() else {
        return;
    };
    tray_rects::publish(&bar.device, &g, at_rest, icons);
    // While the tray row moves, the media item left of it slides with the row's edge (the frame stays the final layout).
    let shifted = st
        .motion
        .drawn()
        .map(|_| at_rest.media_shifted(st.motion.neighbour_shift().round() as i32));
    let frame = shifted.as_ref().unwrap_or(at_rest);
    let look = *bar.glass().look();
    let pct = settings.top_bar.background_opacity;
    let background = compose::background_shown(settings.top_bar.background, pct);
    let plated = settings.top_bar.item_background;
    let ink = |item: Item| ink_of(item, &look, st.ink, background, &plated, pct);
    let tray = TrayPaint {
        icons,
        uploaded: &mut st.tray_uploaded,
        motion: st.motion.drawn().map(|drawn| MotionPaint {
            drawn,
            pictures: st.motion.pictures(),
        }),
    };
    paint(
        bar.glass(),
        frame,
        &mut st.glyphs,
        st.pointer,
        &look,
        &ink,
        tray,
    );
    paint_media(
        bar.glass(),
        frame,
        &mut st.glyphs,
        st.pointer,
        &look,
        &ink,
        status.media.as_ref(),
    );
    let line = background.then(|| {
        (
            compose::strip_line(g.window.width(), g.strip_h),
            style::resolve(&look, st.ink, true),
        )
    });
    strip_line(bar.glass(), line, &look);
    place(bar, g, frame, &plated, pct, background);
}

/// Composes the frame again when something it is made from changed. Returns whether the bar's size and scale are what the
/// frame before was made for: a row that is laid out again for another size is not animated.
fn compose_frame(
    st: &mut BarState,
    g: Geometry,
    settings: &Settings,
    clock_text: &str,
    front: Option<&FrontView>,
    status: &Status,
) -> bool {
    let (name, title) = compose::left_text(
        front.map(|f| f.name.as_str()),
        front.map(|f| f.title.as_str()),
        settings.top_bar.window_title,
    );
    let inputs = Inputs {
        window_w: g.window.width(),
        strip_h: g.strip_h,
        dpi: g.dpi,
        name,
        title,
        clock: clock_text.to_string(),
        bell: settings.top_bar.notification_icon,
        volume: status.volume,
        display: status.display,
        microphone: status.microphone,
        network: status.network,
        bluetooth: status.bluetooth,
        keyboard: status.keyboard.clone(),
        stats: status.stats.clone(),
        battery: status.battery.clone(),
        tray: status.tray.as_ref().map(|t| TrayRow {
            expanded: st.tray_shown,
            icons: t.icons.len(),
        }),
        media: media_inputs(settings, status.media.as_ref()),
    };
    let still = st.key.as_ref().is_none_or(|k| {
        (k.window_w, k.strip_h, k.dpi) == (inputs.window_w, inputs.strip_h, inputs.dpi)
    });
    if st.key.as_ref() != Some(&inputs) {
        let had_stats = st.frame.as_ref().is_some_and(|f| f.stats.is_some());
        st.frame = Some(compose::compose(&inputs, &Gdi));
        st.key = Some(inputs);
        // The stats item came onto this bar or left it (a width, a monitor, a setting): the sampling gate reads again.
        if had_stats != st.frame.as_ref().is_some_and(|f| f.stats.is_some()) {
            crate::msgs::post_stats();
        }
    }
    still
}
