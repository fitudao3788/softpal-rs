//! Fonts and text layout. A game either brings a pre-rendered font (Shift_JIS indexed offsets to
//! GLYPHMETRICS + 65-level coverage) or asks for one of four Windows fonts, for which the closest
//! installed one is rasterised in the same shape.
use crate::pac::{Assets, u32_at};
use skrifa::{
    DrawMemory, PathSink,
    font::glyph::outline::{ControlBoundsSink, DrawOptions, PathContourStart},
};
use std::{
    collections::HashMap,
    ops::Deref,
    sync::{Arc, Mutex, OnceLock},
};

/// Font type of the font that comes with the game.
pub const BUNDLED: i32 = 4;
/// Size at which outline fonts are rasterised.
const EM: i32 = 64;

pub enum Bits<'a> {
    Slice(&'a [u8]),
    Shared(Arc<[u8]>),
}
impl Deref for Bits<'_> {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Self::Slice(b) => b,
            Self::Shared(b) => b,
        }
    }
}
pub struct Glyph<'a> {
    pub w: i32,
    pub h: i32,
    pub x: i32,
    pub y: i32,
    pub advance: i32,
    pub stride: usize,
    pub bits: Bits<'a>,
}

enum Kind<'a> {
    Packed(&'a [u8]),
    Outline(&'static Outline),
}
pub struct Font<'a> {
    kind: Kind<'a>,
    symbols: Option<&'a Symbols>,
    /// Distinguishes fonts in glyph caches.
    pub id: u8,
    /// Font size the glyphs were rasterised at, without internal leading.
    pub height: i32,
    pub ascent: i32,
}

/// Names of the font files the script asked for.
#[derive(Default)]
pub struct Fonts {
    packed: Option<String>,
    symbols: Option<Symbols>,
    version: u8,
}
impl Fonts {
    pub fn load(&mut self, assets: &Assets, name: &str) -> bool {
        let n = format!("{name}.DAT");
        let ok = assets.get(&n).and_then(Font::packed).is_some();
        if ok {
            self.packed = Some(n);
            self.version = self.version.wrapping_add(8)
        }
        ok
    }
    pub fn unload(&mut self) {
        self.packed = None
    }
    pub fn load_symbols(&mut self, a: &Assets, name: &str) {
        self.symbols = a.find(name, &["TGA"]).and_then(|(_, d)| Symbols::parse(d));
        self.version = self.version.wrapping_add(8);
    }
    pub fn has_packed(&self) -> bool {
        self.packed.is_some()
    }
    /// The font of the given type, or whatever can stand in for it.
    pub fn get<'a>(&'a self, a: &'a Assets, kind: i32) -> Option<Font<'a>> {
        let packed = || a.get(self.packed.as_deref()?).and_then(Font::packed);
        let outline = |k: i32| {
            outline(k.clamp(0, 3) as usize).map(|o| Font {
                kind: Kind::Outline(o),
                symbols: None,
                id: k as u8,
                height: EM,
                ascent: EM * 55 / 64,
            })
        };
        let mut font = if (0..4).contains(&kind) {
            outline(kind).or_else(packed)
        } else {
            packed().or_else(|| outline(0))
        }?;
        font.symbols = self.symbols.as_ref();
        font.id |= self.version;
        Some(font)
    }
}

