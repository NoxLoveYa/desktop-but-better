//! The text rasters of one open of the panel (`docs/start-launcher.md` 8.2.4): every title, detail and header is an
//! image from GDI; the panel keeps the rendered ones (at most [`CAP`], the one used longest ago goes first), so a
//! keystroke that keeps a row costs no new raster and the window finds the same pixels again.

use std::collections::HashMap;
use std::sync::Arc;

use dbb_win::text::{self, TextStyle, Weight};

/// Most rendered texts kept.
pub(super) const CAP: usize = 256;

/// A text as pixels: straight RGBA, white with the coverage as alpha.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Raster {
    pub rgba: Vec<u8>,
    pub size: [u32; 2],
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    text: String,
    px: u32,
    weight: Weight,
    max_width: Option<u32>,
}

/// How a text becomes pixels (GDI in the shell; a fake in tests).
type Render = fn(&str, TextStyle) -> Option<Raster>;

fn gdi(s: &str, style: TextStyle) -> Option<Raster> {
    match text::rasterize(s, style) {
        Ok(img) => Some(Raster {
            rgba: img.rgba,
            size: img.size,
        }),
        Err(e) => {
            log::debug!("launcher: text not rendered: {e}");
            None
        }
    }
}

pub(super) struct Texts {
    render: Render,
    map: HashMap<Key, (u64, Arc<Raster>)>,
    tick: u64,
}

impl Texts {
    pub(super) fn new() -> Self {
        Self::with(gdi)
    }

    pub(super) fn with(render: Render) -> Self {
        Self {
            render,
            map: HashMap::new(),
            tick: 0,
        }
    }

    /// `s` in `style` as pixels: the kept ones, else a new raster. `None` when GDI refuses or `s` is empty.
    pub(super) fn get(&mut self, s: &str, style: TextStyle) -> Option<Arc<Raster>> {
        if s.is_empty() {
            return None;
        }
        self.tick += 1;
        let key = Key {
            text: s.to_owned(),
            px: style.px,
            weight: style.weight,
            max_width: style.max_width,
        };
        if let Some((used, raster)) = self.map.get_mut(&key) {
            *used = self.tick;
            return Some(Arc::clone(raster));
        }
        let raster = Arc::new((self.render)(s, style)?);
        if self.map.len() >= CAP {
            let oldest = self.map.iter().min_by_key(|(_, (used, _))| *used);
            if let Some(k) = oldest.map(|(k, _)| k.clone()) {
                self.map.remove(&k);
            }
        }
        self.map.insert(key, (self.tick, Arc::clone(&raster)));
        Some(raster)
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.map.len()
    }
}

/// The width of `s` in `style`, in pixels (a rough guess when GDI refuses).
pub(super) fn width(s: &str, style: TextStyle) -> i32 {
    match text::measure(s, style) {
        Ok(m) => m.size[0] as i32,
        Err(_) => s.chars().count() as i32 * style.px as i32 / 2,
    }
}

#[cfg(test)]
mod tests;
