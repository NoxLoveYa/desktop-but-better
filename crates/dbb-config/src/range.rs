//! The numeric ranges of the number keys (`min..=max`, default). Pixel values are at 100 % scale.

use super::Num;

pub const GLASS_APPEARANCE: Num = Num::new(0.0, 1.0, 0.5);
pub const GLASS_OPACITY: Num = Num::new(0.0, 1.0, 1.0);
/// The darkened outline of the look doc (`edge_dark`): 0 off, 0.5 default.
pub const GLASS_EDGE_DARK: Num = Num::new(0.0, 1.0, 0.5);
/// Size of the top bar: every pixel size of the bar (and every fixed one in it) is multiplied by it at layout time,
/// on top of the monitor's DPI. 1.0 is the design size. A file written before `top_bar.scale` existed carries this
/// number as `ui.scale`; it is read as `top_bar.scale`.
pub const TOP_BAR_SCALE: Num = Num::new(0.5, 1.5, 0.75);
/// Size of the dock, the same way. The default gives a glass of about 47 px and icons of about 34 px at 100 %.
pub const DOCK_SCALE: Num = Num::new(0.4, 1.5, 0.6);
pub const TOP_BAR_HEIGHT_PX: Num = Num::new(24.0, 64.0, 37.0);
/// How opaque the glass strip behind the top bar is, in percent (`top_bar.background_opacity`): 0 shows nothing, 100
/// is the dock's glass.
pub const TOP_BAR_BACKGROUND_OPACITY: Num = Num::new(0.0, 100.0, 70.0);
pub const DOCK_HEIGHT_PX: Num = Num::new(40.0, 128.0, 79.0);
pub const DOCK_ICON_PX: Num = Num::new(24.0, 112.0, 56.0);
/// Maximum scale of the hovered icon under `dock.hover_effect = "magnify"`. Default is [U: tune].
pub const DOCK_MAGNIFICATION: Num = Num::new(1.1, 2.0, 1.6);
/// Gap between two icons (6.1: 8 px).
pub const DOCK_GAP_PX: Num = Num::new(0.0, 32.0, 8.0);
/// Padding left and right of the icons inside the glass (6.1: 12 px).
pub const DOCK_PADDING_PX: Num = Num::new(0.0, 48.0, 18.0);
/// Distance from the dock glass to the bottom edge of the monitor (6.1: 6 px).
pub const DOCK_BOTTOM_GAP_PX: Num = Num::new(0.0, 48.0, 6.0);
/// Height of the band along the bottom edge where the cursor brings an auto-hiding dock up
/// (`dock.reveal_zone_px`, logical pixels at the monitor's DPI).
pub const DOCK_REVEAL_ZONE_PX: Num = Num::new(1.0, 40.0, 8.0);
/// Text size of the dock's name label, before `dock.scale`.
pub const DOCK_LABEL_PX: Num = Num::new(9.0, 24.0, 13.0);
/// Gap between the name label and the icon under it, before `dock.scale`.
pub const DOCK_LABEL_OFFSET_PX: Num = Num::new(0.0, 32.0, 4.0);
/// Blur on top of `glass.appearance` (`GlassParams::blur_scale`).
pub const GLASS_BLUR: Num = Num::new(0.0, 2.0, 1.0);
/// Factor on the lens bending of the refraction glass.
pub const GLASS_REFRACTION: Num = Num::new(0.0, 2.0, 1.0);
/// Corner radius of the dock as a fraction of the glass height. 0.375 is `(glass_h * 3 + 4) / 8`.
pub const DOCK_CORNER_RADIUS: Num = Num::new(0.25, 0.5, 0.375);
/// How far the magnification reaches, in icon pitches.
pub const DOCK_MAGNIFY_SPREAD: Num = Num::new(1.5, 4.0, 2.5);
/// Speed of the dock and menu animations (`motion.speed`).
pub const MOTION_SPEED: Num = Num::new(0.5, 2.0, 1.0);
/// Share of a monitor's refresh rate the animations may draw (`motion.fps_ratio`, per monitor); 1 is one frame per refresh of that monitor, the default is half.
pub const MOTION_FPS_RATIO: Num = Num::new(0.25, 1.0, 0.5);
/// Seconds between two samples of the stats item (`top_bar.stats_interval`, whole seconds).
pub const TOP_BAR_STATS_INTERVAL: Num = Num::new(1.0, 5.0, 2.0);
/// Rows per section of a jump list in the dock icon menu (`dock.jump_list_items`); 0 shows no section.
pub const DOCK_JUMP_LIST_ITEMS: Num = Num::new(0.0, 20.0, 8.0);
/// Items a folder stack's popover lists (`dock.stack_items`).
pub const DOCK_STACK_ITEMS: Num = Num::new(4.0, 60.0, 20.0);
/// How long the cursor rests in a hot corner before it fires, in ms (`hot_corners.delay_ms`); 0 fires on arrival. The
/// settings window moves in steps of 50.
pub const HOT_CORNER_DELAY_MS: Num = Num::new(0.0, 1500.0, 300.0);