impl<'a> Font<'a> {
    pub fn packed(data: &'a [u8]) -> Option<Self> {
        // The file ends with a 56 byte TEXTMETRIC.
        let metrics = data.len().checked_sub(56)?;
        Some(Self {
            kind: Kind::Packed(data),
            symbols: None,
            id: BUNDLED as u8,
            height: (u32_at(data, metrics)? as i32 - u32_at(data, metrics + 12)? as i32).max(1),
            ascent: u32_at(data, metrics + 4)? as i32,
        })
    }
    pub fn glyph(&self, code: u16) -> Option<Glyph<'a>> {
        if let Some(n) = symbol(code) {
            return self.symbols?.glyph(n, self.height, self.ascent);
        }
        let data = match self.kind {
            Kind::Packed(d) => d,
            Kind::Outline(o) => return o.glyph(code),
        };
        let (hi, lo) = ((code >> 8) as usize, (code & 0xff) as usize);
        let i = if hi == 0 {
            lo
        } else {
            hi.checked_sub(0x80)? * 255 + lo
        };
        let first = u32_at(data, 0x20 * 4)? as usize;
        if i * 4 >= first {
            return None;
        }
        let o = u32_at(data, i * 4).filter(|&o| o != 0)? as usize;
        let field = |k: usize| u32_at(data, o + k * 4).map(|v| v as i32);
        let (w, h, size) = (field(0)?, field(1)?, field(5)? as usize);
        if !(0..512).contains(&w) || !(0..512).contains(&h) {
            return None;
        }
        let stride = size.checked_div(h as usize).unwrap_or(0) & !3;
        let bits = data.get(o + 24..(o + 24).checked_add(size)?)?;
        let w = if size == 0 { 0 } else { w.min(stride as i32) };
        Some(Glyph {
            w,
            h,
            x: field(2)?,
            y: field(3)?,
            advance: field(4)? & 0xffff,
            stride,
            bits: Bits::Slice(bits),
        })
    }
    /// Pen movement for a character in a label: whole pixels, and never less than the scaled bitmap.
    pub fn step(&self, code: u16, size: i32) -> i32 {
        match code {
            0x20 => return size / 2,
            0x8140 => return size,
            _ => {}
        }
        let Some(g) = self.glyph(code) else {
            return if code > 0xff { size } else { size / 2 };
        };
        let k = size as f32 / self.height as f32;
        let a = (g.advance as f32 * k) as i32;
        if matches!(self.kind, Kind::Packed(_)) && size != self.height && symbol(code).is_none() {
            a.max(((g.stride as f32 * k) as i32 + 3) & !3).max(1)
        } else {
            a
        }
    }
    /// Pen movement for a character drawn at `size`.
    pub fn advance(&self, code: u16, size: f32) -> f32 {
        self.glyph(code)
            .map_or(if code > 0xff { size } else { size / 2.0 }, |g| {
                g.advance as f32 * size / self.height as f32
            })
    }
}

/// `%0`..`%9` are pictures from an additional file.
fn symbol(code: u16) -> Option<usize> {
    (0x2530..=0x2539)
        .contains(&code)
        .then(|| (code - 0x2530) as usize)
}

/// A row of square 8-bit pictures.
struct Symbols {
    size: usize,
    stride: usize,
    bits: Arc<[u8]>,
}
impl Symbols {
    fn parse(data: &[u8]) -> Option<Self> {
        let w16 = |o: usize| crate::pac::u16_at(data, o).map(|v| v as usize);
        if data.get(2) != Some(&3) || data.get(16) != Some(&8) {
            return None;
        }
        let (w, h, at) = (w16(12)?, w16(14)?, 18 + data[0] as usize);
        if h == 0 || w < h {
            return None;
        }
        let pixels = data.get(at..at + w * h)?;
        let rows: Vec<&[u8]> = if data[17] & 0x20 != 0 {
            pixels.chunks_exact(w).collect()
        } else {
            pixels.chunks_exact(w).rev().collect()
        };
        Some(Self {
            size: h,
            stride: w,
            bits: rows
                .into_iter()
                .flatten()
                .map(|v| ((*v as u16 + 1) >> 2) as u8)
                .collect(),
        })
    }
    fn glyph<'a>(&self, n: usize, height: i32, ascent: i32) -> Option<Glyph<'a>> {
        if (n + 1) * self.size > self.stride {
            return None;
        }
        // Brought to the size of the surrounding font, like the other glyphs.
        let k = self.size as f32 / height as f32;
        let bits = (0..height)
            .flat_map(|y| (0..height).map(move |x| (x, y)))
            .map(|(x, y)| {
                let at = |v: i32| ((v as f32 + 0.5) * k) as usize;
                self.bits[at(y).min(self.size - 1) * self.stride + n * self.size + at(x).min(self.size - 1)]
            })
            .collect();
        Some(Glyph {
            w: height,
            h: height,
            x: 0,
            y: ascent,
            advance: height,
            stride: height as usize,
            bits: Bits::Shared(bits),
        })
    }
}

