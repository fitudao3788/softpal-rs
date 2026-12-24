//! MPEG-1 program stream demultiplexer and video decoder (ISO 11172-1/-2).
use std::io::{BufReader, Read, Seek, SeekFrom, Take};

// ---- program stream -----------------------------------------------------------------------
/// Yields the payload of the packets of one elementary stream.
pub struct Demux<R> {
    r: BufReader<R>,
    video: bool,
    left: u64,
}

pub trait Input: Read + Seek + Send {}
impl<T: Read + Seek + Send> Input for T {}

/// A part of a file, seekable within itself.
pub struct Section<R> {
    r: Take<R>,
    start: u64,
    len: u64,
}
impl<R: Read + Seek> Section<R> {
    pub fn new(mut r: R, start: u64, len: u64) -> std::io::Result<Self> {
        r.seek(SeekFrom::Start(start))?;
        Ok(Self {
            r: r.take(len),
            start,
            len,
        })
    }
}
impl<R: Read> Read for Section<R> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.r.read(b)
    }
}
impl<R: Read + Seek> Seek for Section<R> {
    fn seek(&mut self, p: SeekFrom) -> std::io::Result<u64> {
        let at = self.len - self.r.limit();
        let to = match p {
            SeekFrom::Start(n) => n as i64,
            SeekFrom::Current(n) => at as i64 + n,
            SeekFrom::End(n) => self.len as i64 + n,
        };
        let to = u64::try_from(to)
            .map_err(|_| std::io::ErrorKind::InvalidInput)?
            .min(self.len);
        self.r.get_mut().seek(SeekFrom::Start(self.start + to))?;
        self.r.set_limit(self.len - to);
        Ok(to)
    }
}

impl<R: Read + Seek> Demux<R> {
    pub fn new(r: R, video: bool) -> Self {
        Self {
            r: BufReader::with_capacity(1 << 16, r),
            video,
            left: 0,
        }
    }
    pub fn rewind(&mut self) -> bool {
        self.left = 0;
        self.r.seek(SeekFrom::Start(0)).is_ok()
    }
    fn byte(&mut self) -> Option<u8> {
        let mut b = [0];
        self.r.read_exact(&mut b).ok()?;
        Some(b[0])
    }
    fn skip(&mut self, n: i64) -> Option<()> {
        self.r.seek_relative(n).ok()
    }
    /// Finds the next packet of the wanted stream and leaves the reader at its payload.
    fn packet(&mut self) -> Option<()> {
        loop {
            let mut zeros = 0;
            let id = loop {
                match self.byte()? {
                    0 => zeros += 1,
                    1 if zeros >= 2 => break self.byte()?,
                    _ => zeros = 0,
                }
            };
            match id {
                0xb9 => continue,
                0xba => {
                    if self.byte()? >> 6 == 1 {
                        self.skip(8)?;
                        let n = self.byte()? & 7;
                        self.skip(n as i64)?
                    } else {
                        self.skip(7)?
                    }
                    continue;
                }
                0xbb.. => {}
                _ => continue,
            }
            let mut n = (self.byte()? as i64) << 8 | self.byte()? as i64;
            if (id & 0xf0 == 0xe0) != self.video || (id & 0xe0 == 0xc0) == self.video {
                self.skip(n)?;
                continue;
            }
            let mut b = self.byte()?;
            n -= 1;
            while b == 0xff && n > 0 {
                b = self.byte()?;
                n -= 1
            }
            if b >> 6 == 2 {
                self.byte()?;
                let h = self.byte()? as i64;
                self.skip(h)?;
                n -= 2 + h;
            } else {
                if b >> 6 == 1 {
                    self.byte()?;
                    b = self.byte()?;
                    n -= 2
                }
                let h = match b >> 4 {
                    2 => 4,
                    3 => 9,
                    _ => 0,
                };
                self.skip(h)?;
                n -= h;
            }
            if n > 0 {
                self.left = n as u64;
                return Some(());
            }
        }
    }
    /// Appends the next piece of the stream; false at the end.
    pub fn read_into(&mut self, v: &mut Vec<u8>) -> bool {
        if self.left == 0 && self.packet().is_none() {
            return false;
        }
        let n = std::mem::take(&mut self.left);
        matches!(self.r.by_ref().take(n).read_to_end(v), Ok(k) if k > 0)
    }
}

