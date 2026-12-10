# More settings and setting presets

Status 2026-12-06: spec, not started. Owner's brief: "add a bit more customization to the settings menu and a way to
save presets for the settings and to copy them to clipboard to send them to other users". The owner was away; every
choice below is decided here so a builder can follow it without asking.

Part 1 adds 12 keys and exposes 3 keys that exist but have no row. Part 2 adds named presets with export to and import
from the clipboard. Part 3 is the build plan. The key table of `shell-design.md` 7.2 lists the new keys too.

Rules kept from AGENTS.md: nothing here polls or wakes the shell while idle. A setting is read when it changes, and the
shell reacts through the existing settings watch (`settings_watch.rs`, `App::apply_settings`). The system accent
reuses the `ColorValuesChanged` event that `dbb_win::comp::events::SystemWatch` already subscribes to.

---

## 1. New settings

### 1.1 Choice of keys

These values are hard-coded today, would be natural to tune, and cost nothing while idle:

| Area | Today (hard-coded) | New key |
|---|---|---|
| Glass blur on top of Appearance | `GlassParams::blur_scale` = 1 (`glass_window/look.rs` `base_params` leaves the default) | `glass.blur` |
| Lens bending (refraction only) | `GlassParams::lens_disp_rel` = 0.35 | `glass.refraction` |
| Dock corner roundness | `dock/mod.rs` metrics: `radius = (glass_h * 3 + 4) / 8` | `dock.corner_radius` |
| Running-app indicators | `dock/layout.rs` `INDICATOR_*` bars, `dock/render.rs` `indicator_fill` ink colour | `dock.indicator_style`, `dock.indicator_color` |
| Magnification falloff | `anim/magnify.rs` `INFLUENCE_PITCHES` = 2.5 | `dock.magnify_spread` |
| Launch bounce | always on (`dock/ui.rs` starts `Anim::bounce()` for a starting app) | `dock.bounce` |
| Date in the clock | `clock.rs` `DATE_PICTURE` = `"ddd d MMM"` | `clock.date_format` |
| Animations | only Windows' "Animation effects" (`App::sync_animations`) | `motion.animations`, `motion.speed` |
| Accent colour | `popover/mod.rs` `ACCENT` = #3D7BFF (calendar today, volume slider) | `accent.color`, `accent.highlights` |

Left out on purpose: a second blur or tint colour for the glass (the shader has no tint input; `glass.appearance` and
`glass.scheme` already set the veil), the top bar text size (`top_bar.scale` covers it), per-animation durations (one
speed is enough), and anything that would need a timer, a hook or a new event subscription.

Three keys already exist in `dbb-config` and are already live (`settings_watch::plan` lays out the dock for them), but
the settings window has no row for them. They get rows: `dock.gap_px`, `dock.padding_px`, `dock.bottom_gap_px`.

### 1.2 Keys

Defaults equal today's behaviour exactly. "Redo" says what the shell does when the key changes:

- **look**: covered by the `glass.*` rule of `settings_watch::plan` (bars get the look again, popups follow).
- **layout**: `plan` sets `layout` (the dock lays out and draws again).
- **hook**: an explicit check in `App::apply_settings`, like `top_bar.volume` today.
- **clock**: the existing `clock.*` path (`top.on_settings`).
- **none**: read the next time it is used.

Everything applies live; no key needs a restart.

