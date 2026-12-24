//! PGD images: `GE ` (full image) and `PGD3` (XOR difference against a base image).
use crate::pac::{u16_at, u32_at};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Image {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Logical canvas size stored in the header.
    pub canvas: (u32, u32),
    /// Whether the source carries an alpha channel.
    pub alpha: bool,
    /// Tightly packed BGRA8.
    pub bgra: Vec<u8>,
}

#[derive(Debug, PartialEq)]
pub enum Error {
    Truncated,
    Unsupported(&'static str),
    MissingBase(String),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Truncated => f.write_str("truncated image"),
            Error::Unsupported(s) => write!(f, "unsupported image: {s}"),
            Error::MissingBase(s) => write!(f, "missing base image {s}"),
        }
    }
}
impl std::error::Error for Error {}

fn unlz(src: &[u8], size: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(size);
    let mut at = 0;
    let mut ctl = 1u32;
    while out.len() < size {
        if ctl == 1 {
            ctl = *src.get(at)? as u32 | 0x100;
            at += 1;
        }
        if ctl & 1 != 0 {
            let w = u16_at(src, at)? as usize;
            at += 2;
            let mut n = w & 7;
            if w & 8 == 0 {
                n = n << 8 | *src.get(at)? as usize;
                at += 1;
            }
            let n = (n + 4).min(size - out.len());
            let start = out.len().checked_sub(w >> 4).filter(|&s| s < out.len())?;
            let dist = w >> 4;
            if dist >= n {
                out.extend_from_within(start..start + n);
            } else {
                for i in start..start + n {
                    let b = out[i];
                    out.push(b);
                }
            }
        } else {
            let n = *src.get(at)? as usize;
            at += 1;
            let n2 = n.min(size - out.len());
            out.extend_from_slice(src.get(at..at + n2)?);
            at += n;
        }
        ctl >>= 1;
    }
    Some(out)
}

/// Undoes the per-row delta filters. `data` = one filter byte per row, then pixels.
fn unfilter(data: &[u8], w: usize, h: usize, channels: usize) -> Option<Vec<u8>> {
    let stride = w * channels;
    let (ctl, src) = data.split_at_checked(h)?;
    let src = src.get(..stride * h)?;
    let mut out = src.to_vec();
    if stride == 0 {
        return Some(out);
    }
    for (y, &method) in ctl.iter().enumerate() {
        let (prev, cur) = out.split_at_mut(y * stride);
        let cur = &mut cur[..stride];
        if method & 1 != 0 {
            for i in channels..stride {
                cur[i] = cur[i - channels].wrapping_sub(cur[i]);
            }
        } else {
            let up = prev.get(prev.len().checked_sub(stride)?..)?;
            if method & 2 != 0 {
                for (d, u) in cur.iter_mut().zip(up) {
                    *d = u.wrapping_sub(*d);
                }
            } else {
                for i in channels..stride {
                    let avg = ((up[i] as u16 + cur[i - channels] as u16) >> 1) as u8;
                    cur[i] = avg.wrapping_sub(cur[i]);
                }
            }
        }
    }
    Some(out)
}

fn to_bgra(raw: Vec<u8>, px: usize) -> Vec<u8> {
    if px == 4 {
        return raw;
    }
    let mut bytes = Vec::with_capacity(raw.len() / 3 * 4);
    for c in raw.as_chunks::<3>().0 {
        bytes.extend_from_slice(&[c[0], c[1], c[2], 255]);
    }
    bytes
}

/// Pictures of method 2: a plane of blue and one of red differences for blocks of 2x2 pixels, then the
/// brightness of every pixel. The factors and the rounding are those of the original.
fn from_planes(data: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    let n = w * h;
    if !w.is_multiple_of(2) || !h.is_multiple_of(2) {
        return None;
    }
    let (blue, rest) = data.split_at_checked(n / 4)?;
    let (red, light) = rest.split_at_checked(n / 4)?;
    let mut out = vec![0; n * 4];
    if n == 0 {
        return Some(out);
    }
    for (y, (row, light)) in out
        .chunks_exact_mut(w * 4)
        .zip(light.get(..n)?.chunks_exact(w))
        .enumerate()
    {
        let at = y / 2 * (w / 2);
        for (((d, l), u), v) in row
            .as_chunks_mut::<8>()
            .0
            .iter_mut()
            .zip(light.as_chunks::<2>().0)
            .zip(&blue[at..])
            .zip(&red[at..])
        {
            let (u, v) = (*u as i8 as i32, *v as i8 as i32);
            let add = [226 * u, -43 * u - 89 * v, 179 * v];
            for i in 0..2 {
                for c in 0..3 {
                    d[i * 4 + c] = ((((l[i] as i32) << 7) + add[c]) >> 7).clamp(0, 255) as u8
                }
                d[i * 4 + 3] = 255;
            }
        }
    }
    Some(out)
}

