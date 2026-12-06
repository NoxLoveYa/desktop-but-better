//! Reading and decoding a session's cover on the worker, as a chain of async steps. Every step starts a WinRT call and
//! returns; its completion comes back as the next job, so a player whose thumbnail stream never answers holds up only
//! its own cover. One chain runs per session at a time: a new ask during it only marks it (`flight`), and the chain is
//! started again when it ends; a chain that stalls is cancelled and replaced. An answer of an older chain is dropped by
//! its `seq`.
//!
//! The chain: `OpenReadAsync` → `LoadAsync(MAX_BYTES + 1)` → size cap → hash (a known picture with its sizes stops
//! here) → the bytes are copied into an in-memory stream → `BitmapDecoder` → pixel cap → one
//! `GetSoftwareBitmapTransformedAsync` per missing size → cut the middle out (a square for the small size, the picture's shape for the big one). The decoder reads only the bytes
//! that were hashed, never the player's stream.

use std::sync::mpsc::Sender;
use std::time::Instant;

use windows::{
    Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat,
        BitmapTransform, ColorManagementMode, ExifOrientationMode, SoftwareBitmap,
    },
    Storage::Streams::{
        Buffer, DataReader, DataWriter, IRandomAccessStreamWithContentType as Stream,
        InMemoryRandomAccessStream,
    },
};
use windows_future::{IAsyncInfo, IAsyncOperation};

use super::cover::{
    crop, fnv1a64, pixels_ok, plan, stream_size_ok, todo, with_image, Plan, Want, MAX_BYTES,
};
use super::flight::{cancel_all, canceller, Finish};
use super::jobs::{on_complete, Job, Mta, Read, Res, Size};
use super::session::Tracked;

/// What a step of the chain says about the chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// The answer of an older chain: nothing happened.
    Stale,
    /// The next call is under way.
    Going,
    /// The chain is over, whatever the outcome.
    End,
}

/// The cancel handle of a started call.
type Started = Res<Option<IAsyncInfo>>;

impl Tracked {
    /// Begins a cover read of the held thumbnail reference (a new properties event, or another size wanted), unless one
    /// is running: it is then marked and the chain starts again when it ends. Without a reference the track has no
    /// cover.
    pub(super) fn start_cover(&mut self, want: Want, jobs: &Sender<Job>) {
        if want == Want::default() {
            return;
        }
        let Some(thumb) = self.thumb.clone() else {
            self.cancel_cover();
            self.set_cover(None);
            return;
        };
        let Some(seq) = self.cover.begin(Instant::now()) else {
            return;
        };
        // A chain that stalled is given up on.
        cancel_all(&mut self.cover_ops);
        self.pixels_left = 0;
        let read = Read { id: self.id, seq };
        let started = thumb.OpenReadAsync().and_then(|op| {
            let handle = canceller(&op);
            on_complete(&op, jobs, move |stream| Job::CoverStream { read, stream })?;
            Ok(handle)
        });
        if let Step::End = self.go(started, "open") {
            self.cover.finish(seq);
        }
    }

    /// Gives up on the chain in flight (its answers are stale from now on).
    pub(super) fn cancel_cover(&mut self) {
        cancel_all(&mut self.cover_ops);
        self.cover.reset();
        self.pixels_left = 0;
    }

    /// The chain ended: it is started again when something was asked for meanwhile.
    pub(super) fn end_cover(&mut self, read: Read, want: Want, jobs: &Sender<Job>) {
        self.cover_ops.clear();
        if self.cover.finish(read.seq) == Finish::Again {
            self.start_cover(want, jobs);
        }
    }

    fn current(&self, read: Read) -> bool {
        read.id == self.id && read.seq == self.cover.seq() && self.cover.busy()
    }

    /// Keeps the cancel handle of the call just started, or ends the chain without a cover.
    fn go(&mut self, started: Started, what: &str) -> Step {
        match started {
            Ok(handle) => {
                self.cover_ops.extend(handle);
                Step::Going
            }
            Err(e) => self.no_cover(&format!("{what}: {e}")),
        }
    }

    fn no_cover(&mut self, why: &str) -> Step {
        log::debug!("media: no cover for {}: {why}", self.data.aumid);
        self.set_cover(None);
        Step::End
    }

    /// The picture does not decode (or has a size we refuse): it is not tried again.
    fn bad_picture(&mut self, hash: u64, why: &str) -> Step {
        self.bad_hash = Some(hash);
        self.no_cover(why)
    }