// ---- bits and tables ------------------------------------------------------------------------
struct Bits<'a> {
    d: &'a [u8],
    at: usize,
}
impl Bits<'_> {
    /// The next 32 bits, zeros behind the end.
    #[inline]
    fn peek(&self) -> u32 {
        let i = self.at >> 3;
        let v = match self.d.get(i..i + 8) {
            Some(b) => u64::from_be_bytes(b.try_into().unwrap()),
            None => (0..8).fold(0, |v, k| v << 8 | self.d.get(i + k).copied().unwrap_or(0) as u64),
        };
        (v << (self.at & 7) >> 32) as u32
    }
    #[inline]
    fn get(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let v = self.peek() >> (32 - n);
        self.at += n as usize;
        v
    }
    fn over(&self) -> bool {
        self.at > self.d.len() * 8
    }
}

/// Lookup by the next `N` bits: value and code length, length 0 for invalid codes.
struct Vlc {
    bits: u32,
    t: Vec<(u16, u8)>,
}
impl Vlc {
    fn new(bits: u32, codes: &[(u16, &str)]) -> Self {
        let mut t = vec![(0, 0); 1 << bits];
        for (v, c) in codes {
            let n = bits - c.len() as u32;
            let first = usize::from_str_radix(c, 2).unwrap() << n;
            t[first..first + (1 << n)].fill((*v, c.len() as u8));
        }
        Self { bits, t }
    }
    #[inline]
    fn read(&self, b: &mut Bits) -> Option<u16> {
        let (v, n) = self.t[(b.peek() >> (32 - self.bits)) as usize];
        b.at += n as usize;
        (n != 0).then_some(v)
    }
}

