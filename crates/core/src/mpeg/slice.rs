//! Decodes the blocks of a picture.
use super::*;

// ---- transform --------------------------------------------------------------------------------
pub(super) fn idct(b: &mut [i32; 64]) {
    const W: [i32; 8] = [0, 2841, 2676, 2408, 0, 1609, 1108, 565];
    for r in b.as_chunks_mut::<8>().0 {
        if r[1..] == [0; 7] {
            *r = [r[0] << 3; 8];
            continue;
        }
        let [a, x4, x3, x7, c, x6, x2, x5] = *r;
        let (x0, x1) = ((a << 11) + 128, c << 11);
        let t = W[7] * (x4 + x5);
        let (x4, x5) = (t + (W[1] - W[7]) * x4, t - (W[1] + W[7]) * x5);
        let t = W[3] * (x6 + x7);
        let (x6, x7) = (t - (W[3] - W[5]) * x6, t - (W[3] + W[5]) * x7);
        let (x8, x0) = (x0 + x1, x0 - x1);
        let t = W[6] * (x3 + x2);
        let (x2, x3) = (t - (W[2] + W[6]) * x2, t + (W[2] - W[6]) * x3);
        let (x1, x4, x6, x5) = (x4 + x6, x4 - x6, x5 + x7, x5 - x7);
        let (x7, x8, x3, x0) = (x8 + x3, x8 - x3, x0 + x2, x0 - x2);
        let (x2, x4) = ((181 * (x4 + x5) + 128) >> 8, (181 * (x4 - x5) + 128) >> 8);
        *r = [
            x7 + x1,
            x3 + x2,
            x0 + x4,
            x8 + x6,
            x8 - x6,
            x0 - x4,
            x3 - x2,
            x7 - x1,
        ]
        .map(|v| v >> 8);
    }
    for i in 0..8 {
        let [a, x4, x3, x7, c, x6, x2, x5]: [i32; 8] = std::array::from_fn(|k| b[k * 8 + i]);
        let (x0, x1) = ((a << 8) + 8192, c << 8);
        let t = W[7] * (x4 + x5) + 4;
        let (x4, x5) = ((t + (W[1] - W[7]) * x4) >> 3, (t - (W[1] + W[7]) * x5) >> 3);
        let t = W[3] * (x6 + x7) + 4;
        let (x6, x7) = ((t - (W[3] - W[5]) * x6) >> 3, (t - (W[3] + W[5]) * x7) >> 3);
        let (x8, x0) = (x0 + x1, x0 - x1);
        let t = W[6] * (x3 + x2) + 4;
        let (x2, x3) = ((t - (W[2] + W[6]) * x2) >> 3, (t + (W[2] - W[6]) * x3) >> 3);
        let (x1, x4, x6, x5) = (x4 + x6, x4 - x6, x5 + x7, x5 - x7);
        let (x7, x8, x3, x0) = (x8 + x3, x8 - x3, x0 + x2, x0 - x2);
        let (x2, x4) = ((181 * (x4 + x5) + 128) >> 8, (181 * (x4 - x5) + 128) >> 8);
        let o = [
            x7 + x1,
            x3 + x2,
            x0 + x4,
            x8 + x6,
            x8 - x6,
            x0 - x4,
            x3 - x2,
            x7 - x1,
        ];
        for (k, v) in o.iter().enumerate() {
            b[k * 8 + i] = v >> 14
        }
    }
}

/// Copies (or averages into) a block from half-pel position `x`, `y` of the reference.
pub(super) fn predict<const N: usize>(
    dst: &mut [u8],
    src: &[u8],
    stride: usize,
    at: usize,
    x: i32,
    y: i32,
    mix: bool,
) {
    let rows = src.len() / stride;
    let (hx, hy) = (x & 1, y & 1);
    let (ix, iy) = (x >> 1, y >> 1);
    let mut tmp = [0u8; 17 * 17];
    let inside = ix >= 0 && iy >= 0 && (ix + hx) as usize + N <= stride && (iy + hy) as usize + N <= rows;
    let (s, step) = if inside {
        (&src[iy as usize * stride + ix as usize..], stride)
    } else {
        // Vectors must stay inside the picture; damaged streams get the nearest pixels.
        for (r, row) in tmp.as_chunks_mut::<17>().0.iter_mut().enumerate().take(N + 1) {
            let l = (iy + r as i32).clamp(0, rows as i32 - 1) as usize * stride;
            for (c, p) in row.iter_mut().enumerate().take(N + 1) {
                *p = src[l + (ix + c as i32).clamp(0, stride as i32 - 1) as usize]
            }
        }
        (&tmp[..], 17)
    };
    for r in 0..N {
        let d: &mut [u8; N] = (&mut dst[at + r * stride..][..N]).try_into().unwrap();
        let line = |k: usize, o: usize| -> &[u8; N] { s[k * step + o..][..N].try_into().unwrap() };
        let a = line(r, 0);
        let p: [u8; N] = match (hx, hy) {
            (0, 0) => *a,
            (1, 0) => {
                let b = line(r, 1);
                std::array::from_fn(|i| ((a[i] as u16 + b[i] as u16 + 1) >> 1) as u8)
            }
            (0, _) => {
                let b = line(r + 1, 0);
                std::array::from_fn(|i| ((a[i] as u16 + b[i] as u16 + 1) >> 1) as u8)
            }
            _ => {
                let (b, c, e) = (line(r, 1), line(r + 1, 0), line(r + 1, 1));
                std::array::from_fn(|i| {
                    ((a[i] as u16 + b[i] as u16 + c[i] as u16 + e[i] as u16 + 2) >> 2) as u8
                })
            }
        };
        if mix {
            for i in 0..N {
                d[i] = ((d[i] as u16 + p[i] as u16 + 1) >> 1) as u8
            }
        } else {
            *d = p
        }
    }
}