fn px_size(bpp: u16) -> Result<usize, Error> {
    match bpp {
        24 => Ok(3),
        32 => Ok(4),
        _ => Err(Error::Unsupported("bit depth")),
    }
}

/// `base` resolves another PGD by file name (used by difference images).
pub fn decode<'a>(b: &[u8], base: &dyn Fn(&str) -> Option<&'a [u8]>) -> Result<Image, Error> {
    decode_depth(b, base, 0)
}

fn decode_depth<'a>(
    bytes: &[u8],
    base: &dyn Fn(&str) -> Option<&'a [u8]>,
    depth: u8,
) -> Result<Image, Error> {
    const T: Error = Error::Truncated;
    if bytes.starts_with(b"GE ") {
        let long = |o| u32_at(bytes, o).ok_or(T);
        let method = u16_at(bytes, 0x1c);
        if !matches!(method, Some(2 | 3)) {
            return Err(Error::Unsupported("GE method"));
        }
        let data = unlz(bytes.get(0x28..).ok_or(T)?, long(0x20)? as usize).ok_or(T)?;
        if method == Some(2) {
            let (width, height) = (long(0xc)?, long(0x10)?);
            let bgra = from_planes(&data, width as usize, height as usize).ok_or(T)?;
            return Ok(Image {
                x: long(4)? as i32,
                y: long(8)? as i32,
                width,
                height,
                canvas: (long(0x14)?, long(0x18)?),
                alpha: false,
                bgra,
            });
        }
        let short = |o| u16_at(&data, o).ok_or(T);
        let (px, w, h) = (px_size(short(2)?)?, short(4)? as usize, short(6)? as usize);
        let raw = unfilter(&data[8..], w, h, px).ok_or(T)?;
        return Ok(Image {
            x: long(4)? as i32,
            y: long(8)? as i32,
            width: w as u32,
            height: h as u32,
            canvas: (long(0x14)?, long(0x18)?),
            alpha: px == 4,
            bgra: to_bgra(raw, px),
        });
    }
    if bytes.starts_with(b"PGD3") {
        let half = |o| u16_at(bytes, o).ok_or(T).map(usize::from);
        let (x, y, w, h) = (half(4)?, half(6)?, half(8)?, half(10)?);
        let pixel_size = px_size(half(12)? as u16)?;
        let n = bytes.get(0xe..0x30).ok_or(T)?;
        let n = &n[..n.iter().position(|&c| c == 0).unwrap_or(n.len())];
        let name = String::from_utf8_lossy(n).into_owned();
        let src = base(&name)
            .filter(|_| depth < 8)
            .ok_or(Error::MissingBase(name))?;
        let mut img = decode_depth(src, base, depth + 1)?;
        let data = unlz(
            bytes.get(0x38..).ok_or(T)?,
            u32_at(bytes, 0x30).ok_or(T)? as usize,
        )
        .ok_or(T)?;
        let raw = unfilter(&data, w, h, pixel_size).ok_or(T)?;
        let (iw, ih) = (img.width as usize, img.height as usize);
        if x + w > iw || y + h > ih {
            return Err(Error::Unsupported("difference outside base"));
        }
        if w > 0 {
            for (row, text) in raw.chunks_exact(w * pixel_size).enumerate() {
                let o = ((y + row) * iw + x) * 4;
                let d = &mut img.bgra[o..o + w * 4];
                for (d, s) in d
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(text.chunks_exact(pixel_size))
                {
                    d.iter_mut().zip(s).for_each(|(d, s)| *d ^= s);
                }
            }
        }
        return Ok(img);
    }
    Err(Error::Unsupported("signature"))
}

/// Uncompressed / RLE TGA and 8/24/32-bit BMP, used for masks and fonts.
pub fn decode_tga(bytes: &[u8]) -> Result<Image, Error> {
    const T: Error = Error::Truncated;
    let w = u16_at(bytes, 12).ok_or(T)? as usize;
    let h = u16_at(bytes, 14).ok_or(T)? as usize;
    let (kind, bpp, desc) = (bytes[2], *bytes.get(16).ok_or(T)?, *bytes.get(17).ok_or(T)?);
    let pixel_size = bpp as usize / 8;
    if !matches!((kind, pixel_size), (2 | 10, 3 | 4) | (3 | 11, 1)) {
        return Err(Error::Unsupported("TGA type"));
    }
    let mut at = 18 + bytes[0] as usize;
    let mut raw = Vec::with_capacity(w * h * pixel_size);
    while raw.len() < w * h * pixel_size {
        if kind < 8 {
            raw.extend_from_slice(bytes.get(at..at + w * h * pixel_size).ok_or(T)?);
        } else {
            let c = *bytes.get(at).ok_or(T)? as usize;
            let n = (c & 127) + 1;
            if c & 128 != 0 {
                let v = bytes.get(at + 1..at + 1 + pixel_size).ok_or(T)?;
                (0..n).for_each(|_| raw.extend_from_slice(v));
                at += 1 + pixel_size;
            } else {
                raw.extend_from_slice(bytes.get(at + 1..at + 1 + n * pixel_size).ok_or(T)?);
                at += 1 + n * pixel_size;
            }
        }
    }
    Ok(assemble(
        &raw,
        w,
        h,
        pixel_size,
        w * pixel_size,
        desc & 0x20 == 0,
        None,
    ))
}