// ---- installed fonts ----------------------------------------------------------------------
#[derive(Clone)]
struct Raster {
    w: i32,
    h: i32,
    x: i32,
    y: i32,
    advance: i32,
    bits: Arc<[u8]>,
}
/// An installed font file.
pub struct Outline {
    font: skrifa::Font,
    kind: usize,
    glyphs: Mutex<HashMap<u16, Option<Raster>>>,
}

const GOTHIC: &[&str] = &[
    "MS Gothic",
    "BIZ UDGothic",
    "IPAGothic",
    "TakaoGothic",
    "VL Gothic",
    "Noto Sans Mono CJK JP",
    "Hiragino Sans",
    "Hiragino Kaku Gothic ProN",
    "Noto Sans CJK JP",
    "Noto Sans JP",
    "Yu Gothic",
    "Meiryo",
];
const MINCHO: &[&str] = &[
    "MS Mincho",
    "BIZ UDMincho",
    "IPAMincho",
    "TakaoMincho",
    "Hiragino Mincho ProN",
    "Noto Serif CJK JP",
    "Noto Serif JP",
    "Yu Mincho",
];
const PGOTHIC: &[&str] = &[
    "MS PGothic",
    "BIZ UDPGothic",
    "IPAPGothic",
    "TakaoPGothic",
    "VL PGothic",
];
const PMINCHO: &[&str] = &["MS PMincho", "BIZ UDPMincho", "IPAPMincho", "TakaoPMincho"];

fn outline(kind: usize) -> Option<&'static Outline> {
    static DB: OnceLock<fontdb::Database> = OnceLock::new();
    static FONTS: [OnceLock<Option<Outline>>; 4] = [const { OnceLock::new() }; 4];
    FONTS[kind]
        .get_or_init(|| {
            let db = DB.get_or_init(|| {
                let mut d = fontdb::Database::new();
                load_installed(&mut d);
                d
            });
            let names = [
                &[GOTHIC, &[]],
                &[MINCHO, GOTHIC],
                &[PGOTHIC, GOTHIC],
                &[PMINCHO, MINCHO],
            ][kind];
            names.iter().flat_map(|n| n.iter()).find_map(|n| {
                let id = db.query(&fontdb::Query {
                    families: &[fontdb::Family::Name(n)],
                    ..Default::default()
                })?;
                let font = db.with_face_data(id, |d, i| skrifa::Font::new(d.to_vec(), i))??;
                font.charmap().map_unicode('あ')?;
                Some(Outline {
                    font,
                    kind,
                    glyphs: Mutex::default(),
                })
            })
        })
        .as_ref()
}
#[cfg(not(target_os = "android"))]
fn load_installed(fonts: &mut fontdb::Database) {
    fonts.load_system_fonts()
}
/// Android has hundreds of fonts, and one of each kind for Japanese.
#[cfg(target_os = "android")]
fn load_installed(fonts: &mut fontdb::Database) {
    const FOLDER: &str = "/system/fonts";
    for file in ["NotoSansCJK-Regular.ttc", "NotoSerifCJK-Regular.ttc"] {
        if fonts.load_font_file(format!("{FOLDER}/{file}")).is_err() {
            return fonts.load_fonts_dir(FOLDER);
        }
    }
}
/// Looks for installed fonts ahead of time, which takes a moment.
pub fn warm_up() {
    std::thread::spawn(|| outline(0));
}

