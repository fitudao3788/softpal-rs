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
    pub(super) tables: &'a Tables,
    pub(super) header: Header,
    pub(super) cols: usize,
    pub(super) rows: usize,
    pub(super) matrix: &'a [[u8; 64]; 2],
    pub(super) out: &'a mut Picture,
    pub(super) refs: [&'a Picture; 2],
    pub(super) quantizer: i32,
    pub(super) dc: [i32; 3],
    pub(super) motion: [[i32; 2]; 2],
    pub(super) block: [i32; 64],
}

impl Slice<'_> {
    pub(super) fn vector(&mut self, bits: &mut Bits, dir: usize) -> Option<()> {
        let r = self.header.size[dir];
        for c in 0..2 {
            let code = self.tables.motion.read(bits)? as i32;
            let mut d = 0;
            if code != 0 {
                let neg = bits.get(1) != 0;
                d = ((code - 1) << r) + bits.get(r) as i32 + 1;
                if neg {
                    d = -d
                }
            }
            let lim = 16 << r;
            let v = self.motion[dir][c] + d;
            self.motion[dir][c] = if v >= lim {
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
        let stride = self.out.stride;
        for (i, flag) in [FORWARD, BACKWARD].into_iter().enumerate() {
            if dirs & flag == 0 {
                continue;
            }
            let mix = i == 1 && dirs & FORWARD != 0;
            let k = self.header.full[i] as i32;
            let [x, y] = self.motion[i].map(|v| v << k);
            let picture = self.refs[i];
            predict::<16>(
                &mut self.out.planes[0],
                &picture.planes[0],
                stride,
                my as usize * 16 * stride + mx as usize * 16,
                mx * 32 + x,
                my * 32 + y,
                mix,
            );
            for p in 1..3 {
                predict::<8>(
                    &mut self.out.planes[p],
                    &picture.planes[p],
                    stride / 2,
                    my as usize * 4 * stride + mx as usize * 8,
                    mx * 16 + x / 2,
                    my * 16 + y / 2,
                    mix,
                )
            }
        }
    }
    /// Decodes the coefficients of one block and adds it to the picture.
    pub(super) fn residual(&mut self, bits: &mut Bits, n: usize, i: usize, intra: bool) -> Option<()> {
        self.block = [0; 64];
        let matrix = &self.matrix[!intra as usize];
        let mut position = 0;
        if intra {
            let c = i.saturating_sub(3);
            let size = self.tables.dc[(i > 3) as usize].read(bits)? as u32;
            if size > 0 {
                let v = bits.get(size) as i32;
                self.dc[c] += if v >> (size - 1) != 0 {
                    v
                } else {
                    v - (1 << size) + 1
                };
            }
            self.block[0] = (self.dc[c] * 8).clamp(-2048, 2047);
            position = 1;
        } else if bits.peek() >> 31 != 0 {
            // The first coefficient has a shorter code for run 0, level 1.
            let neg = bits.get(2) & 1 != 0;
            self.store(0, 1, neg, matrix[0], false);
            position = 1;
        }
        loop {
            let p = bits.peek();
            let code = if p >> 26 != 0 {
                self.tables.short.read(bits)?
            } else {
                bits.at += 6;
                self.tables.long.read(bits)?
            };
            let (run, level, neg) = match code {
                END => break,
                LONG => {
                    let run = bits.get(6) as usize;
                    let l = match bits.get(8) as i32 {
                        0 => bits.get(8) as i32,
                        128 => bits.get(8) as i32 - 256,
                        l => l as u8 as i8 as i32,
                    };
                    (run, l.abs(), l < 0)
                }
                _ => ((code >> 8) as usize, (code & 255) as i32, bits.get(1) != 0),
            };
            position += run;
            if position > 63 {
                return None;
            }
            let z = ZIGZAG[position] as usize;
            self.store(z, level, neg, matrix[z], intra);
            position += 1;
        }
        let stride = if i < 4 {
            self.out.stride
        } else {
            self.out.stride / 2
        };
        let (col, row) = (n % self.cols, n / self.cols);
        let at = if i < 4 {
            (row * 16 + (i >> 1) * 8) * stride + col * 16 + (i & 1) * 8
        } else {
            row * 8 * stride + col * 8
        };
        let plane = &mut self.out.planes[i.saturating_sub(3)];
        if self.block[1..] == [0; 63] {
            // A flat block, the most common case.
            let v = (self.block[0] + 4) >> 3;
            for r in 0..8 {
                for p in &mut plane[at + r * stride..][..8] {
                    *p = (if intra { v } else { *p as i32 + v }).clamp(0, 255) as u8
                }
            }
            return Some(());
        }
        idct(&mut self.block);
        for (r, line) in self.block.as_chunks::<8>().0.iter().enumerate() {
            let d: &mut [u8; 8] = (&mut plane[at + r * stride..][..8]).try_into().unwrap();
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
        let value = if intra {
            (level * self.quantizer * m as i32) >> 3
        } else {
            ((2 * level + 1) * self.quantizer * m as i32) >> 4
        };
        // Even values are moved towards zero.
        let v = if value == 0 {
            0
        } else {
            ((value - 1) | 1).min(2047)
        };
        self.block[z] = if neg { -v } else { v };
    }
    pub(super) fn decode(&mut self, d: &[u8], row: usize) -> Option<()> {
        let mut bits = Bits { data: d, at: 0 };
        self.quantizer = bits.get(5) as i32;
        while bits.get(1) != 0 {
            bits.get(8);
            if bits.over() {
                return None;
            }
        }
        let mut block = (row * self.cols).wrapping_sub(1);
        let mut first = true;
        let mut last = FORWARD;
        loop {
            let mut step = 0;
            loop {
                match self.tables.address.read(&mut bits)? {
                    STUFFING => {}
                    ESCAPE => step += 33,
                    v => {
                        step += v as usize;
                        break;
                    }
                }
                if bits.over() {
                    return None;
                }
            }
            if !first && step > 1 {
                self.dc = [128; 3];
                if self.header.kind == 2 {
                    self.motion = [[0; 2]; 2];
                    last = FORWARD
                }
                for _ in 1..step {
                    block += 1;
                    if block >= self.cols * self.rows {
                        return None;
                    }
                    self.compensate(block, last);
                }
                block += 1;
            } else {
                block = block.wrapping_add(step)
            }
            first = false;
            if block >= self.cols * self.rows {
                return None;
            }
            let kind = self.tables.types[self.header.kind as usize - 1].read(&mut bits)?;
            if kind & QUANT != 0 {
                self.quantizer = bits.get(5) as i32
            }
            if kind & INTRA != 0 {
                self.motion = [[0; 2]; 2];
                for i in 0..6 {
                    self.residual(&mut bits, block, i, true)?
                }
            } else {
                self.dc = [128; 3];
                if kind & FORWARD != 0 {
                    self.vector(&mut bits, 0)?
                } else if self.header.kind == 2 {
                    self.motion[0] = [0; 2]
                }
                if kind & BACKWARD != 0 {
                    self.vector(&mut bits, 1)?
                }
                last = if self.header.kind == 2 {
                    FORWARD
                } else {
                    kind & (FORWARD | BACKWARD)
                };
                self.compensate(block, last);
                let c = if kind & PATTERN != 0 {
                    self.tables.coded.read(&mut bits)?
                } else {
                    0
                };
                for i in 0..6 {
                    if c >> (5 - i) & 1 != 0 {
                        self.residual(&mut bits, block, i, false)?
                    }
                }
            }
            if bits.peek() >> 9 == 0 {
                return Some(());
            }
        }
    }
}