    /// No size of a picture came out: the cover of the track before it must not stay.
    fn drop_stale_cover(&mut self, hash: u64) {
        if self.data.cover.as_ref().is_some_and(|c| c.hash != hash) {
            self.set_cover(None);
        }
    }

    /// The stream is open: load it, at most one byte more than the cap.
    pub(super) fn on_cover_stream(
        &mut self,
        read: Read,
        stream: Res<Stream>,
        jobs: &Sender<Job>,
    ) -> Step {
        if !self.current(read) {
            return Step::Stale;
        }
        self.cover_ops.clear();
        let stream = match stream {
            Ok(s) => s,
            Err(e) => return self.no_cover(&format!("open: {e}")),
        };
        let started = DataReader::CreateDataReader(&stream).and_then(|reader| {
            // One byte past the cap tells a stream of exactly the cap from a longer one.
            let op = reader.LoadAsync((MAX_BYTES + 1) as u32)?;
            let handle = canceller(&op);
            let held = Mta::new(reader);
            on_complete(&op, jobs, move |loaded| Job::CoverBytes {
                read,
                reader: held.get(),
                loaded,
            })?;
            Ok(handle)
        });
        self.go(started, "load")
    }

    /// The bytes are loaded: check the size, hash them and copy what the decoder needs.
    pub(super) fn on_cover_bytes(
        &mut self,
        read: Read,
        reader: DataReader,
        loaded: Res<u32>,
        want: Want,
        jobs: &Sender<Job>,
    ) -> Step {
        if !self.current(read) {
            return Step::Stale;
        }
        self.cover_ops.clear();
        let n = match loaded {
            Ok(n) => n,
            Err(e) => return self.no_cover(&format!("load: {e}")),
        };
        if !stream_size_ok(u64::from(n)) {
            return self.no_cover(&format!("stream of {n} bytes"));
        }
        let mut bytes = vec![0_u8; n as usize];
        if let Err(e) = reader.ReadBytes(&mut bytes) {
            return self.no_cover(&format!("read: {e}"));
        }
        // Everything is here: let go of the player's end of the stream.
        let _ = reader.Close();
        let hash = fnv1a64(&bytes);
        if self.bad_hash == Some(hash) {
            return self.no_cover("a picture that did not decode before");
        }
        if todo(self.data.cover.as_deref(), hash, want).is_empty() {
            return Step::End;
        }
        let started = copy_in(&bytes, read, hash, jobs);
        self.go(started, "copy")
    }

    /// The bytes are in the in-memory stream: start the decoder on it.
    pub(super) fn on_cover_copied(
        &mut self,
        read: Read,
        hash: u64,
        mem: InMemoryRandomAccessStream,
        writer: DataWriter,
        stored: Res<u32>,
        jobs: &Sender<Job>,
    ) -> Step {
        if !self.current(read) {
            return Step::Stale;
        }
        self.cover_ops.clear();
        if let Err(e) = stored {
            return self.no_cover(&format!("copy: {e}"));
        }
        let started: Started = (|| {
            // The writer would close the stream with itself.
            let _ = writer.DetachStream();
            mem.Seek(0)?;
            let op = BitmapDecoder::CreateAsync(&mem)?;
            let handle = canceller(&op);
            on_complete(&op, jobs, move |decoder| Job::CoverDecoder {
                read,
                hash,
                decoder,
            })?;
            Ok(handle)
        })();
        match started {
            Ok(handle) => self.go(Ok(handle), "decoder"),
            Err(e) => self.bad_picture(hash, &format!("decoder: {e}")),
        }
    }

    /// The decoder is ready: check the picture's size and ask for each missing size.
    pub(super) fn on_cover_decoder(
        &mut self,
        read: Read,
        hash: u64,
        decoder: Res<BitmapDecoder>,
        want: Want,
        jobs: &Sender<Job>,
    ) -> Step {
        if !self.current(read) {
            return Step::Stale;
        }
        self.cover_ops.clear();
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
        // The size that comes out is read from the bitmap, not assumed.
        let swapped = oriented_width != width;
        let (ow, oh) = if swapped {
            (height, width)
        } else {
            (width, height)
        };
        let todo = todo(self.data.cover.as_deref(), hash, want);
        self.pixels_left = 0;
        for (size, side) in [(Size::Small, todo.small), (Size::Big, todo.big)] {
            let Some(side) = side else { continue };
            let Some(plan) = plan(ow, oh, side, size == Size::Small) else {
                continue;
            };
            let asked = if swapped {
                (plan.scaled.1, plan.scaled.0)
            } else {
                plan.scaled
            };
            let started = scaled(&decoder, asked).and_then(|op| {
                let handle = canceller(&op);
                on_complete(&op, jobs, move |bitmap| Job::CoverPixels {
                    read,
                    hash,
                    size,
                    plan,
                    bitmap,
                })?;
                Ok(handle)
            });
            match started {
                Ok(handle) => {
                    self.cover_ops.extend(handle);
                    self.pixels_left += 1;
                }
                // The other size is still asked for, and the picture is not blamed: it decoded.
                Err(e) => log::debug!("media: cover of {}: scale {size:?}: {e}", self.data.aumid),
            }
        }
        if self.pixels_left == 0 {
            self.drop_stale_cover(hash);
            return Step::End;
        }
        Step::Going
    }

