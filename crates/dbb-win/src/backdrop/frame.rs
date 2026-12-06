//! The frames a backdrop source delivers: CPU pixels or a slot of the shared GPU ring.

use super::{geometry::Region, share::GpuFrame};

/// The pixels of a frame: in CPU memory (uploaded with `write_texture`) or in a slot of the shared
/// GPU ring (never touched by the CPU).
#[derive(Debug)]
pub enum FrameData {
    /// BGRA, tightly packed (`region.w * region.h * 4` bytes), alpha 255.
    Cpu(Vec<u8>),
    /// A slot of the shared ring: copy from [`GpuFrame::texture`] after
    /// [`GpuFrame::wait_for_capture`].
    Gpu(GpuFrame),
}

/// One delivered backdrop: `region` of the virtual desktop. Pixels outside the monitor repeat its
/// edge (on the CPU for [`FrameData::Cpu`], by the copy plan for [`FrameData::Gpu`]).
#[derive(Debug)]
#[non_exhaustive]
pub struct BackdropFrame {
    /// What the pixels cover.
    pub region: Region,
    /// The pixels.
    pub data: FrameData,
    /// When the OS composed the frame, in [`clock::qpc_100ns`](crate::clock::qpc_100ns) units; 0
    /// when the source cannot tell.
    pub captured_at: i64,
    /// Counts the frames of this source, from 1.
    pub seq: u64,
}

impl BackdropFrame {
    /// A CPU frame. `bgra` must be `region.pixels() * 4` bytes.
    pub fn new(region: Region, bgra: Vec<u8>, captured_at: i64, seq: u64) -> Self {
        debug_assert_eq!(bgra.len() as u64, region.pixels() * 4);
        Self {
            region,
            data: FrameData::Cpu(bgra),
            captured_at,
            seq,
        }
    }

    /// A GPU frame; its sequence number is the ring's.
    pub fn gpu(region: Region, frame: GpuFrame, captured_at: i64) -> Self {
        let seq = frame.seq;
        Self {
            region,
            data: FrameData::Gpu(frame),
            captured_at,
            seq,
        }
    }

    /// The CPU pixels; empty for a GPU frame.
    pub fn bgra(&self) -> &[u8] {
        match &self.data {
            FrameData::Cpu(b) => b,
            FrameData::Gpu(_) => &[],
        }
    }

    /// The CPU buffer, to give back to the source for reuse; `None` for a GPU frame.
    pub fn into_bgra(self) -> Option<Vec<u8>> {
        match self.data {
            FrameData::Cpu(b) => Some(b),
            FrameData::Gpu(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cpu_frame_keeps_its_pixels_and_gives_them_back() {
        let region = Region {
            x: -4,
            y: 0,
            w: 2,
            h: 1,
        };
        let frame = BackdropFrame::new(region, vec![1, 2, 3, 255, 4, 5, 6, 255], 99, 7);
        assert_eq!(
            (frame.seq, frame.captured_at, frame.region),
            (7, 99, region)
        );
        assert_eq!(frame.bgra().len(), 8);
        assert_eq!(frame.into_bgra().map(|b| b[0]), Some(1));
    }
}
