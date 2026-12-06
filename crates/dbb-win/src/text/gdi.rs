//! The GDI side of a label: owned handles, the font, and the memory DC that measures and draws (one at a time).

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, MutexGuard, PoisonError},
};

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::SIZE,
        Graphics::Gdi::{
            CreateCompatibleDC, CreateFontW, DeleteDC, DeleteObject, GetTextExtentExPointW,
            GetTextExtentPoint32W, SelectObject, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
            DEFAULT_PITCH, FF_DONTCARE, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS,
        },
    },
};

use super::{
    mono_available, mono_family, Face, TextError, TextMetrics, TextStyle, Weight,
    FONT_QUALITY_NATURAL, MAX_PX,
};

/// A device context, deleted on drop.
pub(super) struct Dc(pub(super) HDC);

impl Drop for Dc {
    fn drop(&mut self) {
        // SAFETY: the DC was created by `Context::new` and is deleted once, after the objects
        // selected into it were selected out (`Selection` drops first).
        let _ = unsafe { DeleteDC(self.0) };
    }
}

/// A GDI object (font or bitmap), deleted on drop.
pub(super) struct Owned(pub(super) HGDIOBJ);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the object was created by this module, is not selected into a DC any more
        // (`Selection` drops first) and is deleted once.
        let _ = unsafe { DeleteObject(self.0) };
    }
}

/// An object selected into a DC; selects the previous one back on drop.
pub(super) struct Selection {
    dc: HDC,
    previous: HGDIOBJ,
}

impl Selection {
    pub(super) fn select(dc: HDC, object: HGDIOBJ) -> Self {
        // SAFETY: `dc` and `object` are valid handles that outlive the selection (the guards
        // are declared in an order that drops this one first).
        let previous = unsafe { SelectObject(dc, object) };
        Self { dc, previous }
    }
}

impl Drop for Selection {
    fn drop(&mut self) {
        // SAFETY: puts back the object `select` replaced, in the DC it was selected into.
        unsafe { SelectObject(self.dc, self.previous) };
    }
}

/// One GDI font of `family` at `px` pixels of em height.
pub(super) fn create_font_in(family: PCWSTR, weight: Weight, px: u32) -> Option<Owned> {
    // SAFETY: a plain GDI call; `family` is a NUL-terminated string that lives through it.
    let font: HFONT = unsafe {
        CreateFontW(
            -(px.min(MAX_PX) as i32),
            0,
            0,
            0,
            weight.gdi(),
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            FONT_QUALITY_NATURAL,
            u32::from(DEFAULT_PITCH.0) | u32::from(FF_DONTCARE.0),
            family,
        )
    };
    (!font.is_invalid()).then(|| Owned(font.into()))
}

/// Creates the label font: the bundled JetBrainsMono Nerd Font Mono at `px` pixels of em height, else Segoe UI, else
/// the system's default face at the same height, so a label still follows the layout.
pub(super) fn create_font(px: u32, weight: Weight) -> Option<(Owned, Face)> {
    let mono = mono_available().then(|| (mono_family(weight), Face::JetBrainsMono));
    let faces = mono.into_iter().chain([
        (w!("Segoe UI"), Face::SegoeUi),
        (w!(""), Face::SystemDefault),
    ]);
    for (family, which) in faces {
        if let Some(font) = create_font_in(family, weight, px) {
            return Some((font, which));
        }
    }
    None
}

/// A memory DC with the label font selected, made once per font and kept (see [`State`]).
struct Cached {
    px: u32,
    weight: Weight,
    face: Face,
    // Field order is drop order: the selection first, then the font, then the DC.
    _font_selected: Selection,
    _font: Owned,
    dc: Dc,
}

/// Most fonts (each with its DC) kept: the shell draws a handful of sizes and weights.
const MAX_FONTS: usize = 8;
/// Most measures kept; the memo is emptied when it is full.
const MAX_MEASURES: usize = 512;
/// A line longer than this (UTF-8 bytes) is measured every time, not remembered.
const MAX_MEMO_TEXT: usize = 256;

/// What a measure depends on: the width limit and the font, not the shadow.
type MeasureKey = (u32, Weight, Option<u32>);

/// What the process keeps between two text calls, under [`GDI_TEXT`]: the fonts with their DCs (the least recently used
/// leaves when a ninth is needed) and the sizes that [`measure`](super::measure) found.
pub(super) struct State {
    /// Least recently used first.
    fonts: Vec<Cached>,
    measures: HashMap<MeasureKey, HashMap<String, TextMetrics>>,
    measured: usize,
}

// SAFETY: the handles in `fonts` are plain GDI handles of memory DCs and fonts: not tied to the thread that made them, and
// every use of them is under the mutex that holds this state.
unsafe impl Send for State {}

impl State {
    /// How many fonts and measures are kept.
    #[cfg(test)]
    pub(super) fn sizes(&self) -> (usize, usize) {
        (self.fonts.len(), self.measured)
    }