    /// One size decoded: it joins the cover of this picture. A size that failed leaves the other one as it is.
    pub(super) fn on_cover_pixels(
        &mut self,
        read: Read,
        hash: u64,
        size: Size,
        plan: Plan,
        bitmap: Res<SoftwareBitmap>,
        want: Want,
    ) -> Step {
        if !self.current(read) {
            return Step::Stale;
        }
        self.pixels_left = self.pixels_left.saturating_sub(1);
        if size == Size::Big && want.big.is_none() {
            // The popover closed while it decoded: nothing wants the large image any more.
        } else {
            let image = bitmap
                .and_then(|b| bgra_of(&b))
                .ok()
                .and_then(|(bgra, w, h)| crop(&bgra, w, h, &plan));
            match image {
                Some(image) => {
                    let small = size == Size::Small;
                    let cover = with_image(
                        self.data.cover.as_deref(),
                        hash,
                        small,
                        (image, plan.source),
                    );
                    self.set_cover(Some(cover));
                }
                None => log::debug!("media: cover of {}: no {size:?} pixels", self.data.aumid),
            }
        }
        if self.pixels_left > 0 {
            return Step::Going;
        }
        self.drop_stale_cover(hash);
        Step::End
    }
}

/// Copies `bytes` into a new in-memory stream (the store is async, in-process).
fn copy_in(bytes: &[u8], read: Read, hash: u64, jobs: &Sender<Job>) -> Started {
    let mem = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&mem)?;
    writer.WriteBytes(bytes)?;
    let op = writer.StoreAsync()?;
    let handle = canceller(&op);
    let held = Mta::new((mem, writer));
    on_complete(&op, jobs, move |stored| {
        let (mem, writer) = held.get();
        Job::CoverCopied {
            read,
            hash,
            mem,
            writer,
            stored,
        }
    })?;
    Ok(handle)
}

/// The decoder's pixels scaled to `(width, height)` with the Fant filter, premultiplied BGRA in sRGB, EXIF orientation
/// applied.
fn scaled(
    decoder: &BitmapDecoder,
    (width, height): (u32, u32),
) -> windows::core::Result<IAsyncOperation<SoftwareBitmap>> {
    let transform = BitmapTransform::new()?;
    transform.SetScaledWidth(width)?;
    transform.SetScaledHeight(height)?;
    transform.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    decoder.GetSoftwareBitmapTransformedAsync(
        BitmapPixelFormat::Bgra8,
        BitmapAlphaMode::Premultiplied,
        &transform,
        ExifOrientationMode::RespectExifOrientation,
        ColorManagementMode::ColorManageToSRgb,
    )
}

/// The pixels of a decoded bitmap with its own width and height, tightly packed BGRA. The bitmap is in this process and
/// the copy is local: nothing waits on another one.
fn bgra_of(bitmap: &SoftwareBitmap) -> windows::core::Result<(Vec<u8>, u32, u32)> {
    let invalid = || windows::core::Error::from(windows::Win32::Foundation::E_INVALIDARG);
    let width = u32::try_from(bitmap.PixelWidth()?).map_err(|_| invalid())?;
    let height = u32::try_from(bitmap.PixelHeight()?).map_err(|_| invalid())?;
    if !pixels_ok(width, height) {
        return Err(invalid());
    }
    let len = width * height * 4;
    let buffer = Buffer::Create(len)?;
    buffer.SetLength(len)?;
    bitmap.CopyToBuffer(&buffer)?;
    if buffer.Length()? != len {
        return Err(invalid());
    }
    let mut bytes = vec![0_u8; len as usize];
    DataReader::FromBuffer(&buffer)?.ReadBytes(&mut bytes)?;
    Ok((bytes, width, height))
}