/// Header of the current picture: type 1..3 (I, P, B) and the motion vector formats.
#[derive(Clone, Copy, Default)]
pub(super) struct Header {
    pub(super) kind: u32,
    pub(super) full: [bool; 2],
    pub(super) size: [u32; 2],
}

pub(super) struct Slice<'a> {
    pub(super) t: &'a Tables,
    pub(super) h: Header,
    pub(super) cols: usize,
    pub(super) rows: usize,
    pub(super) matrix: &'a [[u8; 64]; 2],
    pub(super) out: &'a mut Picture,
    pub(super) refs: [&'a Picture; 2],
    pub(super) q: i32,
    pub(super) dc: [i32; 3],
    pub(super) mv: [[i32; 2]; 2],
    pub(super) block: [i32; 64],
}

impl Slice<'_> {
    pub(super) fn vector(&mut self, b: &mut Bits, dir: usize) -> Option<()> {
        let r = self.h.size[dir];
        for c in 0..2 {
            let code = self.t.motion.read(b)? as i32;
            let mut d = 0;
            if code != 0 {
                let neg = b.get(1) != 0;
                d = ((code - 1) << r) + b.get(r) as i32 + 1;
                if neg {
                    d = -d
                }
            }
            let lim = 16 << r;
            let v = self.mv[dir][c] + d;
            self.mv[dir][c] = if v >= lim {
                v - 2 * lim
            } else if v < -lim {
                v + 2 * lim
            } else {
                v
            };
        }
        Some(())
    }
    pub(super) fn compensate(&mut self, n: usize, dirs: u16) {
        let (mx, my) = ((n % self.cols) as i32, (n / self.cols) as i32);
        let s = self.out.stride;
        for (i, flag) in [FORWARD, BACKWARD].into_iter().enumerate() {
            if dirs & flag == 0 {
                continue;
            }
            let mix = i == 1 && dirs & FORWARD != 0;
            let k = self.h.full[i] as i32;
            let [x, y] = self.mv[i].map(|v| v << k);
            let r = self.refs[i];
            predict::<16>(
                &mut self.out.planes[0],
                &r.planes[0],
                s,
                my as usize * 16 * s + mx as usize * 16,
                mx * 32 + x,
                my * 32 + y,
                mix,
            );
            for p in 1..3 {
                predict::<8>(
                    &mut self.out.planes[p],
                    &r.planes[p],
                    s / 2,
                    my as usize * 4 * s + mx as usize * 8,
                    mx * 16 + x / 2,
                    my * 16 + y / 2,
                    mix,
                )
            }
        }
    }
    /// Decodes the coefficients of one block and adds it to the picture.
    pub(super) fn residual(&mut self, b: &mut Bits, n: usize, i: usize, intra: bool) -> Option<()> {
        self.block = [0; 64];
        let m = &self.matrix[!intra as usize];
        let mut k = 0;
        if intra {
            let c = i.saturating_sub(3);
            let size = self.t.dc[(i > 3) as usize].read(b)? as u32;
            if size > 0 {
                let v = b.get(size) as i32;
                self.dc[c] += if v >> (size - 1) != 0 {
                    v
                } else {
                    v - (1 << size) + 1
                };
            }
            self.block[0] = (self.dc[c] * 8).clamp(-2048, 2047);
            k = 1;
        } else if b.peek() >> 31 != 0 {
            // The first coefficient has a shorter code for run 0, level 1.
            let neg = b.get(2) & 1 != 0;
            self.store(0, 1, neg, m[0], false);
            k = 1;
        }
        loop {
            let p = b.peek();
            let c = if p >> 26 != 0 {
                self.t.short.read(b)?
            } else {
                b.at += 6;
                self.t.long.read(b)?
            };
            let (run, level, neg) = match c {
                END => break,
                LONG => {
                    let run = b.get(6) as usize;
                    let l = match b.get(8) as i32 {
                        0 => b.get(8) as i32,
                        128 => b.get(8) as i32 - 256,
                        l => l as u8 as i8 as i32,
                    };
                    (run, l.abs(), l < 0)
                }
                _ => ((c >> 8) as usize, (c & 255) as i32, b.get(1) != 0),
            };
            k += run;
            if k > 63 {
                return None;
            }
            let z = ZIGZAG[k] as usize;
            self.store(z, level, neg, m[z], intra);
            k += 1;
        }
        let s = if i < 4 {
            self.out.stride
        } else {
            self.out.stride / 2
        };
        let (col, row) = (n % self.cols, n / self.cols);
        let at = if i < 4 {
            (row * 16 + (i >> 1) * 8) * s + col * 16 + (i & 1) * 8
        } else {
            row * 8 * s + col * 8
        };
        let plane = &mut self.out.planes[i.saturating_sub(3)];
        if self.block[1..] == [0; 63] {
            // A flat block, the most common case.
            let v = (self.block[0] + 4) >> 3;
            for r in 0..8 {
                for p in &mut plane[at + r * s..][..8] {
                    *p = (if intra { v } else { *p as i32 + v }).clamp(0, 255) as u8
                }
            }
            return Some(());
        }
        idct(&mut self.block);
        for (r, line) in self.block.as_chunks::<8>().0.iter().enumerate() {
            let d: &mut [u8; 8] = (&mut plane[at + r * s..][..8]).try_into().unwrap();
            if intra {
                for i in 0..8 {
                    d[i] = line[i].clamp(0, 255) as u8
                }
            } else {
                for i in 0..8 {
                    d[i] = (d[i] as i32 + line[i]).clamp(0, 255) as u8
                }
            }
        }
        Some(())
    }
    #[inline]
    pub(super) fn store(&mut self, z: usize, level: i32, neg: bool, m: u8, intra: bool) {
        let v = if intra {
            (level * self.q * m as i32) >> 3
        } else {
            ((2 * level + 1) * self.q * m as i32) >> 4
        };
        // Even values are moved towards zero.
        let v = if v == 0 { 0 } else { ((v - 1) | 1).min(2047) };
        self.block[z] = if neg { -v } else { v };
    }
    pub(super) fn decode(&mut self, d: &[u8], row: usize) -> Option<()> {
        let mut b = Bits { d, at: 0 };
        self.q = b.get(5) as i32;
        while b.get(1) != 0 {
            b.get(8);
            if b.over() {
                return None;
            }
        }
        let mut n = (row * self.cols).wrapping_sub(1);
        let mut first = true;
        let mut last = FORWARD;
        loop {
            let mut step = 0;
            loop {
                match self.t.address.read(&mut b)? {
                    STUFFING => {}
                    ESCAPE => step += 33,
                    v => {
                        step += v as usize;
                        break;
                    }
                }
                if b.over() {
                    return None;
                }
            }
            if !first && step > 1 {
                self.dc = [128; 3];
                if self.h.kind == 2 {
                    self.mv = [[0; 2]; 2];
                    last = FORWARD
                }
                for _ in 1..step {
                    n += 1;
                    if n >= self.cols * self.rows {
                        return None;
                    }
                    self.compensate(n, last);
                }
                n += 1;
            } else {
                n = n.wrapping_add(step)
            }
            first = false;
            if n >= self.cols * self.rows {
                return None;
            }
            let t = self.t.types[self.h.kind as usize - 1].read(&mut b)?;
            if t & QUANT != 0 {
                self.q = b.get(5) as i32
            }
            if t & INTRA != 0 {
                self.mv = [[0; 2]; 2];
                for i in 0..6 {
                    self.residual(&mut b, n, i, true)?
                }
            } else {
                self.dc = [128; 3];
                if t & FORWARD != 0 {
                    self.vector(&mut b, 0)?
                } else if self.h.kind == 2 {
                    self.mv[0] = [0; 2]
                }
                if t & BACKWARD != 0 {
                    self.vector(&mut b, 1)?
                }
                last = if self.h.kind == 2 {
                    FORWARD
                } else {
                    t & (FORWARD | BACKWARD)
                };
                self.compensate(n, last);
                let c = if t & PATTERN != 0 {
                    self.t.coded.read(&mut b)?
                } else {
                    0
                };
                for i in 0..6 {
                    if c >> (5 - i) & 1 != 0 {
                        self.residual(&mut b, n, i, false)?
                    }
                }
            }
            if b.peek() >> 9 == 0 {
                return Some(());
            }
        }
    }
}
