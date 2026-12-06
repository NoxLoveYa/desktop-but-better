//! Laying a bar out from its state and placing its window.

use dbb_config::Settings;

use super::paint::{paint, TrayPaint};
use super::plates::{ink_of, place, strip_line};
use super::{BarState, FrontView, Gdi, Geometry, Status};
use crate::bar::window::BarWindow;
use crate::top_bar::compose::{self, Inputs, Item};
use crate::top_bar::style;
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
    compose_frame(st, g, settings, clock_text, front, status);
    let Some(frame) = st.frame.as_ref() else {
        return;
    };
    let look = *bar.glass().look();
    let pct = settings.top_bar.background_opacity;
    let background = compose::background_shown(settings.top_bar.background, pct);
    let plated = settings.top_bar.item_background;
    let ink = |item: Item| ink_of(item, &look, st.ink, background, &plated, pct);
    let tray = TrayPaint {
        icons: status.tray.as_ref().map_or(&[][..], |t| t.icons.as_slice()),
        uploaded: &mut st.tray_uploaded,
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
    let line = background.then(|| {
        (
            compose::strip_line(g.window.width(), g.strip_h),
            style::resolve(&look, st.ink, true),
        )
    });
    strip_line(bar.glass(), line, &look);
    place(bar, g, frame, &plated, pct, background);
}

/// Composes the frame again when something it is made from changed.
fn compose_frame(
    st: &mut BarState,
    g: Geometry,
    settings: &Settings,
    clock_text: &str,
    front: Option<&FrontView>,
    status: &Status,
) {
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
        network: status.network,
        battery: status.battery.clone(),
        tray: status.tray.as_ref().map(|t| TrayRow {
            expanded: st.tray_shown,
            icons: t.icons.len(),
        }),
    };
    if st.key.as_ref() != Some(&inputs) {
        st.frame = Some(compose::compose(&inputs, &Gdi));
        st.key = Some(inputs);
    }
}