struct Pen {
    raster: ab_glyph_rasterizer::Rasterizer,
    scale_x: f32,
    scale_y: f32,
    origin_x: f32,
    origin_y: f32,
    at: ab_glyph_rasterizer::Point,
    first: ab_glyph_rasterizer::Point,
}
impl Pen {
    fn p(&self, x: f32, y: f32) -> ab_glyph_rasterizer::Point {
        ab_glyph_rasterizer::point(x * self.scale_x - self.origin_x, self.origin_y - y * self.scale_y)
    }
}
impl PathSink for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.at = self.p(x, y);
        self.first = self.at
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.p(x, y);
        self.raster.draw_line(self.at, p);
        self.at = p
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        let p = self.p(x, y);
        self.raster.draw_quad(self.at, self.p(a, b), p);
        self.at = p
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        let p = self.p(x, y);
        self.raster.draw_cubic(self.at, self.p(a, b), self.p(c, d), p);
        self.at = p
    }
    fn close(&mut self) {
        self.raster.draw_line(self.at, self.first);
        self.at = self.first
    }
}

impl Outline {
    fn glyph<'a>(&self, code: u16) -> Option<Glyph<'a>> {
        let mut g = self.glyphs.lock().unwrap_or_else(|e| e.into_inner());
        let drawn = g.entry(code).or_insert_with(|| self.raster(code)).clone()?;
        Some(Glyph {
            w: drawn.w,
            h: drawn.h,
            x: drawn.x,
            y: drawn.y,
            advance: drawn.advance,
            stride: drawn.w as usize,
            bits: Bits::Shared(drawn.bits),
        })
    }
    fn raster(&self, code: u16) -> Option<Raster> {
        let b = code.to_be_bytes();
        let c = encoding_rs::SHIFT_JIS
            .decode_without_bom_handling(if code > 0xff { &b } else { &b[1..] })
            .0
            .chars()
            .next()?;
        let id = self.font.charmap().map_unicode(c)?;
        let units = self.font.units_per_em() as f32;
        let scale = EM as f32 / units;
        // The original asks for an average width of half the height, which widens the proportional fonts.
        let average = self
            .font
            .metrics()
            .average_char_width
            .map(|w| w.to_f32())
            .filter(|w| *w > 0.0);
        let wide = if self.kind >= 2 {
            average.map_or(1.0, |w| (units / 2.0 / w).clamp(1.0, 1.25))
        } else {
            1.0
        };
        let sx = scale * wide;
        let natural = self.font.glyph_metrics().h_advance(id) * sx;
        // Types 0 and 1 are fixed pitch, whatever font stands in for them.
        let advance = if self.kind < 2 {
            if code > 0xff { EM } else { EM / 2 }
        } else {
            natural.round() as i32
        };
        let shift = if self.kind < 2 {
            (advance as f32 - natural) / 2.0
        } else {
            0.0
        };
        let glyph = self.font.outline_glyphs().get(id)?;
        let options = DrawOptions {
            contour_start: PathContourStart::ScanForward,
            ..Default::default()
        };
        let draw = |to: &mut dyn PathSink| glyph.draw(&options, DrawMemory::Scratch, to).ok();
        let mut bounds = ControlBoundsSink::new();
        draw(&mut bounds)?;
        // The space of some fonts is a single point.
        let area = bounds
            .bounding_box()
            .filter(|b| b.x_min < b.x_max && b.y_min < b.y_max);
        let Some(bb) = area else {
            return Some(Raster {
                w: 0,
                h: 0,
                x: 0,
                y: 0,
                advance,
                bits: Arc::new([]),
            });
        };
        let (x0, x1) = ((bb.x_min * sx).floor(), (bb.x_max * sx).ceil());
        let (y0, y1) = ((bb.y_min * scale).floor(), (bb.y_max * scale).ceil());
        // Mincho is requested bold, which Windows does by drawing it twice.
        let bold = if self.kind == 1 { 2 } else { 0 };
        let (w, h) = ((x1 - x0) as usize + 1, (y1 - y0) as usize + 1);
        if w > 512 || h > 512 {
            return None;
        }
        let zero = ab_glyph_rasterizer::point(0.0, 0.0);
        let mut pen = Pen {
            raster: ab_glyph_rasterizer::Rasterizer::new(w, h),
            scale_x: sx,
            scale_y: scale,
            origin_x: x0,
            origin_y: y1,
            at: zero,
            first: zero,
        };
        draw(&mut pen)?;
        let mut alpha = vec![0u8; (w + bold) * h];
        pen.raster.for_each_pixel_2d(|x, y, v| {
            for s in 0..=bold {
                let d = &mut alpha[y as usize * (w + bold) + x as usize + s];
                *d = (*d).max((v * 64.0).round().clamp(0.0, 64.0) as u8);
            }
        });
        Some(Raster {
            w: (w + bold) as i32,
            h: h as i32,
            x: (x0 + shift) as i32,
            y: y1 as i32,
            advance,
            bits: alpha.into(),
        })
    }
}