| Key | Type | Range | Default | Applies in | Redo |
|---|---|---|---|---|---|
| `glass.blur` | number | 0.0..2.0 | 1.0 | `glass_window/look.rs` `base_params`: `blur_scale = glass.blur`. Option B gets it through `GlassLook::from_params` (it resolves the sigma from the params). In option B the blur cannot go below DWM's own host blur (`HOST_BLUR_SIGMA_PX`), so values under 1 change less there | look |
| `glass.refraction` | number | 0.0..2.0 | 1.0 | `base_params`: `lens_disp_rel = default * glass.refraction`. Only the refraction path draws a lens; option B and flat panels (`flatten`) ignore it | look |
| `dock.corner_radius` | number | 0.25..0.50 | 0.375 | `dock/mod.rs` metrics: `radius = floor(glass_h * corner_radius + 0.5)`, which equals today's `(glass_h * 3 + 4) / 8` at 0.375. The minimum 0.25 stays above the lens band (`lens_depth_rel` 0.24 of the height), so no crease appears on the corner diagonals (`GlassParams::corner_radius_px` doc). The input region and the pieces use the same radius as today | layout |
| `dock.indicator_style` | choice | `bar` \| `dot` \| `none` | `bar` | `dock/layout.rs` `Params` (`bar`: today's `INDICATOR_W`, `INDICATOR_W_FG`, `INDICATOR_H`; `dot`: a circle of diameter `s(5)`, at least 3 px, the same for front and running apps, centred where the bar is, radius half the size; `none`: no indicator quad and no room change). `dock/render.rs` `indicator_rect` and the draw loop skip `none` | layout |
| `dock.indicator_color` | choice | `ink` \| `accent` | `ink` | `dock/render.rs` `indicator_fill`: `accent` fills with the resolved accent (alpha 1 for the front app, `RUNNING_ALPHA` for the others). Attention stays `ORANGE`. In high contrast the ink is used whatever the key says | layout |
| `dock.magnify_spread` | number | 1.5..4.0 | 2.5 | `anim/magnify.rs`: `INFLUENCE_PITCHES` becomes a field of the magnify parameters, read from this key. The dock window is sized for the widest magnified state, so this needs the layout pass | layout |
| `dock.bounce` | bool | | true | `dock/ui.rs`: an app that turns `starting` gets `Anim::bounce()` only while this is on. The starting state itself (and its indicator) is unchanged. Turning it off does not stop a bounce that runs (it ends with the app's start) | none |
| `clock.date_format` | text | `"none"` or a `GetDateFormatEx` picture, 1..32 characters, no control characters | `"ddd d MMM"` | `clock.rs` `date_text`: the picture comes from the key instead of `DATE_PICTURE` (which stays as the default). `"none"` gives no date (`format_at` already handles a missing date). A picture the system refuses falls back to the default picture, as `clock.format` does today | clock |
| `motion.animations` | bool | | true | `App::sync_animations`: `on = system.animations && motion.animations`, then `DockUi::set_animations` as today. Windows' "Animation effects" off always wins | hook |
| `motion.speed` | number | 0.5..2.0 | 1.0 | `anim/animator.rs` new `Animator::set_speed(k)`, read at `start`: a tween lasts `duration / k`, a spring gets `stiffness * k * k` (same damping ratio, so it settles `k` times faster), a bounce hop lasts `BOUNCE_HOP / k`. Animations already running keep their timing. Fed by `App::sync_animations` through `DockUi` | hook |
| `accent.color` | text | `"default"` \| `"system"` \| `"#rrggbb"` | `"default"` | New `dbb-shell/src/accent.rs`: `resolve(&Accent, system: Option<[u8; 3]>) -> [f32; 3]`. `default` is #3D7BFF (today's `ACCENT`); `system` is `UISettings::GetColorValue(UIColorType::Accent)`, read by `SystemWatch::accent() -> Option<[u8; 3]>` at start and on `SystemEvent::ColorValues` (a method, not a `SystemSnapshot` field, so `dbb-settings` is untouched); if it cannot be read, the default and one warning in the log. Users: `popover::accent` (calendar today, volume slider; the media popover when it lands), the dock indicators with `indicator_color = accent`, the highlights below. High contrast keeps the system highlight colours (`popover::accent` already does) | hook (`App::sync_accent`: pass it to the popovers and `DockUi`, repaint the top bars; also run on `ColorValues` while `accent.color = system`) |
| `accent.highlights` | bool | | false | `top_bar/style.rs` `plate_rgba`: the plate under a hovered or pressed item takes the accent at alpha 0.30 (hover) and 0.48 (pressed) instead of the white or black veil; the ink stays. `menu/style.rs` and `menu/paint.rs`: the highlighted menu row is filled with the accent at alpha 1, and its text and glyphs take the on-accent ink (white when the accent's luma is under 0.6, else near-black `DARK_TEXT`). Not in high contrast | hook (repaint top bars; menus read it when they open) |

Text formats:

- `accent.color`: exactly `default`, `system`, or `#` and 6 hex digits. Read case-insensitive; written in lower case.
  Anything else takes the default with a warning, like every bad value.
- `clock.date_format`: trimmed. Empty means the default. Longer than 32 characters, or with a control character, takes
  the default with a warning.

`dbb-config` types: `Glass { blur, refraction, .. }`, `Dock { corner_radius, indicator_style: IndicatorStyle,
indicator_color: IndicatorColor, magnify_spread, bounce, .. }`, `Clock { date_format, .. }`, new
`Motion { animations, speed }` and `Accent { color: AccentColor, highlights }` with
`enum AccentColor { Default, System, Rgb([u8; 3]) }` (`AccentColor::{from_text, to_text}`). New `range` constants:
`GLASS_BLUR`, `GLASS_REFRACTION`, `DOCK_CORNER_RADIUS`, `DOCK_MAGNIFY_SPREAD`, `MOTION_SPEED`. `IndicatorStyle` and
`IndicatorColor` use `choice_enum!`. `Settings` gets `motion` and `accent`. JSON sections: `"motion": {..}`,
`"accent": {..}`.

### 1.3 Settings window rows

Same row table (`dbb-settings/src/rows.rs`), same controls. The units and the end words follow the existing rows.

| Page > card | Key | Control | Label | Help text | Gate |
|---|---|---|---|---|---|
| Appearance > Glass | `glass.blur` | slider, 2 decimals, unit `×`, ends "None" / "Strong" | Blur | "How much the glass blurs what is behind it, on top of Frosting. Windows glass cannot blur less than Windows itself." | |
| Appearance > Glass | `glass.refraction` | slider, 2 decimals, unit `×`, ends "Flat" / "Strong" | Lens | "How strongly the edge of the glass bends what is behind it." | `glass.mode` = `refraction` |
| Appearance > Accent (new card) | `accent.color` | text with presets `default` "dbb blue", `system` "Windows accent"; a custom value takes `#rrggbb` | Accent colour | "Used by the calendar, the volume slider, and the indicators and highlights below when they ask for it. Type a colour such as #ff8800." | |
| Appearance > Accent | `accent.highlights` | toggle | Accent highlights | "Menus and the plates under top bar items take the accent colour." | |
| Appearance > Motion (new card) | `motion.animations` | toggle | Animations | "Dock and menu animations. When Windows' Animation effects are off, they are off here too." | |
| Appearance > Motion | `motion.speed` | slider, 2 decimals, unit `×`, ends "Slow" / "Fast" | Speed | "How fast the animations play." | `motion.animations` = `true` |
| Top bar > Clock | `clock.date_format` | text with presets `ddd d MMM` "Fri 4 Dec", `dddd d MMMM` "Friday 4 December", `d MMM` "4 Dec", `ddd` "Fri", `none` "No date" | Date | "A date picture such as ddd d MMM, or No date." | |
| Dock > Dock | `dock.corner_radius` | slider, 2 decimals, no unit, ends "Rounded" / "Pill" | Corner roundness | "How round the corners of the dock are." | |
| Dock > Dock | `dock.gap_px` | px slider | Gap between icons | "" | |
| Dock > Dock | `dock.padding_px` | px slider | Side padding | "The room left and right of the icons inside the glass." | |
| Dock > Dock | `dock.bottom_gap_px` | px slider | Distance from the edge | "The gap between the dock and the bottom of the screen." | |
| Dock > Icons | `dock.magnify_spread` | slider, 1 decimal, unit " icons", ends "Narrow" / "Wide" | Magnification spread | "How many neighbours grow with the icon under the cursor." | `dock.hover_effect` = `magnify` |
| Dock > Icons | `dock.bounce` | toggle | Bounce on launch | "Starting apps bounce until their window appears." | |
| Dock > Indicators (new card, after Icons) | `dock.indicator_style` | choice: Bar, Dot, None | Style | "The mark under apps that are running." | |
| Dock > Indicators | `dock.indicator_color` | choice: Text colour (`ink`), Accent (`accent`) | Colour | "Apps that need attention stay orange." | |

`rows::set` checks `accent.color` with `AccentColor::from_text` and `clock.date_format` with the rules of 1.2 (it
refuses the value and changes nothing when they fail, like an empty clock format today). The settings window keeps its
own accent colour; following `accent.color` there is not part of this work.

---

## 2. Presets

### 2.1 What a preset is

A preset is a complete look and behaviour of the bar and the dock: the **preset keys** of 2.2. A preset file lists only
the preset keys that differ from their defaults. **Applying a preset sets every preset key**: to the listed value, or
to its default when the preset does not list it. Keys that are not preset keys are never read from a preset and never
changed by applying one.

So applying "Default" resets the look and keeps the pins, the monitors and start-up. Applying a saved preset gives
exactly the look that was saved.

### 2.2 Which keys a preset holds

Rule by key prefix (the code uses an explicit list, see below):

| Included | Excluded, and why |
|---|---|
| `glass.*` | `glass.mode`: depends on this PC's GPU and capture support; refraction costs GPU time |
| `top_bar.*` | `top_bar.enabled` (a pasted preset could hide the bar that opens the settings), `top_bar.tray` (takes over the system tray), `top_bar.tray_expanded` (state set by the chevron) |
| `dock.*` | `dock.enabled` (as `top_bar.enabled`), `dock.monitor` (monitor setup), `dock.pinned` (paths and command lines of programs), `dock.pins_imported`, `dock.windows_pins`, `dock.unpinned` (records of this PC) |
| `clock.*`, `motion.*`, `accent.*` | `motion.fps_ratio` (the frame-rate limit per monitor: its keys are this PC's device names and its numbers depend on this PC's refresh rates and GPU, so a pasted preset must not set it) |
| | `monitors` (monitor setup), `start_at_signin` (registry, owned by the guard), `version`, the legacy `ui.*`, and any key this version does not know |

The planned media keys of `media-player.md` §7 and `top_bar.stats_temp_unit` are included. The per-item backgrounds
(`top_bar.item_background.*`) were removed on 2026-12-10.

In code (`dbb-config` `preset::keys`): `PRESET_KEYS: &[&str]` lists every included dotted key, and `LOCAL_KEYS: &[&str]`
lists every excluded key of the file. A test walks every leaf of `to_value(&Settings::default())` and asserts that it is
in exactly one of the two lists. A new key therefore fails the tests until its package puts it in one list. A new key is
never added to presets silently, and a machine-specific key cannot slip in under a prefix.

### 2.3 Format

One JSON object, the same on disk and in the clipboard:

```json
{
  "dbb_preset": 1,
  "name": "Clear glass",
  "settings": {
    "glass": { "appearance": 0, "blur": 0.5, "edge_dark": 0.35, "refraction": 1.3 },
    "top_bar": { "background": true, "background_opacity": 40 },
    "dock": { "indicator_style": "dot" }
  }
}
```

- `dbb_preset`: format version, the integer 1. Reading refuses any other value ("This preset was made by a newer dbb.").
- `name`: 1 to 64 characters after trimming.
- `settings`: nested like `settings.json`, preset keys only, only values that differ from the default, in `to_value`
  order. Numbers are written with the 5-decimal rounding of `json.rs` `float`.

### 2.4 Clipboard string

`dbb-preset-1-` followed by the **base32** (RFC 4648 alphabet, lower case, no padding) of the minified UTF-8 JSON of 2.3.
Example, the "Clear glass" preset above (207 bytes of JSON, 345 characters):

```
dbb-preset-1-pmrgiytcl5yhezltmv2ceorrfqrg4ylnmurduisdnrswc4ram5wgc43teiwce43for2gs3thomrdu6zcm5wgc43tei5hwitbobygkylsmfxggzjchiycyitcnr2xeir2gaxdklbcmvsgozk7mrqxe2zchiyc4mzvfqrhezlgojqwg5djn5xceorrfyzx2lbcorxxax3cmfzceot3ejrgcy3lm5zg65lomqrdu5dsovssyitcmfrwwz3sn52w4zc7n5ygcy3jor4seorugb6syiten5rwwir2pmrgs3tenfrwc5dpojpxg5dznrsseorcmrxxiit5pv6q
```

Choices:

- **No compression.** The workspace has no compression crate (the root `Cargo.toml` has no flate2, miniz or zstd). With
  sparse JSON a typical preset is 150 to 500 bytes, and so 250 to 850 characters. A preset that changes every key is
  about 1.5 KB of JSON and 2.5 K characters [estimate]. That is not worth a dependency.
- **Base32, not base64url.** Chat apps change text that they render as markdown. `_` turns into italics in Discord,
  Slack and Teams when the user copies the rendered message, and `+ / =` break inside links and some markdown. Base32 in
  lower case has only `a-z 2-7`, and the prefix only adds `-`, so no chat app autolinks or styles the string. The cost is
  20 % more length than base64.
- **No `:`** in the prefix. A `scheme:` prefix can be autolinked, and `:1:` can look like an emoji code.
- The version is in the prefix (the encoding) and in the JSON (the content), so either can change on its own.

Encoding is a `dbb-config` function (`preset::codec::{encode, decode}`, about 60 lines with no dependency).

Reading is tolerant of what chats do and strict about the content:

1. At most 64 KB of clipboard text is read. Longer text is refused before decoding.
2. Find the prefix `dbb-preset-1-` anywhere in the text, ignoring case. This allows "here is mine: dbb-preset-1-…".
   With no prefix: "The clipboard holds no dbb preset." With `dbb-preset-N-` for another N: the newer-version message.
3. After the prefix, drop the whitespace (chats wrap long lines), then take the run of base32 characters in either case.
   It ends at the first other character, such as a closing backtick or quote.
4. At most 13,108 characters (8 KB of JSON). Decode it; a bad length or a stray bit is refused ("The preset is
   damaged; copy it again.").

### 2.5 Import validation

`preset::import(text) -> Result<Imported, ImportError>`, pure, in `dbb-config`. `Imported { name, preset: Preset,
notes: Vec<Note> }`.

Refused as a whole (an `ImportError` with a sentence for the user):

- a missing prefix, a damaged payload, or text over a size cap (2.4);
- text that is not UTF-8 or not a JSON object;
- `dbb_preset` missing or not 1;
- `name` missing, not a string, or empty after cleaning;
- `settings` missing or not an object, nesting deeper than 4 levels, or more than 200 leaves.

Cleaning the name: remove control characters and the bidi controls (U+200E, U+200F, U+202A to U+202E, U+2066 to U+2069),
so a name cannot hide or reorder text in the list. Trim, then cut to 64 characters.

Per key (`settings` flattened to dotted keys):

| Case | Result | Note shown |
|---|---|---|
| Not in `PRESET_KEYS` (machine-specific, unsafe or unknown) | ignored | "dock.pinned is not part of presets; ignored." / "sparkle: unknown setting; ignored." |
| Number outside its range | clamped | "Dock size: 9 is outside 0.4–1.5; set to 1.5." |
| Wrong type, unknown choice name, bad `accent.color`, bad clock picture (2.6) | the key takes its default | "Accent colour: "#xyz" is not a colour; default used." |
| Valid | kept | |

The parse reuses `dbb_config::parse` on `{ settings }`, so the type, range and choice rules are the same as for
`settings.json`. The import maps the parse warnings to notes with the row labels.

Nothing in a preset can run code or name a file. The included string keys are `clock.format`, `clock.date_format`
and `accent.color`, plus the choice keys, whose names are checked against their enum. No included key is a path, a
command line, an AUMID or a URL. There is a second guard as well: `preset::apply` copies only `PRESET_KEYS`, whatever the
parse returned, so a key outside the list cannot reach `settings.json` even through a parser bug.

### 2.6 String rules for presets

These are the same as for `settings.json` (1.2), so the window and the file agree:

- `clock.format` and `clock.date_format`: 1 to 32 characters after trimming, no control characters. Windows checks the
  picture itself and falls back to the default when it refuses it; a picture never reaches anything but
  `Get*FormatEx`.
- `accent.color`: `default`, `system` or `#rrggbb`.

`clock.format` today accepts any non-empty string. P1 adds the 32-character and no-control-character rule to it too.

### 2.7 Built-in presets

They are read-only, always listed first, and defined in code as JSON in the format of 2.3
(`dbb-config` `preset::builtin`). A test checks that each one imports with no notes.

Each one after Default is the release defaults (`shell-design.md` 7.3) with the keys in its row set on top, so applying
it changes only those keys and keeps the release sizes and scale (`dock.scale`, `glass.*`, and so on). A test checks
that every listed key has the JSON's value and every other preset key equals the release default.

| Name | Settings (every other preset key at its release default) |
|---|---|
| Default | the preset keys of the release defaults (resets the look) |
| Clear glass | `glass.appearance` 0, `glass.blur` 0.5, `glass.edge_dark` 0.35, `glass.refraction` 1.3, `top_bar.background` true, `top_bar.background_opacity` 40, `dock.indicator_style` `dot` |
| Minimal | `glass.appearance` 0.75, `glass.edge_dark` 0.2, `top_bar.window_title` false, `clock.date_format` `none`, `dock.hover_effect` `none`, `dock.label` false, `dock.bounce` false, `dock.indicator_style` `dot` |

### 2.8 Storage

- Folder: `settings_dir()\presets\` (next to `settings.json`), created on the first save.
- One file per user preset: `<slug>.json`, the pretty JSON of 2.3. The slug is the name in lower case, with ASCII
  letters and digits kept, every other run of characters turned into `-`, trimmed of `-`, and cut to 48 characters.
  An empty slug becomes `preset`. When the slug is taken, `-2`, `-3` and so on is added.
- Writes use `dbb_config::atomic_write`: a temp file in the same folder, then rename.
- Listing: every `*.json` file in the folder of at most 16 KB, read with `preset::import_json` (the validator of 2.5
  without the clipboard steps). A file that fails is listed greyed, with its error and a Delete button. At most 200 files
  are read. The list is sorted by name, ignoring case.
- Rename rewrites `name` inside the file (atomic); the file name stays. Two presets may not share a name, ignoring
  case: a rename or save to a taken name asks "Replace “X”?".
- Delete removes the file after an inline confirmation.
- Nobody watches the folder. The settings window reads it when the Presets page opens and after each of its own writes.
  It is the only writer, since `single.rs` allows one window. The shell's settings watch is not recursive, but a write
  in `presets\` may still signal it through the folder entry. The shell then re-reads `settings.json`, finds no change
  and does nothing. That happens only on a user action, so it costs nothing while idle.

### 2.9 Operations

The core is pure, in `dbb-config` `preset`:

```rust
pub struct Preset { pub name: String, settings: Settings }        // the parsed preset: defaults where nothing is listed
pub fn capture(current: &Settings, name: &str) -> Preset;         // Save current: preset keys only
pub fn apply(current: &Settings, p: &Preset) -> Settings;         // every PRESET_KEYS key from p, the rest from current
pub fn diff(current: &Settings, p: &Preset) -> Vec<Change>;       // Change { key, from: Value, to: Value }, only keys that change
pub fn matches(current: &Settings, p: &Preset) -> bool;           // diff is empty ("in use")
pub fn to_json(p: &Preset) -> String;                             // sparse, 2.3
pub fn import_json(text: &str) -> Result<Imported, ImportError>;  // a file
pub fn import(clipboard: &str) -> Result<Imported, ImportError>;  // 2.4 + 2.5
pub fn export(p: &Preset) -> String;                              // 2.4
pub mod folder { list, save, rename, delete }                     // 2.8, paths in, no globals
```

`apply` works generically. It flattens `to_value(current)` and `to_value(&p.settings)`, copies the `PRESET_KEYS` leaves,
and parses the result back. A new preset key therefore needs only its entry in `PRESET_KEYS`.

The settings window controls the flow (`dbb-settings`):

- **Apply** (a built-in, a user preset, or an import after its preview):
  1. Flush the edit queue.
  2. Copy `settings.json` to `settings.json.bak`, as Reset does.
  3. Keep `undo = capture(current)` in memory.
  4. Call `dbb_config::update(path, |s| *s = preset::apply(s, &p))`. This is **one atomic write** with only the changed
     keys. Unknown keys and non-preset keys stay as they are.
  5. Set `model.settings` from the result, then `apply_look`.
  6. The status reads "Applied “Clear glass”." with an **Undo** button.

  The shell picks the change up through its settings watch, with no restart.
- **Undo**: apply `undo` the same way (one write), then drop it. Undo is one level. It is dropped by another apply (which
  makes a new snapshot), by any change the user makes to a preset key in the window, and when the window closes.
- **Save current…**: name field, then `folder::save(capture(current, name))`.
- **Copy** (a preset row, or "Copy current settings"): `export(p)` to the clipboard. The status reads "Copied “Name”
  (345 characters).", with an extra warning over 2,000 characters: "Long: some chat apps limit a message to 2,000
  characters."
- **Paste preset**: read the clipboard, `import`, then show the preview (2.10).

### 2.10 Preview of an import

A card replaces the top of the Presets page until it is closed:

```
┌ Preset from the clipboard: “Clear glass” ──────────────────────────┐
│ 7 changes                                                          │
│   Appearance › Frosting        0.50  →  0.00                        │
│   Appearance › Blur            1.00× →  0.50×                       │
│   Top bar › Whole bar          Off   →  On                          │
│   Dock › Indicators › Style    Bar   →  Dot                         │
│   …                                                                │
│ Notes (2)                                                          │
│   dock.pinned is not part of presets; ignored.                     │
│   Dock size: 9 is outside 0.4–1.5; set to 1.5.                      │
│                                     [Save as preset] [Apply] [Cancel] │
└────────────────────────────────────────────────────────────────────┘
```

- Rows come from `preset::diff(current, imported)`. The label is `Page › Card › Label` from `rows::row_of(key)`, or the
  dotted key when a key has no row. The values are formatted by the row's control: On/Off, the number with its unit and
  decimals, the choice label.
- "No changes: this is the look you have." when the diff is empty. Apply is then disabled.
- **Save as preset** stores it under its name (with the replace question when the name is taken) without applying it.
  **Apply** applies it as in 2.9 and also offers Undo.
- The diff list scrolls after 12 rows. Notes are shown in full, at most 50, then "and N more".

### 2.11 Presets page

A new `Page::Presets` (sidebar title "Presets", `--page presets`, short forms `preset`), placed after Appearance. Like
Pinned apps, it is drawn by hand and has no rows in the row table.

```
Presets
A preset is the look and behaviour of the top bar and the dock: glass, sizes, items, clock, motion, accent.
It never holds your pinned apps, monitors, the glass mode or start-up.

[Save current…]  [Paste preset]  [Copy current settings]
 ┌ (Save current… open) Name [_______________]  [Save] [Cancel]   ← Enter saves, Esc cancels

Built in
  Default        Resets the look                          (In use)  [Apply] [Copy]
  Clear glass    7 changes from default                             [Apply] [Copy]
  Minimal        8 changes from default                             [Apply] [Copy]

Yours
  Evening        12 changes from default                            [Apply] [Copy] [Rename] [Delete]
  broken.json    Not a dbb preset: …  (greyed)                                       [Delete]
  (empty: "No presets yet. Save the current settings to make one.")

Status: Applied “Minimal”.  [Undo]
```

- "In use" marks a preset whose `matches(current)` is true. It is computed when the list or the settings change, not
  per frame.
- Rename turns the name into a text field with Save and Cancel. Delete shows "Delete “Evening”? [Delete] [Keep]" in
  place.
- Every button is keyboard reachable in the page's tab order, as on the other pages. Text fields take Enter and Esc.
- Clipboard errors such as "The clipboard is busy; try again." and write errors use the existing status line
  (`set_status`, error style).

Clipboard access is a small Windows-only module in `dbb-settings` (`clipboard.rs`): `OpenClipboard(window)`,
`EmptyClipboard`, then `SetClipboardData` with `CF_UNICODETEXT` (13, written as a literal so no new `windows` feature is
needed: `Win32_System_DataExchange` and `Win32_System_Memory` are already on) from a `GlobalAlloc(GMEM_MOVEABLE)`
buffer, or `GetClipboardData` to read. It makes one attempt and never loops; failure is a status message. egui's own
clipboard is off (`egui-winit` without default features), and adding `arboard` is not worth it for this.

---

## 3. Build plan

The packages own disjoint files within a wave. New code follows `code-structure.md` "Style pass 2026-12": files of
about 450 lines at most, tests in a sibling `tests.rs`, and functions of 80 lines at most. The style pass may split
`json.rs`, `rows.rs`, `app.rs` and the dock files first. Briefs name modules and items, not line numbers. When a named
file has been split, edit the part that holds the item.

| Wave | Package | Files (owned) | Work | Acceptance |
|---|---|---|---|---|
| 1 | **P1 Config keys** | `crates/dbb-config/src/{lib.rs, json.rs}` and their tests | The keys, types, ranges and text rules of 1.2. Add the 32-character and control-character rule to `clock.format` (2.6). Parse and write the new sections. | `cargo test -p dbb-config`, `cargo clippy -p dbb-config`. Tests: the defaults equal 1.2 (`dock.corner_radius` 0.375, `glass.blur` 1, …); every new key round-trips; out-of-range values clamp with a warning; bad `accent.color`, `"#ABCDEF"` written as `"#abcdef"`, `clock.date_format` `""` and 40 characters take the default with a warning; `changed_keys` names each new key; a file without the new sections reads with no warnings. |
| 2 | **P2 Presets core** | `crates/dbb-config/src/preset/**` (new: `mod.rs`, `keys.rs`, `codec.rs`, `import.rs`, `builtin.rs`, `folder.rs`, each with `tests.rs`); `lib.rs`: only the `mod preset;` line and its `pub use` | 2.1 to 2.9 (pure; paths come in as arguments) | `cargo test -p dbb-config`, clippy. Tests: every leaf of `to_value` is in exactly one of `PRESET_KEYS` and `LOCAL_KEYS`; the excluded set equals 2.2; `capture` of the defaults is empty and `capture` then `apply` gives back the preset keys and leaves `dock.pinned`, `monitors`, `start_at_signin`, `glass.mode`, `top_bar.tray` unchanged; the codec round-trips 0 to 300 random bytes and the example of 2.4 decodes; decode accepts upper case, inserted spaces and newlines, a prefix inside a sentence and a trailing backtick, and refuses a bad character, a bad length and 64 KB + 1 of text; import refuses `dbb_preset` 2, a missing name, depth 5 and 201 leaves; `dock.pinned`, `top_bar.enabled` and an unknown key give "ignored" notes and never reach `apply`'s result; out of range clamps with a note; bidi and control characters are stripped from the name; each built-in imports with no notes; `folder`: save, list, rename, delete in a temp dir, slug collision `-2`, a 17 KB file and a non-JSON file are listed as errors, and no temp files are left. |
| 2 | **P3a Shell: glass and dock look** | `crates/dbb-shell/src/{settings_watch.rs, glass_window/look.rs, dock/mod.rs, dock/layout.rs, dock/render.rs, anim/magnify.rs, dock/magnify.rs}` | `glass.blur` and `glass.refraction` in `base_params`; `dock.corner_radius`; the indicator style and colour (the render params get `accent: [f32; 3]`, with today's #3D7BFF as the default until P3b feeds it); `dock.magnify_spread`; `plan` entries for the layout keys of 1.2 | `cargo test -p dbb-shell` (filter by the touched modules), `cargo clippy -p dbb-shell`. Tests: the radius at 0.375 equals `(h * 3 + 4) / 8` for every h in 16..=256; the `dot` and `none` indicator rects; the accent fill keeps orange for attention and the ink in high contrast; the magnify falloff at 2.5 equals today's values; `base_params` with blur 0.5 gives `blur_scale` 0.5 and refraction 2 doubles `lens_disp_rel`, and `flatten` still zeroes the lens; `plan` gives layout for the four dock keys and look for `glass.blur` and `glass.refraction`, and nothing for `dock.bounce`, `motion.*` and `accent.*` |
| 2 | **P4a Settings rows** | `crates/dbb-settings/src/rows.rs` and its tests | The rows of 1.3 with `get` and `set` | `cargo test -p dbb-settings`, clippy. The existing table tests cover the new rows (unique keys, slider ranges equal to the config, choices equal to the enums, each row writes what it reads, a row changes only its key). New: `accent.color` refuses `"blue"` and accepts `"#FF8800"`; `clock.date_format` refuses 33 characters; the gates of `glass.refraction`, `motion.speed` and `dock.magnify_spread`. |
| 3 | **P3b Shell: motion, accent, clock, bounce** | `crates/dbb-shell/src/{anim/animator.rs, dock/ui.rs, app.rs, accent.rs (new; its `mod` line in `main.rs`), popover/mod.rs, menu/style.rs, menu/paint.rs, top_bar/style.rs, top_bar/bars.rs, clock.rs}`, `crates/dbb-win/src/comp/events.rs` | `Animator::set_speed`; `motion.*` in `sync_animations`; `SystemSnapshot::accent`; `accent::resolve`; `App::sync_accent` (popovers, `DockUi`, the top bars; on `ColorValues` too); `accent.highlights` in the plates and menu rows; `clock.date_format`; `dock.bounce`; the hooks in `apply_settings` | `cargo test -p dbb-shell -p dbb-win` (filtered), clippy. Tests (fake clock as the animator's tests): at speed 2 a 200 ms tween ends at 100 ms, a spring settles in about half the frames, and a bounce hop lasts 400 ms; `motion.animations` off jumps to the end and holds no clock; `resolve` of default, system (a value and none) and `#rrggbb`, and high contrast keeping the system highlight; the on-accent ink by luma; `plate_rgba` with highlights; `clock::format_at` with a fixed locale for `"d MMM"`, `"none"` (time only) and a refused picture (default date). No desktop run unless the brief asks for one. |
| 3 | **P4b Presets page** | `crates/dbb-settings/src/{page.rs, presets.rs (new: page state, undo, diff labels; pure), clipboard.rs (new, Windows), app.rs, ui/pages.rs, ui/presets.rs (new: drawing)}`, plus the `mod` lines in `lib.rs` and `main.rs` | 2.9 to 2.11 | `cargo test -p dbb-settings`, clippy. Tests: `Page::Presets` round-trips its arg and index, and `pages_with_rows_and_pages_drawn_by_hand` lists it; `presets.rs`: list order (built-ins, then by name), "In use", undo set by an apply and cleared by a manual change of a preset key but not by `dock.pinned`, the diff labels and value text for a toggle, a slider and a choice, the replace question on a taken name, and preview states (no changes: Apply disabled). Clipboard: a manual check only, because a test would overwrite the owner's clipboard. |

There are no `CREDITS.md` entries: nothing here is learned from another project.

The milestone after wave 3 is run by the coordinator: the workspace tests and clippy, plus one desktop look at the
secondary monitor. That look covers Clear glass and Minimal applied, Undo, and one import from a pasted string.

---

## 4. Risks and open points

- **Default drift.** Sparse presets depend on the defaults. If a later version changes a default, an old preset applies
  the new default for the keys it does not list. Defaults change rarely and the table records them. If one ever must
  change, bump `dbb_preset` to 2 and let the import fill in the old default for version 1.
- **Long strings.** A preset that changes almost everything is about 2.5 K characters, over Discord's 2,000-character
  limit. The copy status warns about it. If it matters, a later version can add deflate (format 2) without breaking
  format 1.
- **`glass.blur` in option B** can only add blur above DWM's floor. The help text says so.
- **`motion.speed`** covers the animator (dock magnify spring, press, bounce, slide, reorder, autohide slide). The
  refraction scheme cross-fade (`glass_window/refraction.rs`, 250 ms) and DWM's own popup transitions are not scaled.
  They are short and not ours to time.
- **`motion.fps_ratio`** (the frame-rate limit per monitor, 2026-12-07) is a local key, in `LOCAL_KEYS`, and an object
  of device names, so `preset::tree` and the settings diff treat `motion.fps_ratio` as one leaf (as
  `top_bar.tray_expanded`). It is not in the release defaults either; its default is half (written as `{}`: the `"*"` appears only when it differs from the code default), which a file without the key gets (owner, 2026-12-08). It is not in the row table: Appearance > Motion
  draws the "Animation frame rate" card from the connected monitors.
- **System accent read** through `UISettings::GetColorValue(UIColorType::Accent)` is untested here [U]. If it fails, the
  default is used and a warning is logged once.
- **Highlights contrast**: the alpha values 0.30 and 0.48 are a taste guess [U: tune on the desktop look]. The ink is
  not changed on a translucent plate.
- The new keys are not added to the shell's right-click menus. The settings window is their only control.