fn assemble(
    raw: &[u8],
    w: usize,
    h: usize,
    pixel_size: usize,
    stride: usize,
    flip: bool,
    pal: Option<&[u8]>,
) -> Image {
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let y = if flip { h - 1 - y } else { y };
        for chunk in raw[y * stride..][..w * pixel_size].chunks_exact(pixel_size) {
            out.extend_from_slice(&match (chunk, pal) {
                (&[i], Some(p)) => [
                    p[i as usize * 4],
                    p[i as usize * 4 + 1],
                    p[i as usize * 4 + 2],
                    255,
                ],
                (&[v], None) => [v, v, v, 255],
                (&[b, g, r], _) => [b, g, r, 255],
                (c, _) => [c[0], c[1], c[2], c[3]],
            });
        }
    }
    let (width, height) = (w as u32, h as u32);
    Image {
        x: 0,
        y: 0,
        width,
        height,
        canvas: (width, height),
        alpha: pixel_size == 4,
        bgra: out,
    }
}

pub fn decode_bmp(bytes: &[u8]) -> Result<Image, Error> {
    const T: Error = Error::Truncated;
    let g = |o| u32_at(bytes, o).ok_or(T);
    let (off, hs) = (g(10)? as usize, g(14)? as usize);
    let (w, h) = (g(18)? as usize, g(22)? as i32);
    let bpp = u16_at(bytes, 28).ok_or(T)?;
    if !bytes.starts_with(b"BM") || !matches!(bpp, 8 | 24 | 32) || g(30)? != 0 {
        return Err(Error::Unsupported("BMP type"));
    }
    let pixel_size = bpp as usize / 8;
    let (n, stride) = (h.unsigned_abs() as usize, (w * pixel_size).next_multiple_of(4));
    let raw = bytes.get(off..off + stride * n).ok_or(T)?;
    let pal = if pixel_size == 1 {
        Some(bytes.get(14 + hs..14 + hs + 1024).ok_or(T)?)
    } else {
        None
    };
    let mut image = assemble(raw, w, n, pixel_size, stride, h > 0, pal);
    image.alpha = false;
    if pixel_size == 4 {
        image.bgra.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
    }
    Ok(image)
}

pub fn decode_any<'a>(bytes: &[u8], base: &dyn Fn(&str) -> Option<&'a [u8]>) -> Result<Image, Error> {
    match bytes {
        [b'G', b'E', b' ', ..] | [b'P', b'G', b'D', ..] => decode(bytes, base),
        [b'B', b'M', ..] => decode_bmp(bytes),
        _ => decode_tga(bytes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lz_overlap() {
        // literal "ab", then back-reference distance 2 length 6
        let s = [0b10, 2, b'a', b'b', 0x2a, 0x00];
        assert_eq!(unlz(&s, 8).unwrap(), b"abababab");
    }
    #[test]
    fn lz_bad_input() {
        assert!(unlz(&[1, 0xff, 0xff], 8).is_none());
        assert!(unlz(&[0, 200, 1], 8).is_none());
    }
    #[test]
    fn planes() {
        // One block: blue difference 10, red difference -20, brightness 100, 0, 255 and 50.
        let d = [10, 236, 100, 0, 255, 50];
        assert_eq!(
            from_planes(&d, 2, 2).unwrap(),
            [
                117, 110, 72, 255, 17, 10, 0, 255, 255, 255, 227, 255, 67, 60, 22, 255
            ]
        );
        assert!(from_planes(&d[..5], 2, 2).is_none());
        assert!(from_planes(&d, 3, 2).is_none());
    }
    #[test]
    fn filters() {
        // row 0: left delta, row 1: up delta
        let d = [1, 2, 10, 0, 0, 5, 0, 0, 1, 1, 1, 1, 1, 1];
        assert_eq!(
            unfilter(&d, 2, 2, 3).unwrap(),
            [10, 0, 0, 5, 0, 0, 9, 255, 255, 4, 255, 255]
        );
    }
}