// ---- layout -------------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub code: u16,
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub color: Option<u32>,
    /// Outline of coloured text.
    pub edge: Option<u32>,
    /// Drawn in the system's font.
    pub ruby: bool,
}

/// Iterates over Shift_JIS characters as 16-bit codes.
pub fn codes(text: &[u8]) -> impl Iterator<Item = u16> + '_ {
    let mut i = 0;
    std::iter::from_fn(move || {
        let c = *text.get(i)?;
        let dbl = i + 1 < text.len()
            && (matches!(c, 0x81..=0x9f | 0xe0..=0xfc) || c == b'%' && text[i + 1].is_ascii_digit());
        i += 1 + dbl as usize;
        Some(if dbl {
            (c as u16) << 8 | text[i - 1] as u16
        } else {
            c as u16
        })
    })
}

/// Characters that must not begin a line.
const NO_LINE_START: &str = "　、。？！々ー―…）」』】ぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ";
fn forbidden(c: u16) -> bool {
    static LIST: OnceLock<Vec<u16>> = OnceLock::new();
    LIST.get_or_init(|| codes(&encoding_rs::SHIFT_JIS.encode(NO_LINE_START).0).collect())
        .contains(&c)
}
fn hex(b: &[u8]) -> Option<u32> {
    let d: String = b
        .iter()
        .skip_while(|c| !c.is_ascii_hexdigit())
        .take_while(|c| c.is_ascii_hexdigit())
        .take(6)
        .map(|&c| c as char)
        .collect();
    u32::from_str_radix(&d, 16).ok().map(|c| c | 0xff00_0000)
}

/// Text laid out for the message window. Coordinates are relative to the window's corner; every line but a
/// ruby starts below the gap.
#[derive(Default)]
pub struct Flow {
    pub glyphs: Vec<Placed>,
    /// Bottom of the last line.
    pub bottom: i32,
    /// Where the text ends.
    pub pen: (i32, i32),
    /// Pixels the pen travelled; this is what the display time is based on.
    pub length: i32,
    pub step: i32,
}