const STUFFING: u16 = 34;
const ESCAPE: u16 = 35;
const ADDRESS: [(u16, &str); 35] = [
    (1, "1"),
    (2, "011"),
    (3, "010"),
    (4, "0011"),
    (5, "0010"),
    (6, "00011"),
    (7, "00010"),
    (8, "0000111"),
    (9, "0000110"),
    (10, "00001011"),
    (11, "00001010"),
    (12, "00001001"),
    (13, "00001000"),
    (14, "00000111"),
    (15, "00000110"),
    (16, "0000010111"),
    (17, "0000010110"),
    (18, "0000010101"),
    (19, "0000010100"),
    (20, "0000010011"),
    (21, "0000010010"),
    (22, "00000100011"),
    (23, "00000100010"),
    (24, "00000100001"),
    (25, "00000100000"),
    (26, "00000011111"),
    (27, "00000011110"),
    (28, "00000011101"),
    (29, "00000011100"),
    (30, "00000011011"),
    (31, "00000011010"),
    (32, "00000011001"),
    (33, "00000011000"),
    (STUFFING, "00000001111"),
    (ESCAPE, "00000001000"),
];
// Macroblock type flags.
const QUANT: u16 = 1;
const FORWARD: u16 = 2;
const BACKWARD: u16 = 4;
const PATTERN: u16 = 8;
const INTRA: u16 = 16;
const TYPE_I: [(u16, &str); 2] = [(INTRA, "1"), (INTRA | QUANT, "01")];
const TYPE_P: [(u16, &str); 7] = [
    (FORWARD | PATTERN, "1"),
    (PATTERN, "01"),
    (FORWARD, "001"),
    (INTRA, "00011"),
    (FORWARD | PATTERN | QUANT, "00010"),
    (PATTERN | QUANT, "00001"),
    (INTRA | QUANT, "000001"),
];
const TYPE_B: [(u16, &str); 11] = [
    (FORWARD | BACKWARD, "10"),
    (FORWARD | BACKWARD | PATTERN, "11"),
    (BACKWARD, "010"),
    (BACKWARD | PATTERN, "011"),
    (FORWARD, "0010"),
    (FORWARD | PATTERN, "0011"),
    (INTRA, "00011"),
    (FORWARD | BACKWARD | PATTERN | QUANT, "00010"),
    (FORWARD | PATTERN | QUANT, "000011"),
    (BACKWARD | PATTERN | QUANT, "000010"),
    (INTRA | QUANT, "000001"),
];
const CODED: [(u16, &str); 63] = [
    (60, "111"),
    (4, "1101"),
    (8, "1100"),
    (16, "1011"),
    (32, "1010"),
    (12, "10011"),
    (48, "10010"),
    (20, "10001"),
    (40, "10000"),
    (28, "01111"),
    (44, "01110"),
    (52, "01101"),
    (56, "01100"),
    (1, "01011"),
    (61, "01010"),
    (2, "01001"),
    (62, "01000"),
    (24, "001111"),
    (36, "001110"),
    (3, "001101"),
    (63, "001100"),
    (5, "0010111"),
    (9, "0010110"),
    (17, "0010101"),
    (33, "0010100"),
    (6, "0010011"),
    (10, "0010010"),
    (18, "0010001"),
    (34, "0010000"),
    (7, "00011111"),
    (11, "00011110"),
    (19, "00011101"),
    (35, "00011100"),
    (13, "00011011"),
    (49, "00011010"),
    (21, "00011001"),
    (41, "00011000"),
    (14, "00010111"),
    (50, "00010110"),
    (22, "00010101"),
    (42, "00010100"),
    (15, "00010011"),
    (51, "00010010"),
    (23, "00010001"),
    (43, "00010000"),
    (25, "00001111"),
    (37, "00001110"),
    (26, "00001101"),
    (38, "00001100"),
    (29, "00001011"),
    (45, "00001010"),
    (53, "00001001"),
    (57, "00001000"),
    (30, "00000111"),
    (46, "00000110"),
    (54, "00000101"),
    (58, "00000100"),
    (31, "000000111"),
    (47, "000000110"),
    (55, "000000101"),
    (59, "000000100"),
    (27, "000000011"),
    (39, "000000010"),
];
const MOTION: [(u16, &str); 17] = [
    (0, "1"),
    (1, "01"),
    (2, "001"),
    (3, "0001"),
    (4, "000011"),
    (5, "0000101"),
    (6, "0000100"),
    (7, "0000011"),
    (8, "000001011"),
    (9, "000001010"),
    (10, "000001001"),
    (11, "0000010001"),
    (12, "0000010000"),
    (13, "0000001111"),
    (14, "0000001110"),
    (15, "0000001101"),
    (16, "0000001100"),
];
const DC_LUMA: [(u16, &str); 9] = [
    (0, "100"),
    (1, "00"),
    (2, "01"),
    (3, "101"),
    (4, "110"),
    (5, "1110"),
    (6, "11110"),
    (7, "111110"),
    (8, "1111110"),
];
const DC_CHROMA: [(u16, &str); 9] = [
    (0, "00"),
    (1, "01"),
    (2, "10"),
    (3, "110"),
    (4, "1110"),
    (5, "11110"),
    (6, "111110"),
    (7, "1111110"),
    (8, "11111110"),
];
/// Run, level and code without the sign bit. The 15 and 16 bit rows with run 0 are generated.
const COEFF: [(u16, u16, &str); 86] = [
    (0, 1, "11"),
    (1, 1, "011"),
    (0, 2, "0100"),
    (2, 1, "0101"),
    (0, 3, "00101"),
    (3, 1, "00111"),
    (4, 1, "00110"),
    (1, 2, "000110"),
    (5, 1, "000111"),
    (6, 1, "000101"),
    (7, 1, "000100"),
    (0, 4, "0000110"),
    (2, 2, "0000100"),
    (8, 1, "0000111"),
    (9, 1, "0000101"),
    (0, 5, "00100110"),
    (0, 6, "00100001"),
    (1, 3, "00100101"),
    (3, 2, "00100100"),
    (10, 1, "00100111"),
    (11, 1, "00100011"),
    (12, 1, "00100010"),
    (13, 1, "00100000"),
    (0, 7, "0000001010"),
    (1, 4, "0000001100"),
    (2, 3, "0000001011"),
    (4, 2, "0000001111"),
    (5, 2, "0000001001"),
    (14, 1, "0000001110"),
    (15, 1, "0000001101"),
    (16, 1, "0000001000"),
    (0, 8, "000000011101"),
    (0, 9, "000000011000"),
    (0, 10, "000000010011"),
    (0, 11, "000000010000"),
    (1, 5, "000000011011"),
    (2, 4, "000000010100"),
    (3, 3, "000000011100"),
    (4, 3, "000000010010"),
    (6, 2, "000000011110"),
    (7, 2, "000000010101"),
    (8, 2, "000000010001"),
    (17, 1, "000000011111"),
    (18, 1, "000000011010"),
    (19, 1, "000000011001"),
    (20, 1, "000000010111"),
    (21, 1, "000000010110"),
    (0, 12, "0000000011010"),
    (0, 13, "0000000011001"),
    (0, 14, "0000000011000"),
    (0, 15, "0000000010111"),
    (1, 6, "0000000010110"),
    (1, 7, "0000000010101"),
    (2, 5, "0000000010100"),
    (3, 4, "0000000010011"),
    (5, 3, "0000000010010"),
    (9, 2, "0000000010001"),
    (10, 2, "0000000010000"),
    (22, 1, "0000000011111"),
    (23, 1, "0000000011110"),
    (24, 1, "0000000011101"),
    (25, 1, "0000000011100"),
    (26, 1, "0000000011011"),
    (1, 8, "000000000011111"),
    (1, 9, "000000000011110"),
    (1, 10, "000000000011101"),
    (1, 11, "000000000011100"),
    (1, 12, "000000000011011"),
    (1, 13, "000000000011010"),
    (1, 14, "000000000011001"),
    (1, 15, "0000000000010011"),
    (1, 16, "0000000000010010"),
    (1, 17, "0000000000010001"),
    (1, 18, "0000000000010000"),
    (6, 3, "0000000000010100"),
    (11, 2, "0000000000011010"),
    (12, 2, "0000000000011001"),
    (13, 2, "0000000000011000"),
    (14, 2, "0000000000010111"),
    (15, 2, "0000000000010110"),
    (16, 2, "0000000000010101"),
    (27, 1, "0000000000011111"),
    (28, 1, "0000000000011110"),
    (29, 1, "0000000000011101"),
    (30, 1, "0000000000011100"),
    (31, 1, "0000000000011011"),
];
const END: u16 = 0xffff;
const LONG: u16 = 0xfffe;

