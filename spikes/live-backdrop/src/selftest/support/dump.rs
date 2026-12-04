//! Writes a BGRA buffer as a 24-bit BMP, for the pictures in `out/` (no image crate needed).

use std::{fs, io, path::Path};

/// 24-bit bottom-up BMP bytes of a BGRA image.
pub fn bmp_bytes(w: u32, h: u32, bgra: &[u8]) -> Vec<u8> {
    assert_eq!(bgra.len() as u64, u64::from(w) * u64::from(h) * 4);
    let row = (w as usize * 3).next_multiple_of(4);
    let data_size = row * h as usize;
    let mut out = Vec::with_capacity(54 + data_size);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + data_size) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(data_size as u32).to_le_bytes());
    out.extend_from_slice(&[0; 16]);
    for y in (0..h as usize).rev() {
        let start = out.len();
        for px in bgra[y * w as usize * 4..][..w as usize * 4].as_chunks::<4>().0 {
            out.extend_from_slice(&px[..3]);
        }
        out.resize(start + row, 0);
    }
    out
}

pub fn write_bmp(path: &Path, w: u32, h: u32, bgra: &[u8]) -> io::Result<()> {
    fs::write(path, bmp_bytes(w, h, bgra))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_and_rows() {
        // 3x2 image: rows are padded to a multiple of 4 bytes (9 -> 12).
        let bgra: Vec<u8> = (0..6u8).flat_map(|i| [i, i + 1, i + 2, 255]).collect();
        let bmp = bmp_bytes(3, 2, &bgra);
        assert_eq!(&bmp[..2], b"BM");
        assert_eq!(bmp.len(), 54 + 12 * 2);
        assert_eq!(u32::from_le_bytes(bmp[2..6].try_into().unwrap()) as usize, bmp.len());
        assert_eq!(i32::from_le_bytes(bmp[18..22].try_into().unwrap()), 3);
        assert_eq!(i32::from_le_bytes(bmp[22..26].try_into().unwrap()), 2);
        // Bottom-up: the first stored row is the last image row (pixels 3, 4, 5).
        assert_eq!(&bmp[54..57], &[3, 4, 5]);
        assert_eq!(&bmp[54 + 12..54 + 15], &[0, 1, 2]);
    }
}