    /// The size [`super::measure`] found for `text` in `style` before.
    pub(super) fn measure_of(&self, text: &str, style: &TextStyle) -> Option<TextMetrics> {
        self.measures
            .get(&(style.px, style.weight, style.max_width))?
            .get(text)
            .copied()
    }

    /// The index of the font for `style`, made when there is none (and the oldest one is deleted when the cache is full).
    fn font_for(&mut self, style: &TextStyle) -> Result<usize, TextError> {
        if let Some(at) = self
            .fonts
            .iter()
            .position(|c| c.px == style.px && c.weight == style.weight)
        {
            let used = self.fonts.remove(at);
            self.fonts.push(used);
            return Ok(self.fonts.len() - 1);
        }
        // SAFETY: a plain GDI call; a null handle is checked just below.
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            return Err(TextError::Gdi);
        }
        let dc = Dc(dc);
        let (font, face) = create_font(style.px, style.weight).ok_or(TextError::NoFont)?;
        if self.fonts.len() >= MAX_FONTS {
            self.fonts.remove(0);
        }
        self.fonts.push(Cached {
            px: style.px,
            weight: style.weight,
            face,
            _font_selected: Selection::select(dc.0, font.0),
            _font: font,
            dc,
        });
        Ok(self.fonts.len() - 1)
    }
}

/// One text context at a time in the whole process. GDI measures wrongly when two threads realise and delete fonts of
/// the same size at once: measured on this crate's own tests (16 threads, `GetTextExtentPoint32W` on a fresh DC),
/// about 1 process in 3 gave a 10-digit line at 13 px a width of 4168 px (8 px per digit when asked again) while a
/// lock around only the creation of the font and DC did not help, and a lock around the whole life of the context
/// gave none in 40 processes. The lock now also guards the kept fonts and DCs (a font is made and deleted once, not
/// once per call), so a context holds it for as long as it lives.
static GDI_TEXT: LazyLock<Mutex<State>> = LazyLock::new(|| {
    Mutex::new(State {
        fonts: Vec::new(),
        measures: HashMap::new(),
        measured: 0,
    })
});

/// Takes [`GDI_TEXT`]. A panic while holding the lock leaves nothing half-done in the state: take it back.
pub(super) fn lock() -> MutexGuard<'static, State> {
    GDI_TEXT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The kept DC of a font, selected for one call: measures text and draws it. Holds the lock of [`GDI_TEXT`].
pub(super) struct Context {
    pub(super) dc: HDC,
    pub(super) face: Face,
    state: MutexGuard<'static, State>,
}

impl Context {
    pub(super) fn new(style: &TextStyle) -> Result<Self, TextError> {
        Self::open(lock(), style)
    }

    /// Like [`new`](Self::new), with the lock already taken (to look in the memo first).
    pub(super) fn open(
        mut state: MutexGuard<'static, State>,
        style: &TextStyle,
    ) -> Result<Self, TextError> {
        if style.px == 0 {
            return Err(TextError::Empty);
        }
        let at = state.font_for(style)?;
        let (dc, face) = (state.fonts[at].dc.0, state.fonts[at].face);
        Ok(Self { dc, face, state })
    }

    /// Remembers the size `text` has in `style`, for [`State::measure_of`].
    pub(super) fn remember(&mut self, text: &str, style: &TextStyle, metrics: TextMetrics) {
        if text.len() > MAX_MEMO_TEXT {
            return;
        }
        let state = &mut *self.state;
        if state.measured >= MAX_MEASURES {
            state.measures.clear();
            state.measured = 0;
        }
        let by_text = state
            .measures
            .entry((style.px, style.weight, style.max_width))
            .or_default();
        if by_text.insert(text.to_owned(), metrics).is_none() {
            state.measured += 1;
        }
    }

    /// The advance width and the height of `wide` in the selected font.
    pub(super) fn extent(&self, wide: &[u16]) -> Result<SIZE, TextError> {
        let mut extent = SIZE::default();
        // SAFETY: `wide` and `extent` are live; the call reads the string and writes the extent.
        if unsafe { GetTextExtentPoint32W(self.dc, wide, &mut extent) }.as_bool() && extent.cx > 0 {
            Ok(extent)
        } else {
            Err(TextError::Gdi)
        }
    }

    /// How many UTF-16 units of `wide` fit in `room` pixels.
    pub(super) fn fit(&self, wide: &[u16], room: i32) -> Result<usize, TextError> {
        let mut fit = 0i32;
        let mut extent = SIZE::default();
        let len = i32::try_from(wide.len()).map_err(|_| TextError::Gdi)?;
        // SAFETY: `wide` (`len` units, no terminator needed because the count is given), `fit`
        // and `extent` are live; the call reads the string and writes the count that fits and
        // the extent of those units.
        let ok = unsafe {
            GetTextExtentExPointW(
                self.dc,
                PCWSTR(wide.as_ptr()),
                len,
                room,
                Some(&mut fit),
                None,
                &mut extent,
            )
        };
        if ok.as_bool() {
            Ok(usize::try_from(fit).unwrap_or(0).min(wide.len()))
        } else {
            Err(TextError::Gdi)
        }
    }
}
