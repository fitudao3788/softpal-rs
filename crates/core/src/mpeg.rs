//! MPEG-1 program stream demultiplexer and video decoder (ISO 11172-1/-2).
use std::io::{BufReader, Read, Seek, SeekFrom, Take};

mod codes;
mod demux;
mod slice;

use codes::*;
pub use demux::{Demux, Input, Section};
use slice::*;

// ---- pictures ---------------------------------------------------------------------------------
/// Planar 4:2:0 picture; planes are padded to whole macroblocks.
#[derive(Clone, Default)]
pub struct Picture {
    pub planes: [Vec<u8>; 3],
    pub stride: usize,
    pub width: usize,
    pub height: usize,
}

/// Decodes a video stream picture by picture in display order.
pub struct Video<R> {
    demux: Demux<R>,
    /// Data not decoded yet, starting at a start code once `at` is applied.
    buf: Vec<u8>,
    at: usize,
    eof: bool,
    tables: Tables,
    matrix: [[u8; 64]; 2],
    header: Header,
    /// Older and newer reference, and the picture being decoded.
    past: Picture,
    next: Picture,
    cur: Picture,
    /// `cur` holds a started picture.
    open: bool,
    /// `next` was decoded but not shown yet.
    waiting: bool,
    refs: u32,
    pub size: (usize, usize),
    /// Pictures per 1000 seconds.
    pub rate: u32,
}

impl<R: Read + Seek> Video<R> {
    pub fn new(r: R) -> Self {
        Self {
            demux: Demux::new(r, true),
            buf: vec![],
            at: 0,
            eof: false,
            tables: Tables::new(),
            matrix: [INTRA_MATRIX, [16; 64]],
            header: Header::default(),
            past: Picture::default(),
            next: Picture::default(),
            cur: Picture::default(),
            open: false,
            waiting: false,
            refs: 0,
            size: (0, 0),
            rate: 0,
        }
    }
    pub fn rewind(&mut self) -> bool {
        self.buf.clear();
        (self.at, self.eof, self.open, self.waiting, self.refs) = (0, false, false, false, 0);
        self.demux.rewind()
    }
    /// Range of the next unit: from behind a start code prefix to the following one.
    fn unit(&mut self) -> Option<(usize, usize)> {
        let find = |b: &[u8], from: usize| {
            b.get(from..)
                .and_then(|b| b.windows(3).position(|w| w[2] <= 1 && w == [0, 0, 1]))
                .map(|i| from + i)
        };
        let mut begin = None;
        let mut from = self.at;
        loop {
            if begin.is_none() {
                begin = find(&self.buf, from).map(|i| i + 3);
                from = begin.unwrap_or(self.buf.len().saturating_sub(2).max(from))
            }
            if let Some(start) = begin {
                if let Some(e) = find(&self.buf, from) {
                    self.at = e;
                    return Some((start, e));
                }
                from = self.buf.len().saturating_sub(2).max(start);
            }
            if self.eof {
                self.at = self.buf.len();
                return begin.filter(|s| *s < self.buf.len()).map(|s| (s, self.buf.len()));
            }
            if self.at > 1 << 20 {
                self.buf.drain(..self.at);
                begin = begin.map(|b| b - self.at);
                from -= self.at;
                self.at = 0;
            }
            self.eof = !self.demux.read_into(&mut self.buf);
        }
    }
    fn sequence(&mut self, d: std::ops::Range<usize>) -> Option<()> {
        let mut bits = Bits {
            data: &self.buf[d],
            at: 0,
        };
        let (w, h) = (bits.get(12) as usize, bits.get(12) as usize);
        bits.get(4);
        let rate = [0, 23976, 24000, 25000, 29970, 30000, 50000, 59940, 60000]
            .get(bits.get(4) as usize)
            .copied()
            .filter(|r| *r != 0)?;
        bits.get(18 + 1 + 10 + 1);
        if w == 0 || h == 0 {
            return None;
        }
        for (i, default) in [INTRA_MATRIX, [16; 64]].into_iter().enumerate() {
            self.matrix[i] = default;
            if bits.get(1) != 0 {
                for z in ZIGZAG {
                    self.matrix[i][z as usize] = bits.get(8) as u8
                }
            }
        }
        self.rate = rate;
        if self.size != (w, h) {
            self.size = (w, h);
            let (s, r) = (w.div_ceil(16) * 16, h.div_ceil(16) * 16);
            let picture = Picture {
                planes: [vec![0; s * r], vec![128; s * r / 4], vec![128; s * r / 4]],
                stride: s,
                width: w,
                height: h,
            };
            (self.past, self.next, self.cur) = (picture.clone(), picture.clone(), picture);
            (self.open, self.waiting, self.refs) = (false, false, 0);
        }
        Some(())
    }
    /// Files the finished picture; true when `shown` has one to display.
    fn finish(&mut self) -> Option<bool> {
        if !std::mem::take(&mut self.open) {
            return None;
        }
        if self.header.kind == 3 {
            return Some(true);
        }
        std::mem::swap(&mut self.past, &mut self.next);
        std::mem::swap(&mut self.next, &mut self.cur);
        self.refs += 1;
        std::mem::replace(&mut self.waiting, true).then_some(false)
    }
    /// The next picture to display, or None at the end.
    pub fn next_picture(&mut self) -> Option<&Picture> {
        loop {
            let Some((s, e)) = self.unit() else {
                return match self.finish() {
                    Some(true) => Some(&self.cur),
                    Some(false) => Some(&self.past),
                    None => std::mem::take(&mut self.waiting).then_some(&self.next),
                };
            };
            let code = self.buf[s];
            let done = if matches!(code, 0x01..=0xaf) {
                None
            } else {
                self.finish()
            };
            match code {
                0xb3 => {
                    self.sequence(s + 1..e);
                }
                0 if self.size.0 != 0 => {
                    let mut bits = Bits {
                        data: &self.buf[s + 1..e],
                        at: 10,
                    };
                    let mut h = Header {
                        kind: bits.get(3),
                        ..Default::default()
                    };
                    bits.get(16);
                    for i in 0..(h.kind as usize).saturating_sub(1).min(2) {
                        h.full[i] = bits.get(1) != 0;
                        h.size[i] = bits.get(3).max(1) - 1
                    }
                    self.header = h;
                    // Pictures without their references (after a cut) cannot be decoded.
                    self.open = match h.kind {
                        1 => true,
                        2 => self.refs > 0,
                        3 => self.refs > 1,
                        _ => false,
                    };
                }
                0x01..=0xaf if self.open => {
                    let (cols, rows) = (self.size.0.div_ceil(16), self.size.1.div_ceil(16));
                    // P pictures refer to the newer one.
                    let refs = if self.header.kind == 3 {
                        [&self.past, &self.next]
                    } else {
                        [&self.next, &self.next]
                    };
                    let mut slice = Slice {
                        tables: &self.tables,
                        header: self.header,
                        cols,
                        rows,
                        matrix: &self.matrix,
                        out: &mut self.cur,
                        refs,
                        quantizer: 0,
                        dc: [128; 3],
                        motion: [[0; 2]; 2],
                        block: [0; 64],
                    };
                    slice.decode(&self.buf[s + 1..e], code as usize - 1);
                }
                _ => {}
            }
            match done {
                Some(true) => return Some(&self.cur),
                Some(false) => return Some(&self.past),
                None => {}
            }
        }
    }
}

