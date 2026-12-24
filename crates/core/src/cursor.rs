//! Mouse pointers: `.cur` files and the first picture of animated `.ani` files.
use crate::pac::{u16_at, u32_at};

pub struct Cursor {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub hot: (u32, u32),
}

/// Data of the first chunk with this id, looking into lists.
fn chunk<'a>(mut b: &'a [u8], id: &[u8; 4]) -> Option<&'a [u8]> {
    while b.len() >= 8 {
        let n = u32_at(b, 4)? as usize;
        let d = b.get(8..8usize.checked_add(n)?)?;
        if &b[..4] == id {
            return Some(d);
        }
        if &b[..4] == b"LIST"
            && let Some(r) = chunk(d.get(4..)?, id)
        {
            return Some(r);
        }
        b = b.get(8 + n + (n & 1)..).unwrap_or(&[]);
    }
    None
}

pub fn parse(b: &[u8]) -> Option<Cursor> {
    let bytes = if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"ACON") {
        chunk(&b[12..], b"icon")?
    } else {
        b
    };
    if u16_at(bytes, 0)? != 0 || !matches!(u16_at(bytes, 2)?, 1 | 2) || u16_at(bytes, 4)? == 0 {
        return None;
    }
    let hot = (u16_at(bytes, 10)? as u32, u16_at(bytes, 12)? as u32);
    let data = bytes.get(u32_at(bytes, 18)? as usize..)?;
    let (head, width, height, bits) = (
        u32_at(data, 0)? as usize,
        u32_at(data, 4)?,
        u32_at(data, 8)? / 2,
        u16_at(data, 14)? as usize,
    );
    if head < 40
        || !(1..=256).contains(&width)
        || !(1..=256).contains(&height)
        || !matches!(bits, 1 | 4 | 8 | 24 | 32)
    {
        return None;
    }
    let (w, h) = (width as usize, height as usize);
    let colors = if bits > 8 {
        0
    } else {
        match u32_at(data, 32)? as usize {
            0 => 1 << bits,
            n => n.min(256),
        }
    };
    let (palette, d) = data.get(head..)?.split_at_checked(colors * 4)?;
    let (row, mask_row) = ((w * bits).div_ceil(32) * 4, w.div_ceil(32) * 4);
    let (px, mask) = d.split_at_checked(row * h)?;
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in (0..h).rev() {
        for x in 0..w {
            let rows = match bits {
                24 | 32 => px.get(y * row + x * bits / 8..)?.get(..3)?,
                _ => {
                    let v =
                        px[y * row + x * bits / 8] >> (8 - bits - x * bits % 8) & ((1u16 << bits) - 1) as u8;
                    palette.get(v as usize * 4..)?.get(..3)?
                }
            };
            let clear = mask
                .get(y * mask_row + x / 8)
                .is_some_and(|m| m >> (7 - x % 8) & 1 != 0);
            rgba.extend([
                rows[2],
                rows[1],
                rows[0],
                if bits == 32 {
                    px[y * row + x * 4 + 3]
                } else if clear {
                    0
                } else {
                    255
                },
            ]);
        }
    }
    // Old 32-bit pointers leave alpha empty and use the mask.
    if bits == 32 && rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
        for (i, p) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i % w, h - 1 - i / w);
            p[3] = if mask
                .get(y * mask_row + x / 8)
                .is_some_and(|m| m >> (7 - x % 8) & 1 != 0)
            {
                0
            } else {
                255
            };
        }
    }
    Some(Cursor {
        width,
        height,
        rgba,
        hot: (hot.0.min(width - 1), hot.1.min(height - 1)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_colours_in_an_animation() {
        let mut c = vec![
            0u8, 0, 2, 0, 1, 0, 2, 2, 0, 0, 1, 0, 1, 0, 64, 0, 0, 0, 22, 0, 0, 0,
        ];
        for v in [40u32, 2, 4, 1 | 1 << 16, 0, 0, 0, 0, 0, 0] {
            c.extend(v.to_le_bytes())
        }
        c.extend([0, 0, 0, 0, 10, 20, 30, 0]); // palette
        c.extend([0x40, 0, 0, 0, 0x80, 0, 0, 0]); // pixels, bottom row first
        c.extend([0x80, 0, 0, 0, 0, 0, 0, 0]); // mask
        let mut a = b"RIFF\0\0\0\0ACONLIST".to_vec();
        a.extend((c.len() as u32 + 12).to_le_bytes());
        a.extend(b"framicon");
        a.extend((c.len() as u32).to_le_bytes());
        a.extend(&c);
        for d in [&c, &a] {
            let c = parse(d).unwrap();
            assert_eq!((c.width, c.height, c.hot), (2, 2, (1, 1)));
            assert_eq!(
                c.rgba,
                [30, 20, 10, 255, 0, 0, 0, 255, 0, 0, 0, 0, 30, 20, 10, 255]
            );
        }
        for n in 0..c.len() {
            parse(&c[..n]);
        }
    }
}