const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7,
    14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39,
    46, 53, 60, 61, 54, 47, 55, 62, 63,
];
/// In natural order.
const INTRA_MATRIX: [u8; 64] = [
    8, 16, 19, 22, 26, 27, 29, 34, 16, 16, 22, 24, 27, 29, 34, 37, 19, 22, 26, 27, 29, 34, 34, 38, 22, 22,
    26, 27, 29, 34, 37, 40, 22, 26, 27, 29, 32, 35, 40, 48, 26, 27, 29, 32, 35, 40, 48, 58, 26, 27, 29, 34,
    38, 46, 56, 69, 27, 29, 35, 38, 46, 56, 69, 83,
];

struct Tables {
    address: Vlc,
    types: [Vlc; 3],
    coded: Vlc,
    motion: Vlc,
    dc: [Vlc; 2],
    /** Codes up to 8 bits. */
    short: Vlc,
    /** Codes starting with six zeros. */
    long: Vlc,
}
impl Tables {
    fn new() -> Self {
        let run0: Vec<(u16, u16, String)> = (16..32)
            .map(|l| (0, l, format!("{:014b}", 47 - l)))
            .chain((32..41).map(|l| (0, l, format!("{:015b}", 56 - l))))
            .collect();
        let all: Vec<(u16, &str)> = COEFF
            .iter()
            .map(|c| (c.0 << 8 | c.1, c.2))
            .chain(run0.iter().map(|c| (c.0 << 8 | c.1, &c.2[..])))
            .chain([(END, "10"), (LONG, "000001")])
            .collect();
        let short: Vec<_> = all.iter().filter(|c| c.1.len() <= 8).copied().collect();
        let long: Vec<_> = all
            .iter()
            .filter(|c| c.1.len() > 8)
            .map(|c| (c.0, &c.1[6..]))
            .collect();
        Self {
            address: Vlc::new(11, &ADDRESS),
            types: [Vlc::new(2, &TYPE_I), Vlc::new(6, &TYPE_P), Vlc::new(6, &TYPE_B)],
            coded: Vlc::new(9, &CODED),
            motion: Vlc::new(10, &MOTION),
            dc: [Vlc::new(7, &DC_LUMA), Vlc::new(8, &DC_CHROMA)],
            short: Vlc::new(8, &short),
            long: Vlc::new(10, &long),
        }
    }
}