impl Picture {
    /// Converts to BGRX (BT.601, video range), scaled to `w` x `h`.
    pub fn to_bgrx(&self, w: usize, h: usize) -> Vec<u8> {
        let mut bgrx = vec![0; w * h * 4];
        let same = (w, h) == (self.width, self.height);
        let line = |y: usize, out: &mut [u8]| {
            let (l, c) = (&self.planes[0][y * self.stride..], y / 2 * self.stride / 2);
            let (u, v) = (&self.planes[1][c..], &self.planes[2][c..]);
            for (((p, l), u), v) in out
                .as_chunks_mut::<8>()
                .0
                .iter_mut()
                .zip(l.as_chunks::<2>().0)
                .zip(u)
                .zip(v)
            {
                let (u, v) = (*u as i32 - 128, *v as i32 - 128);
                let (r, g, b) = (
                    104597 * v + 32768,
                    -25675 * u - 53279 * v + 32768,
                    132201 * u + 32768,
                );
                for i in 0..2 {
                    let y = (l[i] as i32 - 16) * 76309;
                    let f = |c: i32| ((y + c) >> 16).clamp(0, 255) as u8;
                    (p[i * 4], p[i * 4 + 1], p[i * 4 + 2], p[i * 4 + 3]) = (f(b), f(g), f(r), 255);
                }
            }
        };
        if same && w.is_multiple_of(2) {
            for (y, out) in bgrx.chunks_exact_mut(w * 4).enumerate() {
                line(y, out)
            }
            return bgrx;
        }
        // Bilinear, in 1/256 steps, sampling at pixel centres.
        let sw = self.width.next_multiple_of(2);
        let mut rows = [vec![0; sw * 4], vec![0; sw * 4]];
        let mut have = [usize::MAX; 2];
        let pos = |i: usize, n: usize, m: usize| {
            let p = (((2 * i + 1) * m * 128 / n) as i32 - 128).clamp(0, (m as i32 - 1) * 256) as usize;
            (p >> 8, (p >> 8).wrapping_add(1).min(m - 1), p & 255)
        };
        let xs: Vec<_> = (0..w).map(|x| pos(x, w, self.width)).collect();
        for (y, out) in bgrx.chunks_exact_mut(w * 4).enumerate() {
            let (a, b, f) = pos(y, h, self.height);
            for n in [a, b] {
                if have[n & 1] != n {
                    line(n, &mut rows[n & 1]);
                    have[n & 1] = n
                }
            }
            let (ra, rb) = (&rows[a & 1], &rows[b & 1]);
            for (p, (l, r, fx)) in out.as_chunks_mut::<4>().0.iter_mut().zip(&xs) {
                for i in 0..4 {
                    let m = |r0: &[u8], x: usize| r0[x * 4 + i] as usize;
                    let v = |r0: &[u8]| m(r0, *l) * (256 - fx) + m(r0, *r) * fx;
                    p[i] = ((v(ra) * (256 - f) + v(rb) * f + 32768) >> 16) as u8;
                }
            }
        }
        bgrx
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Every table must be prefix free; `Vlc::new` would silently overwrite otherwise.
    #[test]
    fn codes_are_prefix_free() {
        let t = |c: &[(u16, &str)]| {
            for (i, a) in c.iter().enumerate() {
                for (j, b) in c.iter().enumerate() {
                    assert!(i == j || !b.1.starts_with(a.1), "{a:?} {b:?}")
                }
            }
        };
        t(&ADDRESS);
        t(&TYPE_I);
        t(&TYPE_P);
        t(&TYPE_B);
        t(&CODED);
        t(&MOTION);
        t(&DC_LUMA);
        t(&DC_CHROMA);
        t(&COEFF.map(|c| (c.0 << 8 | c.1, c.2)));
    }
    #[test]
    fn idct_matches_definition() {
        let mut seed = 1u32;
        for _ in 0..50 {
            let mut b = [0i32; 64];
            for _ in 0..12 {
                seed = seed.wrapping_mul(69069).wrapping_add(1);
                b[(seed >> 26) as usize] = (seed >> 10 & 511) as i32 - 256
            }
            let mut o = b;
            idct(&mut o);
            for y in 0..8 {
                for x in 0..8 {
                    let c = |k: usize, n: usize| {
                        (if k == 0 { 0.5f64.sqrt() } else { 1.0 })
                            * ((2 * n + 1) as f64 * k as f64 * std::f64::consts::PI / 16.0).cos()
                            / 2.0
                    };
                    let e: f64 = (0..64).map(|i| b[i] as f64 * c(i / 8, y) * c(i % 8, x)).sum();
                    assert!((o[y * 8 + x] as f64 - e).abs() < 1.1);
                }
            }
        }
    }
    #[test]
    fn half_pixels() {
        let src: Vec<u8> = (0..32 * 32).map(|i| (i % 32 * 4) as u8).collect();
        let mut d = vec![0; 32 * 32];
        predict::<8>(&mut d, &src, 32, 0, 9, 4, false);
        assert_eq!(d[..3], [18, 22, 26]);
        predict::<8>(&mut d, &src, 32, 0, -8, -8, true);
        assert_eq!(d[0], 9);
    }
    #[test]
    fn garbage_does_not_panic() {
        let mut d = vec![0, 0, 1, 0xe0, 0x40, 0, 0x0f];
        d.extend([0, 0, 1, 0xb3, 4, 0, 0x40, 0x18, 0, 0, 0x20, 0]);
        let mut x = 7u32;
        for i in 0..16000 {
            x = x.wrapping_mul(1103515245).wrapping_add(12345);
            if i % 97 == 0 {
                d.extend([0, 0, 1, if i % 3 == 0 { 0 } else { (x >> 20 & 7) as u8 }])
            }
            d.push((x >> 16) as u8);
        }
        let mut v = Video::new(std::io::Cursor::new(d));
        let mut n = 0;
        while let Some(p) = v.next_picture() {
            p.to_bgrx(100, 50);
            n += 1
        }
        assert!(n > 0);
        assert!(v.rewind() && v.next_picture().is_some());
    }
}
