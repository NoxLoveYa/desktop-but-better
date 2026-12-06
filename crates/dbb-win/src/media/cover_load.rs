//! Reading and decoding a session's cover on the worker, as a chain of async steps. Every step starts a WinRT call and
//! returns; its completion comes back as the next job, so a player whose thumbnail stream never answers holds up only
//! its own cover. Stale answers (a newer read began) are dropped by their `seq`.
//!
//! The chain: `OpenReadAsync` → size cap → `LoadAsync` → hash (a known picture with its sizes stops here) →
//! `BitmapDecoder` → pixel cap → one `GetPixelDataTransformedAsync` per missing size → letterbox into a square.

use std::sync::mpsc::Sender;

use windows::{
    Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat,
        BitmapTransform, ColorManagementMode, ExifOrientationMode, PixelDataProvider,
    },
    Storage::Streams::{DataReader, IRandomAccessStreamWithContentType as Stream},
};

use super::cover::{fit, fnv1a64, letterbox, pixels_ok, stream_size_ok, todo, with_image, Want};
use super::jobs::{on_complete, Job, Mta, Read, Res, Size};
use super::session::Tracked;

impl Tracked {
    /// Begins a cover read of the held thumbnail reference (a new properties event, or another size wanted). Without a
    /// reference the track has no cover.
    pub(super) fn start_cover(&mut self, want: Want, jobs: &Sender<Job>) {
        self.cover_seq += 1;
        if want == Want::default() {
            return;
        }
        let read = Read {
            id: self.id,
            seq: self.cover_seq,
        };
        let Some(thumb) = self.thumb.clone() else {
            self.set_cover(None);
            return;
        };
        let started = thumb
            .OpenReadAsync()
            .and_then(|op| on_complete(&op, jobs, move |stream| Job::CoverStream { read, stream }));
        if let Err(e) = started {
            log::debug!("media: cover of {}: open: {e}", self.data.aumid);
            self.set_cover(None);
        }
    }

    fn current(&self, read: Read) -> bool {
        read.id == self.id && read.seq == self.cover_seq
    }

    fn no_cover(&mut self, why: &str) -> bool {
        log::debug!("media: no cover for {}: {why}", self.data.aumid);
        self.set_cover(None)
    }

    /// The stream is open: check its size and load it. `true` when the published state changed.
    pub(super) fn on_cover_stream(
        &mut self,
        read: Read,
        stream: Res<Stream>,
        jobs: &Sender<Job>,
    ) -> bool {
        if !self.current(read) {
            return false;
        }
        let stream = match stream {
            Ok(s) => s,
            Err(e) => return self.no_cover(&format!("open: {e}")),
        };
        let size = stream.Size().unwrap_or(0);
        if !stream_size_ok(size) {
            return self.no_cover(&format!("stream of {size} bytes"));
        }
        let started = (|| -> windows::core::Result<()> {
            let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
            let op = reader.LoadAsync(size as u32)?;
            let held = Mta::new((stream.clone(), reader));
            on_complete(&op, jobs, move |loaded| {
                let (stream, reader) = held.get();
                Job::CoverBytes {
                    read,
                    stream,
                    reader,
                    loaded,
                }
            })
        })();
        match started {
            Ok(()) => false,
            Err(e) => self.no_cover(&format!("load: {e}")),
        }
    }

    /// The bytes are loaded: hash them and decode what is missing.
    pub(super) fn on_cover_bytes(
        &mut self,
        read: Read,
        stream: Stream,
        reader: DataReader,
        loaded: Res<u32>,
        want: Want,
        jobs: &Sender<Job>,
    ) -> bool {
        if !self.current(read) {
            return false;
        }
        let hash = match loaded.and_then(|n| {
            let mut bytes = vec![0_u8; n as usize];
            reader.ReadBytes(&mut bytes)?;
            Ok(fnv1a64(&bytes))
        }) {
            Ok(h) => h,
            Err(e) => return self.no_cover(&format!("read: {e}")),
        };
        if self.bad_hash == Some(hash) {
            return self.no_cover("a picture that did not decode before");
        }
        if todo(self.data.cover.as_deref(), hash, want).is_empty() {
            return false;
        }
        let started = stream
            .Seek(0)
            .and_then(|()| BitmapDecoder::CreateAsync(&stream))
            .and_then(|op| {
                on_complete(&op, jobs, move |decoder| Job::CoverDecoder {
                    read,
                    hash,
                    decoder,
                })
            });
        match started {
            Ok(()) => false,
            Err(e) => self.bad_picture(hash, &format!("decoder: {e}")),
        }
    }