// ---- transform --------------------------------------------------------------------------------
fn idct(b: &mut [i32; 64]) {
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

// ---- pictures ---------------------------------------------------------------------------------
/// Planar 4:2:0 picture; planes are padded to whole macroblocks.
#[derive(Clone, Default)]
pub struct Picture {
    pub planes: [Vec<u8>; 3],
    pub stride: usize,
    pub width: usize,
    pub height: usize,
}

/// Copies (or averages into) a block from half-pel position `x`, `y` of the reference.
fn predict<const N: usize>(dst: &mut [u8], src: &[u8], stride: usize, at: usize, x: i32, y: i32, mix: bool) {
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
struct Header {
    kind: u32,
    full: [bool; 2],
    size: [u32; 2],
}

struct Slice<'a> {
    t: &'a Tables,
    h: Header,
    cols: usize,
    rows: usize,
    matrix: &'a [[u8; 64]; 2],
    out: &'a mut Picture,
    refs: [&'a Picture; 2],
    q: i32,
    dc: [i32; 3],
    mv: [[i32; 2]; 2],
    block: [i32; 64],
}
impl Slice<'_> {
    fn vector(&mut self, b: &mut Bits, dir: usize) -> Option<()> {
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
    fn compensate(&mut self, n: usize, dirs: u16) {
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
    fn residual(&mut self, b: &mut Bits, n: usize, i: usize, intra: bool) -> Option<()> {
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
    fn store(&mut self, z: usize, level: i32, neg: bool, m: u8, intra: bool) {
        let v = if intra {
            (level * self.q * m as i32) >> 3
        } else {
            ((2 * level + 1) * self.q * m as i32) >> 4
        };
        // Even values are moved towards zero.
        let v = if v == 0 { 0 } else { ((v - 1) | 1).min(2047) };
        self.block[z] = if neg { -v } else { v };
    }
    fn decode(&mut self, d: &[u8], row: usize) -> Option<()> {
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

/// Decodes a video stream picture by picture in display order.
pub struct Video<R> {
    demux: Demux<R>,
    /// Data not decoded yet, starting at a start code once `at` is applied.
    buf: Vec<u8>,
    at: usize,
    eof: bool,
    t: Tables,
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
            t: Tables::new(),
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
            if let Some(s) = begin {
                if let Some(e) = find(&self.buf, from) {
                    self.at = e;
                    return Some((s, e));
                }
                from = self.buf.len().saturating_sub(2).max(s);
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
        let mut b = Bits {
            d: &self.buf[d],
            at: 0,
        };
        let (w, h) = (b.get(12) as usize, b.get(12) as usize);
        b.get(4);
        let rate = [0, 23976, 24000, 25000, 29970, 30000, 50000, 59940, 60000]
            .get(b.get(4) as usize)
            .copied()
            .filter(|r| *r != 0)?;
        b.get(18 + 1 + 10 + 1);
        if w == 0 || h == 0 {
            return None;
        }
        for (i, default) in [INTRA_MATRIX, [16; 64]].into_iter().enumerate() {
            self.matrix[i] = default;
            if b.get(1) != 0 {
                for z in ZIGZAG {
                    self.matrix[i][z as usize] = b.get(8) as u8
                }
            }
        }
        self.rate = rate;
        if self.size != (w, h) {
            self.size = (w, h);
            let (s, r) = (w.div_ceil(16) * 16, h.div_ceil(16) * 16);
            let p = Picture {
                planes: [vec![0; s * r], vec![128; s * r / 4], vec![128; s * r / 4]],
                stride: s,
                width: w,
                height: h,
            };
            (self.past, self.next, self.cur) = (p.clone(), p.clone(), p);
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
                    let mut b = Bits {
                        d: &self.buf[s + 1..e],
                        at: 10,
                    };
                    let mut h = Header {
                        kind: b.get(3),
                        ..Default::default()
                    };
                    b.get(16);
                    for i in 0..(h.kind as usize).saturating_sub(1).min(2) {
                        h.full[i] = b.get(1) != 0;
                        h.size[i] = b.get(3).max(1) - 1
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
                    let mut sl = Slice {
                        t: &self.t,
                        h: self.header,
                        cols,
                        rows,
                        matrix: &self.matrix,
                        out: &mut self.cur,
                        refs,
                        q: 0,
                        dc: [128; 3],
                        mv: [[0; 2]; 2],
                        block: [0; 64],
                    };
                    sl.decode(&self.buf[s + 1..e], code as usize - 1);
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
        let mut o = vec![0; w * h * 4];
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
        if same && w % 2 == 0 {
            for (y, out) in o.chunks_exact_mut(w * 4).enumerate() {
                line(y, out)
            }
            return o;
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
        for (y, out) in o.chunks_exact_mut(w * 4).enumerate() {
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
        o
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