/// Lays out message text like the original: a line ends once the pen has reached `width`, so its last character
/// may stick out, and characters that must not begin a line are let through a little longer. Tags: `<br>`,
/// `<s N>`/`</s>` size, `<r ruby>`/`</r>`, `<c#fill,#outline>`/`</c>`, `<center>` and `<reset>`.
/// A `width` or `height` of 0 is unlimited.
pub fn layout(font: &Font, text: &[u8], size: f32, width: i32, height: i32, gap: i32) -> Flow {
    let base = size as i32;
    let (first, top) = if gap > 0 {
        (base + 3 + gap, gap + 1)
    } else {
        (base + 2, 0)
    };
    let mut flow = Flow {
        step: first,
        ..Default::default()
    };
    let (mut x, mut y, mut cur, mut drop, mut step, mut i) = (0, 0, base, 0, first, 0);
    let (mut color, mut edge) = (None, None);
    while i < text.len() {
        if text[i] == b'<'
            && let Some(e) = text[i..].iter().position(|&c| c == b'>')
        {
            let tag = &text[i + 1..i + e];
            i += e + 1;
            match tag {
                b"br" | b"BR" => {
                    y += step;
                    x = 0;
                    flow.length += (width - y).max(0)
                }
                b"center" => {
                    let w = measure(&text[i..], width, base);
                    x = (width - w) >> 1;
                    flow.length += x;
                    y = if height > 0 {
                        ((height - step) >> 1) - gap - top
                    } else {
                        y
                    };
                }
                b"reset" => (step, color, edge) = (first, None, None),
                b"/s" => (cur, drop) = (base, 0),
                b"/c" => (color, edge) = (None, None),
                [b'c', rest @ ..] => {
                    let mut v = rest.split(|&c| c == b',');
                    color = v.next().and_then(hex);
                    edge = v.next().and_then(hex);
                }
                [b'r', ruby @ ..] => {
                    // Ruby fills the gap above the line, in the system's font.
                    let wide = ruby.len() as i32 / 2 * gap;
                    if width > 0 && x + wide > width {
                        y += step;
                        x = 0;
                        flow.length += wide
                    }
                    let below = text[i..].windows(3).position(|w| w == b"</r").unwrap_or(0) as i32 / 2 * cur;
                    if gap > 0 {
                        let at = x + ((below - wide) >> 1).max(0);
                        place_ruby(font, ruby, (at, y), gap, (color, edge), &mut flow.glyphs)
                    }
                }
                [b's', rest @ ..] => {
                    let n = tag_size(rest).unwrap_or(base);
                    drop = (cur - n).max(0);
                    step += (n - cur).max(0);
                    cur = n;
                }
                _ => {}
            }
            continue;
        }
        let code = codes(&text[i..]).next().unwrap();
        i += if code > 0xff { 2 } else { 1 };
        if code == b'\n' as u16 {
            y += step;
            x = 0;
            continue;
        }
        if code < 0x20 {
            continue;
        }
        let advance = if code > 0xff {
            cur
        } else {
            font.step(code, cur) + 2
        };
        if width > 0 && x >= width && (!forbidden(code) || x - 2 + advance > cur + width) {
            y += step;
            x = 0;
            if height > 0 && y + step > height {
                break;
            }
            if code == 0x8140 {
                continue;
            }
        }
        flow.glyphs.push(Placed {
            code,
            x: x as f32,
            y: (y + top + drop) as f32,
            size: cur as f32,
            color,
            edge,
            ruby: false,
        });
        x += advance;
        flow.length += advance;
    }
    // The icon follows the text, or starts the next line if this one is full.
    flow.pen = if width > 0 && x > width {
        (0, y + step)
    } else {
        (x + 2, y)
    };
    flow.bottom = y + step;
    flow
}
/// `at` is the first character's place, `look` the color and the edge.
fn place_ruby(
    font: &Font,
    ruby: &[u8],
    (mut x, y): (i32, i32),
    size: i32,
    (color, edge): (Option<u32>, Option<u32>),
    glyphs: &mut Vec<Placed>,
) {
    for code in codes(ruby) {
        glyphs.push(Placed {
            code,
            x: x as f32,
            y: y as f32,
            size: size as f32,
            color,
            edge,
            ruby: true,
        });
        x += font.step(code, size);
    }
}
/// The number in `<s N>`, if it makes sense.
fn tag_size(rest: &[u8]) -> Option<i32> {
    let digits: String = rest
        .iter()
        .filter(|c| c.is_ascii_digit())
        .map(|&c| c as char)
        .collect();
    digits.parse().ok().filter(|size| (4..=400).contains(size))
}
/// Width of the text behind `<center>`.
fn measure(text: &[u8], width: i32, size: i32) -> i32 {
    let (mut w, mut cur, mut i) = (0, size, 0);
    while i < text.len() {
        if text[i] == b'<'
            && let Some(e) = text[i..].iter().position(|&c| c == b'>')
        {
            if text[i + 1] == b's'
                && let Some(n) = std::str::from_utf8(&text[i + 2..i + e])
                    .ok()
                    .and_then(|s| s.trim().parse().ok())
            {
                cur = n
            }
            i += e + 1;
            continue;
        }
        let code = codes(&text[i..]).next().unwrap();
        i += if code > 0xff { 2 } else { 1 };
        if w + if code > 0xff { cur } else { cur / 2 } > width {
            break;
        }
        w += if code > 0xff { cur } else { cur / 2 };
    }
    w
}
/// Lays out a label: natural widths, lines without a gap. Only `<br>` means something here.
/// Returns the glyphs and the size of the picture that holds them.
pub fn label(font: &Font, text: &[u8], size: i32) -> (Vec<Placed>, i32, i32) {
    let (mut o, mut x, mut y, mut wide, mut i) = (vec![], 0, 0, 0, 0);
    while i < text.len() {
        let mut line = text[i] == b'\n' || text[i] == b'\r';
        if text[i] == b'<'
            && let Some(e) = text[i..].iter().position(|&c| c == b'>')
        {
            line = matches!(&text[i + 1..i + e], b"br" | b"BR");
            i += e + 1;
            if !line {
                continue;
            }
        } else if line {
            i += 1
        }
        if line {
            (x, y) = (0, y + size);
            continue;
        }
        let code = codes(&text[i..]).next().unwrap();
        i += if code > 0xff { 2 } else { 1 };
        o.push(Placed {
            code,
            x: x as f32,
            y: y as f32,
            size: size as f32,
            color: None,
            edge: None,
            ruby: false,
        });
        x += font.step(code, size);
        wide = wide.max(x);
    }
    (o, wide + 2, y + size + 2)
}
/// Breaks a text for a label of the given size; what does not fit is cut off with an ellipsis.
pub fn wrap(font: &Font, text: &[u8], size: i32, width: i32, height: i32) -> Vec<u8> {
    let (mut o, mut x, mut y, mut i) = (vec![], 0, 0, 0);
    while i < text.len() {
        if text[i] == b'<'
            && let Some(e) = text[i..].iter().position(|&c| c == b'>')
        {
            i += e + 1;
            continue;
        }
        let code = codes(&text[i..]).next().unwrap();
        let n = if code > 0xff { 2 } else { 1 };
        o.extend(&text[i..i + n]);
        i += n;
        let advance = if code > 0xff {
            size
        } else {
            font.step(code, size) + 2
        };
        x += advance;
        if x + advance > width {
            (x, y) = (0, y + size + 2);
            if y + size + 2 > height {
                o.truncate(o.len().saturating_sub(2));
                o.extend([0x81, 0x63]);
                break;
            }
            o.push(b'\n');
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    /// One glyph (`A`) at 10 px, 5 px wide.
    fn font() -> Vec<u8> {
        let first = 256 * 4u32;
        let mut d = vec![0u8; first as usize];
        for c in [0x20usize, 0x41] {
            d[c * 4..c * 4 + 4].copy_from_slice(&first.to_le_bytes())
        }
        for v in [4u32, 1, 0, 8, 5, 4] {
            d.extend(v.to_le_bytes())
        }
        d.extend([64; 4]);
        for v in [10u32, 8, 2, 0] {
            d.extend(v.to_le_bytes())
        }
        d.extend([0; 40]);
        d
    }
    #[test]
    fn tags() {
        let d = font();
        let f = Font::packed(&d).unwrap();
        // Single byte characters are two pixels further apart than in a label.
        let g = layout(&f, b"A<c#102030,#0a0b0c>A</c>A<br><s 20>A<s 5>A", 10.0, 0, 0, 0).glyphs;
        assert_eq!(
            g.iter().map(|p| (p.x, p.y, p.size)).collect::<Vec<_>>(),
            [
                (0.0, 0.0, 10.0),
                (7.0, 0.0, 10.0),
                (14.0, 0.0, 10.0),
                (0.0, 12.0, 20.0),
                (12.0, 27.0, 5.0)
            ]
        );
        assert_eq!(
            (g[1].color, g[1].edge, g[2].color),
            (Some(0xff10_2030), Some(0xff0a_0b0c), None)
        );
        assert_eq!(layout(&f, b"<center>AA", 10.0, 30, 0, 0).glyphs[0].x, 10.0);
        // A gap leaves room for ruby, which is centred on the text below it.
        let t = encoding_rs::SHIFT_JIS.encode("<rル>漢字</r>").0;
        let g = layout(&f, &t, 10.0, 100, 0, 6).glyphs;
        assert_eq!(
            g.iter().map(|p| (p.x, p.y, p.ruby)).collect::<Vec<_>>(),
            [(7.0, 0.0, true), (0.0, 7.0, false), (10.0, 7.0, false)]
        );
    }
    #[test]
    fn lines() {
        let d = font();
        let f = Font::packed(&d).unwrap();
        let at = |s: &str, w| {
            layout(&f, &encoding_rs::SHIFT_JIS.encode(s).0, 10.0, w, 0, 0)
                .glyphs
                .iter()
                .map(|p| (p.x as i32, p.y as i32))
                .collect::<Vec<_>>()
        };
        // The line ends when the pen has passed the width, not before a character would.
        assert_eq!(at("漢漢漢漢", 25), [(0, 0), (10, 0), (20, 0), (0, 12)]);
        assert_eq!(at("漢漢。漢", 20), [(0, 0), (10, 0), (20, 0), (0, 12)]);
        assert_eq!(layout(&f, b"AA<br>A", 10.0, 50, 0, 0).length, 14 + 38 + 7);
        let (g, w, h) = label(&f, b"AA<br>A", 10);
        assert_eq!((g[2].x, g[2].y, w, h), (0.0, 10.0, 12, 22));
        assert_eq!(
            wrap(&f, &encoding_rs::SHIFT_JIS.encode("漢漢漢漢漢漢").0, 10, 20, 24),
            encoding_rs::SHIFT_JIS.encode("漢漢\n漢…").0.as_ref()
        );
    }
    #[test]
    fn symbols() {
        assert_eq!(codes(b"%3%a").collect::<Vec<_>>(), [0x2533, 0x25, 0x61]);
        let mut t = vec![0u8; 18];
        (t[2], t[12], t[14], t[16], t[17]) = (3, 4, 2, 8, 0x20);
        t.extend([0, 0, 255, 0, 0, 0, 0, 255]);
        let s = Symbols::parse(&t).unwrap();
        let g = s.glyph(1, 2, 2).unwrap();
        assert_eq!((&*g.bits, g.advance), (&[64, 0, 0, 64][..], 2));
        assert!(s.glyph(2, 2, 2).is_none());
    }
    #[test]
    fn installed_fonts_keep_the_grid() {
        // Nothing to check on systems without a Japanese font.
        let Some(o) = outline(0) else { return };
        let (a, b) = (o.glyph(0x82a0).unwrap(), o.glyph(b'0' as u16).unwrap());
        assert_eq!((a.advance, b.advance), (EM, EM / 2));
        assert!(a.bits.contains(&64) && a.w > EM / 2 && a.w <= EM + 2);
    }
}