    fn bad_picture(&mut self, hash: u64, why: &str) -> bool {
        self.bad_hash = Some(hash);
        self.no_cover(why)
    }

    /// The decoder is ready: check the picture's size and ask for each missing size.
    pub(super) fn on_cover_decoder(
        &mut self,
        read: Read,
        hash: u64,
        decoder: Res<BitmapDecoder>,
        want: Want,
        jobs: &Sender<Job>,
    ) -> bool {
        if !self.current(read) {
            return false;
        }
        let decoder = match decoder {
            Ok(d) => d,
            Err(e) => return self.bad_picture(hash, &format!("decode: {e}")),
        };
        let dims = (|| {
            Ok::<_, windows::core::Error>((
                decoder.PixelWidth()?,
                decoder.PixelHeight()?,
                decoder.OrientedPixelWidth()?,
            ))
        })();
        let (width, height, oriented_width) = match dims {
            Ok(d) => d,
            Err(e) => return self.bad_picture(hash, &format!("size: {e}")),
        };
        if !pixels_ok(width, height) {
            return self.bad_picture(hash, &format!("{width}x{height} pixels"));
        }
        // A rotation by a quarter turn swaps the picture's sides; the scaling is asked for in the stored orientation [U].
        let swapped = oriented_width != width;
        let (ow, oh) = if swapped {
            (height, width)
        } else {
            (width, height)
        };
        let todo = todo(self.data.cover.as_deref(), hash, want);
        for (size, side) in [(Size::Small, todo.small), (Size::Big, todo.big)] {
            let Some(side) = side else { continue };
            let Some(fitted) = fit(ow, oh, side) else {
                continue;
            };
            let asked = if swapped {
                (fitted.1, fitted.0)
            } else {
                fitted
            };
            let started = pixels(&decoder, asked).and_then(|op| {
                on_complete(&op, jobs, move |pixels| Job::CoverPixels {
                    read,
                    hash,
                    size,
                    side,
                    fitted,
                    pixels,
                })
            });
            if let Err(e) = started {
                return self.bad_picture(hash, &format!("scale: {e}"));
            }
        }
        false
    }

    /// One size decoded: it joins the cover of this picture.
    pub(super) fn on_cover_pixels(
        &mut self,
        read: Read,
        hash: u64,
        size: Size,
        side: u32,
        fitted: (u32, u32),
        pixels: Res<PixelDataProvider>,
    ) -> bool {
        if !self.current(read) {
            return false;
        }
        let image = pixels
            .and_then(|p| p.DetachPixelData())
            .ok()
            .and_then(|bgra| letterbox(&bgra, fitted.0, fitted.1, side));
        let Some(image) = image else {
            return self.bad_picture(hash, "pixels");
        };
        let cover = with_image(self.data.cover.as_deref(), hash, size == Size::Small, image);
        self.set_cover(Some(cover))
    }
}

/// The decoder's pixels scaled to `(width, height)` with the Fant filter, premultiplied BGRA in sRGB, EXIF orientation
/// applied.
fn pixels(
    decoder: &BitmapDecoder,
    (width, height): (u32, u32),
) -> windows::core::Result<windows_future::IAsyncOperation<PixelDataProvider>> {
    let transform = BitmapTransform::new()?;
    transform.SetScaledWidth(width)?;
    transform.SetScaledHeight(height)?;
    transform.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    decoder.GetPixelDataTransformedAsync(
        BitmapPixelFormat::Bgra8,
        BitmapAlphaMode::Premultiplied,
        &transform,
        ExifOrientationMode::RespectExifOrientation,
        ColorManagementMode::ColorManageToSRgb,
    )
}
