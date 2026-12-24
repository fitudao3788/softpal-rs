//! Pictures as lists of layers, and the deterministic painter for the processor. Rows are split into bands and blended in parallel.
use crate::{
    font::{Font, Placed, label},
    pac::Assets,
    pgd::{self, Image},
    scene::{Draw, OpKind, Source, height, width},
};
use rayon::prelude::*;
use std::{collections::HashMap, sync::Arc};

/// Decoded image plus the horizontal span of non-transparent pixels for each row.
pub struct Surface {
    pub img: Image,
    spans: Vec<(u32, u32)>,
    pub opaque: bool,
}

impl Surface {
    pub fn new(img: Image) -> Self {
        let spans: Vec<_> = img
            .bgra
            .chunks_exact((img.width as usize * 4).max(4))
            .map(|r| {
                let a = r.as_chunks::<4>().0;
                let s = a.iter().position(|p| p[3] != 0).unwrap_or(a.len());
                let e = a.iter().rposition(|p| p[3] != 0).map_or(s, |e| e + 1);
                (s as u32, e as u32)
            })
            .collect();
        let opaque = !img.alpha || img.bgra.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
        Self { img, spans, opaque }
    }
    /// Size of one sheet cell.
    pub fn cell(&self) -> (i32, i32) {
        let (w, h) = (self.img.width as i32, self.img.height as i32);
        let (cw, ch) = (self.img.canvas.0 as i32, self.img.canvas.1 as i32);
        (
            if cw > 0 && cw <= w { cw } else { w },
            if ch > 0 && ch <= h { ch } else { h },
        )
    }
}

pub struct Cache {
    map: HashMap<Source, (Arc<Surface>, u64)>,
    bytes: usize,
    clock: u64,
    pub limit: usize,
    glyphs: HashMap<(u8, u16, u32, Pass), Arc<Mask>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Pass {
    Fill,
    Outline,
    Shadow,
}
/// Colours of a text and its effect: 0 none, 1 outline, 2 shadow.
#[derive(Clone, Copy)]
pub struct Ink {
    pub fg: u32,
    pub edge: u32,
    pub effect: i32,
}
impl Ink {
    pub fn plain(fg: u32) -> Self {
        Self {
            fg,
            edge: 0,
            effect: 0,
        }
    }
    fn passes(self) -> impl Iterator<Item = (Pass, u32)> {
        let under = match self.effect {
            1 => Some(Pass::Outline),
            2 => Some(Pass::Shadow),
            _ => None,
        };
        under
            .map(|p| (p, self.edge))
            .into_iter()
            .chain([(Pass::Fill, self.fg)])
    }
}
/// Text appears behind a soft edge that moves along the lines, which count as one after another.
#[derive(Clone, Copy, PartialEq)]
pub struct Reveal {
    pub at: i32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub step: i32,
}
impl Reveal {
    fn alpha(self, x: i32, y: i32, a: u8) -> u8 {
        let t = (y - self.y).max(0) / self.step.max(1) * self.width + x - self.x;
        let full = (self.at - 64).max(0);
        if full > t {
            a
        } else if self.at > t {
            ((a as i32 * (full - t + 64).clamp(0, 64)) >> 6) as u8
        } else {
            0
        }
    }
}

/// Coverage bitmap of one glyph at its final size, relative to the pen position.
pub struct Mask {
    x: i32,
    y: i32,
    pub w: usize,
    pub h: usize,
    pub a: Vec<u8>,
}

/// Something shared that counts as equal only if it is the same thing.
pub struct Shared<T>(pub Arc<T>);
impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
impl<T> PartialEq for Shared<T> {
    fn eq(&self, o: &Self) -> bool {
        Arc::ptr_eq(&self.0, &o.0)
    }
}
impl<T> std::ops::Deref for Shared<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}
/// XRGB pixels of a whole screen.
pub type Pixels = Shared<Vec<u32>>;

/// Part `rect` of a picture on the screen.
#[derive(Clone, PartialEq)]
pub struct Quad {
    /// Names the same thing in successive pictures; 0 for what does not move evenly.
    pub id: i64,
    /// Painted between whole positions, too.
    pub fine: bool,
    pub surf: Shared<Surface>,
    pub rect: [i32; 4],
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub rot: f32,
    pub color: u32,
    pub blend: i32,
    pub wave: Option<[f32; 3]>,
}
impl Quad {
    /// Neither scaled nor turned: pixels go to whole positions.
    pub fn straight(&self) -> bool {
        self.scale == 1.0 && self.rot == 0.0 && self.wave.is_none() && !self.fine
    }
}
#[derive(Clone, PartialEq)]
pub struct Glyph {
    pub mask: Shared<Mask>,
    pub x: i32,
    pub y: i32,
    pub color: u32,
}

#[derive(Clone, PartialEq)]
pub enum Layer {
    Quad(Quad),
    Text {
        glyphs: Vec<Glyph>,
        alpha: u32,
        reveal: Option<Reveal>,
    },
    /// Left, top, right, bottom and colour.
    Box([i32; 4], u32),
    /// Halves the brightness this many times.
    Dim(u32),
    Ripple([f32; 3]),
    /// Tint towards a colour by t/256.
    Fill(u32, u32),
    /// The changes of the screen, all from an old picture.
    Fade(Pixels, u32),
    ClosingBox(Pixels, f32),
    Mosaic(Pixels, u32),
    Rule(Pixels, Shared<Surface>, u32),
}

/// A picture as what is put on a black screen one after another. Equal layers give equal pixels.
#[derive(Clone, Default, PartialEq)]
pub struct Frame {
    pub layers: Vec<Layer>,
}

impl Frame {
    /// Adds pictures, back to front.
    pub fn draw(&mut self, a: &Assets, cache: &mut Cache, draws: &[Draw]) {
        self.layers.extend(
            draws
                .iter()
                .filter(|d| d.color >> 24 != 0 && d.scale > 0.0)
                .filter_map(|d| {
                    let surf = cache.get(a, &d.src)?;
                    let (iw, ih) = (surf.img.width as i32, surf.img.height as i32);
                    let r = d.rect.unwrap_or_else(|| {
                        let (cw, ch) = surf.cell();
                        let (cols, rows) = ((iw / cw).max(1), (ih / ch).max(1));
                        let col = (d.cell.0 + d.cell.1 / rows).clamp(0, cols - 1);
                        let (cx, cy) = (col * cw, d.cell.1.rem_euclid(rows) * ch);
                        [cx, cy, cx + cw, cy + ch]
                    });
                    let rect = [
                        r[0].clamp(0, iw),
                        r[1].clamp(0, ih),
                        r[2].clamp(0, iw),
                        r[3].clamp(0, ih),
                    ];
                    let (x, y, scale, rot, color, blend, wave) =
                        (d.x, d.y, d.scale, d.rot, d.color, d.blend, d.wave);
                    (rect[2] > rect[0] && rect[3] > rect[1]).then(|| {
                        Layer::Quad(Quad {
                            id: d.id,
                            fine: false,
                            surf: Shared(surf),
                            rect,
                            x,
                            y,
                            scale,
                            rot,
                            color,
                            blend,
                            wave,
                        })
                    })
                }),
        );
    }
    /// Adds text. `ruby` is the font of the small characters above a line.
    #[allow(clippy::too_many_arguments)]
    pub fn text(
        &mut self,
        cache: &mut Cache,
        f: &Font,
        ruby: Option<&Font>,
        text: &[Placed],
        (x, y): (i32, i32),
        ink: Ink,
        alpha: u32,
        reveal: Option<Reveal>,
    ) {
        if alpha == 0 {
            return;
        }
        let mut glyphs = Vec::with_capacity(text.len() * 2);
        for (pass, color) in ink.passes() {
            for p in text {
                let f = if p.ruby { ruby.unwrap_or(f) } else { f };
                let m = cache.mask(f, p.code, p.size, pass);
                if m.a.is_empty() {
                    continue;
                }
                let color = if pass == Pass::Fill {
                    p.color.unwrap_or(color)
                } else {
                    p.edge.unwrap_or(color)
                };
                glyphs.push(Glyph {
                    x: x + p.x.round() as i32 + m.x,
                    y: y + p.y.round() as i32 + m.y,
                    mask: Shared(m),
                    color,
                });
            }
        }
        if !glyphs.is_empty() {
            self.layers.push(Layer::Text {
                glyphs,
                alpha,
                reveal,
            })
        }
    }
    /// Paints an XRGB buffer of the size of the screen.
    pub fn paint(&self, out: &mut [u32]) {
        out.fill(0);
        let mut rest = &self.layers[..];
        while let Some(s) = rest.first() {
            let quads: Vec<&Quad> = rest
                .iter()
                .map_while(|s| if let Layer::Quad(q) = s { Some(q) } else { None })
                .collect();
            rest = &rest[quads.len().max(1)..];
            match s {
                Layer::Quad(_) => {
                    let band = 48;
                    out.par_chunks_mut(width() as usize * band)
                        .enumerate()
                        .for_each(|(i, buf)| {
                            for q in &quads {
                                draw_band(q, (i * band) as i32, buf)
                            }
                        });
                }
                Layer::Text {
                    glyphs,
                    alpha,
                    reveal,
                } => {
                    for g in glyphs {
                        draw_glyph(g, *alpha, *reveal, out)
                    }
                }
                Layer::Box([x0, y0, x1, y1], c) => {
                    for y in *y0.max(&0)..*y1.min(&(height() as i32)) {
                        for x in *x0.max(&0)..*x1.min(&(width() as i32)) {
                            out[y as usize * width() as usize + x as usize] = *c
                        }
                    }
                }
                Layer::Dim(n) => out.iter_mut().for_each(|p| *p = *p >> n & (255 >> n) * 0x01_0101),
                Layer::Ripple(w) => ripple(out, *w),
                Layer::Fill(c, t) => fill(out, *c, *t),
                Layer::Fade(from, a) => crossfade(from, out, *a),
                Layer::ClosingBox(from, size) => closing_box(from, out, *size),
                Layer::Mosaic(from, n) => mosaic(from, out, *n),
                Layer::Rule(from, mask, th) => rule(from, out, mask, *th),
            }
        }
    }
    pub fn pixels(&self) -> Pixels {
        let mut v = vec![0; (width() * height()) as usize];
        self.paint(&mut v);
        Shared(Arc::new(v))
    }
}

fn draw_glyph(g: &Glyph, alpha: u32, reveal: Option<Reveal>, out: &mut [u32]) {
    for (j, row) in g.mask.a.chunks_exact(g.mask.w.max(1)).enumerate() {
        let dy = g.y + j as i32;
        if dy < 0 || dy >= height() as i32 {
            continue;
        }
        for (i, &a) in row.iter().enumerate() {
            let dx = g.x + i as i32;
            if a == 0 || dx < 0 || dx >= width() as i32 {
                continue;
            }
            let (a, c) = (reveal.map_or(a, |r| r.alpha(dx, dy, a)), g.color);
            if a > 0 {
                blend(
                    &mut out[dy as usize * width() as usize + dx as usize],
                    [c as u8, (c >> 8) as u8, (c >> 16) as u8, a],
                    [255, 255, 255, alpha],
                    0,
                )
            }
        }
    }
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            map: HashMap::new(),
            bytes: 0,
            clock: 0,
            limit: 384 << 20,
            glyphs: HashMap::new(),
        }
    }
}

const EXTS: &[&str] = &["PGD", "TGA", "BMP"];

impl Cache {
    pub fn get(&mut self, a: &Assets, s: &Source) -> Option<Arc<Surface>> {
        self.clock += 1;
        if let Some(e) = self.map.get_mut(s) {
            e.1 = self.clock;
            return Some(e.0.clone());
        }
        let v = Arc::new(Surface::new(self.build(a, s)?));
        self.bytes += v.img.bgra.len();
        self.map.insert(s.clone(), (v.clone(), self.clock));
        while self.bytes > self.limit && self.map.len() > 1 {
            let old = self
                .map
                .iter()
                .filter(|(k, _)| !matches!(k, Source::Shot(_) | Source::Movie(_)))
                .min_by_key(|(_, v)| v.1);
            let Some(k) = old.map(|(k, _)| k.clone()) else {
                break;
            };
            self.bytes -= self.map.remove(&k).unwrap().0.img.bgra.len();
        }
        Some(v)
    }
    /// Drops drawn text after the bundled font changed.
    pub fn forget_text(&mut self) {
        self.glyphs.clear();
        let bytes = &mut self.bytes;
        self.map.retain(|k, v| {
            let keep = !matches!(k, Source::Text { .. });
            if !keep {
                *bytes -= v.0.img.bgra.len()
            }
            keep
        });
    }
    /// Keeps a copy of a frame; only the four most recent ones are retained.
    pub fn set_shot(&mut self, id: u64, frame: &[u32]) {
        let bgra: Vec<u8> = frame
            .iter()
            .flat_map(|p| (p | 0xff00_0000).to_le_bytes())
            .collect();
        self.bytes += bgra.len();
        let img = Image {
            x: 0,
            y: 0,
            width: width(),
            height: height(),
            canvas: (width(), height()),
            alpha: false,
            bgra,
        };
        self.map.insert(
            Source::Shot(id),
            (
                Arc::new(Surface {
                    spans: vec![(0, width()); height() as usize],
                    opaque: true,
                    img,
                }),
                self.clock,
            ),
        );
        if let Some((s, _)) = self.map.remove(&Source::Shot(id.wrapping_sub(4))) {
            self.bytes -= s.img.bgra.len()
        }
    }
    fn mask(&mut self, f: &Font, code: u16, size: f32, pass: Pass) -> Arc<Mask> {
        let key = (f.id, code, size.to_bits(), pass);
        if let Some(m) = self.glyphs.get(&key) {
            return m.clone();
        }
        if self.glyphs.len() > 8192 {
            self.glyphs.clear()
        }
        let m = if pass == Pass::Shadow {
            let b = self.mask(f, code, size, Pass::Fill);
            Mask {
                x: b.x + 1,
                y: b.y + 1,
                w: b.w,
                h: b.h,
                a: b.a.clone(),
            }
        } else if pass == Pass::Outline {
            // The glyph moved by one pixel in each of the four directions.
            let b = self.mask(f, code, size, Pass::Fill);
            let (w, h) = (b.w + 2, b.h + 2);
            let mut a = vec![0u8; w * h];
            for y in 0..b.h {
                for x in 0..b.w {
                    let v = b.a[y * b.w + x];
                    if v == 0 {
                        continue;
                    }
                    for (i, j) in [(1, 0), (0, 1), (2, 1), (1, 2)] {
                        let d = &mut a[(y + j) * w + x + i];
                        *d = (*d).max(v)
                    }
                }
            }
            Mask {
                x: b.x - 1,
                y: b.y - 1,
                w,
                h,
                a,
            }
        } else {
            let (pad, dim) = (size.ceil() as usize, size.ceil() as usize * 3 + 2);
            let mut a = vec![0u8; dim * dim];
            let p = Placed {
                code,
                x: pad as f32,
                y: pad as f32,
                size,
                color: None,
                edge: None,
                ruby: false,
            };
            glyph(f, &p, (dim, dim), |o, c| a[o] = c, 0.0, 0.0);
            // Trim to the used rows and columns.
            let used = |r: &[usize]| r.first().zip(r.last()).map_or((0, 0), |(a, b)| (*a, b + 1));
            let rows: Vec<usize> = (0..dim)
                .filter(|y| a[y * dim..(y + 1) * dim].iter().any(|v| *v != 0))
                .collect();
            let cols: Vec<usize> = (0..dim)
                .filter(|x| (0..dim).any(|y| a[y * dim + x] != 0))
                .collect();
            let ((y0, y1), (x0, x1)) = (used(&rows), used(&cols));
            let t = (y0..y1)
                .flat_map(|y| a[y * dim + x0..y * dim + x1].iter().copied())
                .collect();
            Mask {
                x: x0 as i32 - pad as i32,
                y: y0 as i32 - pad as i32,
                w: x1 - x0,
                h: y1 - y0,
                a: t,
            }
        };
        let m = Arc::new(m);
        self.glyphs.insert(key, m.clone());
        m
    }
    /// Swaps in a decoded movie frame without copying it.
    pub fn set_movie(&mut self, id: i32, (width, height): (u32, u32), bgra: &mut Vec<u8>) {
        let img = Image {
            x: 0,
            y: 0,
            width,
            height,
            canvas: (width, height),
            alpha: false,
            bgra: std::mem::take(bgra),
        };
        let n = img.bgra.len();
        let s = Arc::new(Surface {
            spans: vec![(0, width); height as usize],
            opaque: true,
            img,
        });
        let old = self
            .map
            .insert(Source::Movie(id), (s, self.clock))
            .map_or(0, |(s, _)| s.img.bgra.len());
        self.bytes = self.bytes + n - old;
    }
    pub fn peek(&self, s: &Source) -> Option<&Surface> {
        self.map.get(s).map(|v| &*v.0)
    }
    fn build(&mut self, a: &Assets, s: &Source) -> Option<Image> {
        let blank = |w: u32, h: u32, c: u32| Image {
            x: 0,
            y: 0,
            width: w,
            height: h,
            canvas: (w, h),
            alpha: true,
            bgra: c.to_le_bytes().repeat(w as usize * h as usize),
        };
        Some(match s {
            Source::File(n) => {
                let (_, d) = a.find(n, EXTS)?;
                pgd::decode_any(d, &|b| a.get(b)).ok()?
            }
            Source::Raw(w, h, d) => Image {
                bgra: d.clone(),
                ..blank(*w, *h, 0)
            },
            Source::Movie(_) | Source::Shot(_) => return None,
            Source::Filter(b, k) => filter(self.get(a, b)?.img.clone(), *k),
            &Source::Solid(w, h, c) => blank(w.min(4096), h.min(4096), c),
            Source::Text {
                text,
                size,
                color,
                edge,
                effect,
                font,
                width,
                height,
            } => {
                let mut i = blank(*width, *height, color & 0xff_ffff);
                let f = a.font(*font)?;
                let (g, ..) = label(&f, text, *size as i32);
                for (pass, color) in (Ink {
                    fg: *color,
                    edge: *edge,
                    effect: *effect,
                })
                .passes()
                {
                    for p in &g {
                        let m = self.mask(&f, p.code, p.size, pass);
                        let (px, py) = (1 + p.x as i32 + m.x, 1 + p.y as i32 + m.y);
                        for (o, &c) in m.a.iter().enumerate().filter(|c| *c.1 != 0) {
                            let (x, y) = (px + (o % m.w) as i32, py + (o / m.w) as i32);
                            if x < 0 || y < 0 || x >= *width as i32 || y >= *height as i32 {
                                continue;
                            }
                            let d = (y as usize * *width as usize + x as usize) * 4;
                            over(
                                &mut i.bgra[d..d + 4],
                                [color as u8, (color >> 8) as u8, (color >> 16) as u8, c],
                            );
                        }
                    }
                }
                i
            }
            Source::Composite(b, ops) => {
                let mut i = self.get(a, b)?.img.clone();
                for op in ops {
                    let Some(s) = self.get(a, &op.src) else { continue };
                    let s = &s.img;
                    for y in 0..op.h.min(height() as i32 * 3) {
                        for x in 0..op.w.min(width() as i32 * 3) {
                            let (dx, dy, sx, sy) = (op.dx + x, op.dy + y, op.sx + x, op.sy + y);
                            if dx < 0
                                || dy < 0
                                || sx < 0
                                || sy < 0
                                || dx >= i.width as i32
                                || dy >= i.height as i32
                                || sx >= s.width as i32
                                || sy >= s.height as i32
                            {
                                continue;
                            }
                            let d = (dy as usize * i.width as usize + dx as usize) * 4;
                            let p = (sy as usize * s.width as usize + sx as usize) * 4;
                            let p: [u8; 4] = s.bgra[p..p + 4].try_into().unwrap();
                            match op.kind {
                                OpKind::Copy => over(&mut i.bgra[d..d + 4], p),
                                OpKind::Mask => {
                                    i.bgra[d + 3] = (i.bgra[d + 3] as u32 * p[3] as u32 / 255) as u8
                                }
                            }
                        }
                    }
                }
                i.alpha = true;
                i
            }
        })
    }
}

/// Straight-alpha "over" that also maintains destination alpha.
fn over(d: &mut [u8], s: [u8; 4]) {
    let (sa, da) = (s[3] as u32, d[3] as u32);
    if sa == 255 || da == 0 {
        d.copy_from_slice(&s);
        return;
    }
    if sa == 0 {
        return;
    }
    let oa = sa * 255 + da * (255 - sa);
    for i in 0..3 {
        d[i] = ((s[i] as u32 * sa * 255 + d[i] as u32 * da * (255 - sa)) / oa) as u8;
    }
    d[3] = (oa / 255) as u8;
}

fn glyph(f: &Font, p: &Placed, (w, h): (usize, usize), mut put: impl FnMut(usize, u8), ox: f32, oy: f32) {
    let Some(g) = f.glyph(p.code) else { return };
    let k = p.size / f.height as f32;
    let (x0, y0) = (ox + p.x + g.x as f32 * k, oy + p.y + (f.ascent - g.y) as f32 * k);
    let (gw, gh) = (g.w as f32 * k, g.h as f32 * k);
    if g.w == 0 || g.h == 0 {
        return;
    }
    let cov = |x: i32, y: i32| {
        if x < 0 || y < 0 || x >= g.w || y >= g.h {
            0.0
        } else {
            g.bits[y as usize * g.stride + x as usize] as f32 * (255.0 / 64.0)
        }
    };
    let inv = 1.0 / k;
    for y in y0.floor().max(0.0) as i32..((y0 + gh).ceil() as i32).min(h as i32) {
        for x in x0.floor().max(0.0) as i32..((x0 + gw).ceil() as i32).min(w as i32) {
            // Box filter over the source footprint when shrinking, bilinear otherwise.
            let (sx, sy) = ((x as f32 - x0) * inv, (y as f32 - y0) * inv);
            let n = (inv.ceil() as i32).clamp(1, 4);
            let mut sum = 0.0;
            for j in 0..n {
                for i in 0..n {
                    let (u, v) = (
                        sx + (i as f32 + 0.5) * inv / n as f32 - 0.5,
                        sy + (j as f32 + 0.5) * inv / n as f32 - 0.5,
                    );
                    let (iu, iv) = (u.floor(), v.floor());
                    let (fu, fv) = (u - iu, v - iv);
                    let (iu, iv) = (iu as i32, iv as i32);
                    sum += (cov(iu, iv) * (1.0 - fu) + cov(iu + 1, iv) * fu) * (1.0 - fv)
                        + (cov(iu, iv + 1) * (1.0 - fu) + cov(iu + 1, iv + 1) * fu) * fv;
                }
            }
            let c = (sum / (n * n) as f32).round().clamp(0.0, 255.0) as u8;
            if c > 0 {
                put(y as usize * w + x as usize, c)
            }
        }
    }
}

#[inline(always)]
fn blend(d: &mut u32, s: [u8; 4], tint: [u32; 4], mode: i32) {
    let m = |v: u8, t: u32| (v as u32 * t + 127) / 255;
    let a = m(s[3], tint[3]);
    if a == 0 {
        return;
    }
    let c = [m(s[0], tint[0]), m(s[1], tint[1]), m(s[2], tint[2])];
    let p = *d;
    let ch = |i: usize| {
        let b = p >> (8 * i) & 255;
        let v = match mode {
            2 => (b + c[i] * a / 255).min(255),
            3 => b.saturating_sub(c[i] * a / 255),
            4 => (b * (255 - a) + b * c[i] / 255 * a) / 255,
            _ => (b * (255 - a) + c[i] * a + 127) / 255,
        };
        v << (8 * i)
    };
    *d = ch(0) | ch(1) | ch(2);
}

/// Tints the frame towards `c` by t/256.
fn fill(out: &mut [u32], c: u32, t: u32) {
    let from = vec![c; out.len()];
    crossfade(&from, out, 256 - t.min(256));
}

fn draw_band(p: &Quad, top: i32, buf: &mut [u32]) {
    let rows = (buf.len() / width() as usize) as i32;
    let c = p.color;
    let tint = [c & 255, c >> 8 & 255, c >> 16 & 255, c >> 24];
    let px = p.surf.img.bgra.as_chunks::<4>().0;
    let iw = p.surf.img.width as usize;
    let (rw, rh) = (p.rect[2] - p.rect[0], p.rect[3] - p.rect[1]);
    let plain = c == !0 && p.blend <= 1;
    if p.straight() {
        let (x, y) = (p.x.round() as i32, p.y.round() as i32);
        for row in (y.max(top) - y).max(0)..(top + rows - y).min(rh) {
            let sy = (p.rect[1] + row) as usize;
            let (s0, s1) = p.surf.spans[sy];
            let l = p.rect[0].max(s0 as i32).max(p.rect[0] - x);
            let r = p.rect[2].min(s1 as i32).min(p.rect[0] + width() as i32 - x);
            if l >= r {
                continue;
            }
            let src = &px[sy * iw + l as usize..sy * iw + r as usize];
            let o = (y + row - top) as usize * width() as usize + (x + l - p.rect[0]) as usize;
            let dst = &mut buf[o..o + src.len()];
            if plain && p.surf.opaque {
                for (d, s) in dst.iter_mut().zip(src) {
                    *d = u32::from_le_bytes(*s) & 0xff_ffff
                }
            } else if plain {
                for (d, s) in dst.iter_mut().zip(src) {
                    match s[3] {
                        255 => *d = u32::from_le_bytes(*s) & 0xff_ffff,
                        0 => {}
                        _ => blend(d, *s, [255; 4], 0),
                    }
                }
            } else {
                for (d, s) in dst.iter_mut().zip(src) {
                    blend(d, *s, tint, p.blend)
                }
            }
        }
        return;
    }
    // Scaled / rotated around the cell centre with bilinear sampling.
    let (sin, cos) = p.rot.sin_cos();
    let (hw, hh) = (rw as f32 / 2.0, rh as f32 / 2.0);
    let (cx, cy) = (p.x + hw, p.y + hh);
    let ext = (
        (hw * cos).abs() + (hh * sin).abs(),
        (hw * sin).abs() + (hh * cos).abs(),
    );
    let (ex, ey) = (ext.0 * p.scale, ext.1 * p.scale);
    let inv = 1.0 / p.scale;
    let wave = p.wave.map(|[t, x, y]| {
        (
            crate::scene::ripple(rh as usize, t, x),
            crate::scene::ripple(rw as usize, t, y),
        )
    });
    let at = |x: i32, y: i32| -> [f32; 4] {
        if x < 0 || y < 0 || x >= rw || y >= rh {
            return [0.0; 4];
        }
        let s = px[(p.rect[1] + y) as usize * iw + (p.rect[0] + x) as usize];
        let a = s[3] as f32;
        [s[0] as f32 * a, s[1] as f32 * a, s[2] as f32 * a, a]
    };
    for y in ((cy - ey).floor() as i32).max(top)..((cy + ey).ceil() as i32).min(top + rows) {
        let dst = &mut buf[(y - top) as usize * width() as usize..][..width() as usize];
        for x in ((cx - ex).floor() as i32).max(0)..((cx + ex).ceil() as i32).min(width() as i32) {
            let (dx, dy) = ((x as f32 + 0.5 - cx) * inv, (y as f32 + 0.5 - cy) * inv);
            let (u, v) = (dx * cos + dy * sin + hw - 0.5, dy * cos - dx * sin + hh - 0.5);
            let (u, v) = match &wave {
                Some((dx, dy)) if u > -1.0 && v > -1.0 && u < rw as f32 && v < rh as f32 => (
                    (u + dx[(v.max(0.0) as usize).min(dx.len() - 1)] * rw as f32).clamp(0.0, rw as f32 - 1.0),
                    (v + dy[(u.max(0.0) as usize).min(dy.len() - 1)] * rh as f32).clamp(0.0, rh as f32 - 1.0),
                ),
                _ => (u, v),
            };
            let (iu, iv) = (u.floor(), v.floor());
            if iu < -1.0 || iv < -1.0 || iu >= rw as f32 || iv >= rh as f32 {
                continue;
            }
            let (fu, fv) = (u - iu, v - iv);
            let (iu, iv) = (iu as i32, iv as i32);
            let q = [at(iu, iv), at(iu + 1, iv), at(iu, iv + 1), at(iu + 1, iv + 1)];
            let w = [(1.0 - fu) * (1.0 - fv), fu * (1.0 - fv), (1.0 - fu) * fv, fu * fv];
            let s = |i: usize| q[0][i] * w[0] + q[1][i] * w[1] + q[2][i] * w[2] + q[3][i] * w[3];
            let a = s(3);
            if a < 0.5 {
                continue;
            }
            let c = |i| (s(i) / a + 0.5) as u8;
            blend(
                &mut dst[x as usize],
                [c(0), c(1), c(2), (a + 0.5) as u8],
                tint,
                p.blend,
            );
        }
    }
}

/// Lays `from` over the frame with opacity `a` (0..=255).
fn crossfade(from: &[u32], to: &mut [u32], a: u32) {
    // 255 has to cover completely.
    let a = a + (a >> 7);
    to.par_iter_mut()
        .zip(from)
        .with_min_len(16384)
        .for_each(|(d, &s)| {
            let rb = ((s & 0xff00ff) * a + (*d & 0xff00ff) * (256 - a)) >> 8 & 0xff00ff;
            let g = ((s & 0xff00) * a + (*d & 0xff00) * (256 - a)) >> 8 & 0xff00;
            *d = rb | g;
        });
}
/// The old picture remains in a box that shrinks to `size` (1.0 = everything). The box is cut from the middle
/// but drawn with its left margin as top margin too, like the original does.
fn closing_box(from: &[u32], to: &mut [u32], size: f32) {
    let (sw, sh) = (width() as i32, height() as i32);
    let w = (sw as f32 * size) as i32;
    let h = w * sh / sw;
    let (x, y) = ((sw - w) >> 1, (sh - h) >> 1);
    for j in 0..h.min(sh - x) {
        let (s, d) = (((y + j) * sw + x) as usize, ((x + j) * sw + x) as usize);
        to[d..d + w as usize].copy_from_slice(&from[s..s + w as usize]);
    }
}
/// Shows `from` in blocks of `n` pixels, sampled without smoothing.
fn mosaic(from: &[u32], to: &mut [u32], n: u32) {
    let (w, h, n) = (width() as usize, height() as usize, n.max(1) as usize);
    // The original shrinks the picture and enlarges it again in layers of 1/128 pixel.
    let at = |i: usize, len: usize| {
        let small = (len / n).max(1);
        ((i * (128 * small / len).max(1)) >> 7).min(small - 1) * n
    };
    let xs: Vec<usize> = (0..w).map(|x| at(x, w)).collect();
    to.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let src = &from[at(y, h) * w..][..w];
        for (d, &x) in row.iter_mut().zip(&xs) {
            *d = src[x]
        }
    });
}
/// One pass of the soft filter over a frame.
pub fn soften_frame(px: &mut [u32]) {
    let mut i = Image {
        width: width(),
        height: height(),
        bgra: px.iter().flat_map(|p| p.to_le_bytes()).collect(),
        ..Default::default()
    };
    soften(&mut i);
    for (d, s) in px.iter_mut().zip(i.bgra.as_chunks::<4>().0) {
        *d = u32::from_le_bytes(*s)
    }
}

/// Lets the whole frame ripple.
fn ripple(out: &mut [u32], [t, x, y]: [f32; 3]) {
    let (w, h) = (width() as usize, height() as usize);
    let (src, dx, dy) = (
        out.to_vec(),
        crate::scene::ripple(h, t, x),
        crate::scene::ripple(w, t, y),
    );
    out.par_chunks_mut(w).enumerate().for_each(|(j, row)| {
        let sx = (dx[j] * w as f32).round() as i32;
        for (i, d) in row.iter_mut().enumerate() {
            let u = (i as i32 + sx).clamp(0, w as i32 - 1) as usize;
            let v = (j as i32 + (dy[i] * h as f32).round() as i32).clamp(0, h as i32 - 1) as usize;
            *d = src[v * w + u];
        }
    });
}

/// Rule transition: `mask` pixels below the falling threshold `th` still show the old frame.
fn rule(from: &[u32], to: &mut [u32], mask: &Surface, th: u32) {
    let (mw, mh) = (mask.img.width as usize, mask.img.height as usize);
    if mw == 0 || mh == 0 {
        return;
    }
    let th = th.min(255) as i32;
    let (w, h) = (width() as usize, height() as usize);
    to.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let sy = y * mh / h;
        for (x, d) in row.iter_mut().enumerate() {
            let m = mask.img.bgra[(sy * mw + x * mw / w) * 4] as i32;
            let a = if m < th {
                255
            } else {
                ((th + 31).min(255) - m).clamp(0, 31) * 8
            };
            let s = from[y * w + x].to_le_bytes();
            blend(d, [s[0], s[1], s[2], a as u8], [255; 4], 0);
        }
    });
}

/// Tone curves sampled from the original look-up table (level, r, g, b).
const SEPIA: [(u32, [u32; 3]); 9] = [
    (0, [12, 0, 0]),
    (32, [68, 39, 20]),
    (64, [112, 77, 47]),
    (96, [148, 113, 77]),
    (128, [177, 146, 109]),
    (160, [201, 176, 143]),
    (192, [221, 204, 180]),
    (224, [239, 230, 218]),
    (255, [255, 255, 255]),
];

fn filter(mut i: Image, kind: u8) -> Image {
    match kind {
        1 | 2 => i.bgra.par_chunks_exact_mut(4).with_min_len(4096).for_each(|p| {
            let l = (p[0] as u32 + p[1] as u32 * 6 + p[2] as u32 * 3) / 10;
            let c = if kind == 2 {
                [l; 3]
            } else {
                let k = SEPIA.windows(2).position(|w| l <= w[1].0).unwrap_or(7);
                let ((l0, a), (l1, b)) = (SEPIA[k], SEPIA[k + 1]);
                std::array::from_fn(|c| (a[c] * (l1 - l) + b[c] * (l - l0)) / (l1 - l0))
            };
            (p[0], p[1], p[2]) = (c[2] as u8, c[1] as u8, c[0] as u8);
        }),
        3 => soften(&mut i),
        4 => i
            .bgra
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .filter(|p| p[3] != 0)
            .for_each(|p| (0..3).for_each(|c| p[c] = !p[c])),
        5..=12 => {
            for _ in 0..2 {
                box_blur(&mut i, (kind - 4) as usize)
            }
        }
        _ => {}
    }
    i
}

/// Each pixel counts as much as its four neighbours together; the opacity stays.
fn soften(i: &mut Image) {
    let (w, h, src) = (i.width as usize, i.height as usize, i.bgra.clone());
    i.bgra
        .par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let at = |x: usize, y: usize, c: usize| src[(y.min(h - 1) * w + x.min(w - 1)) * 4 + c] as u32;
                for c in 0..3 {
                    p[c] = ((at(x, y, c) * 4
                        + at(x.saturating_sub(1), y, c)
                        + at(x + 1, y, c)
                        + at(x, y.saturating_sub(1), c)
                        + at(x, y + 1, c))
                        >> 3) as u8
                }
            }
        });
}

/// Separable box blur on premultiplied colour.
fn box_blur(i: &mut Image, r: usize) {
    let (w, h) = (i.width as usize, i.height as usize);
    let src: Vec<[u32; 4]> = i
        .bgra
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            let a = p[3] as u32;
            [p[0] as u32 * a, p[1] as u32 * a, p[2] as u32 * a, a]
        })
        .collect();
    let line = |get: &dyn Fn(usize) -> [u32; 4], n: usize, out: &mut dyn FnMut(usize, [u32; 4])| {
        let mut s = [0u32; 4];
        let at = |k: isize| get(k.clamp(0, n as isize - 1) as usize);
        for k in -(r as isize)..=r as isize {
            let v = at(k);
            (0..4).for_each(|c| s[c] += v[c])
        }
        for x in 0..n {
            out(x, s.map(|v| v / (2 * r as u32 + 1)));
            let (a, b) = (at(x as isize + r as isize + 1), at(x as isize - r as isize));
            (0..4).for_each(|c| s[c] = s[c] + a[c] - b[c]);
        }
    };
    let mut mid = vec![[0u32; 4]; w * h];
    mid.par_chunks_mut(w)
        .enumerate()
        .for_each(|(y, row)| line(&|x| src[y * w + x], w, &mut |x, v| row[x] = v));
    let cols: Vec<Vec<[u32; 4]>> = (0..w)
        .into_par_iter()
        .map(|x| {
            let mut c = vec![[0; 4]; h];
            line(&|y| mid[y * w + x], h, &mut |y, v| c[y] = v);
            c
        })
        .collect();
    i.bgra.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            let v = cols[x][y];
            if v[3] > 0 {
                (0..3).for_each(|c| p[c] = (v[c] / v[3]).min(255) as u8)
            }
            p[3] = v[3] as u8;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn screen_changes() {
        let n = (width() * height()) as usize;
        let old: Vec<u32> = (0..n as u32).collect();
        let new = vec![0xff_ffff; n];
        let run = |f: &dyn Fn(&mut [u32])| {
            let mut v = new.clone();
            f(&mut v);
            v
        };
        assert_eq!(run(&|v| super::crossfade(&old, v, 255)), old);
        assert_eq!(run(&|v| super::crossfade(&old, v, 0)), new);
        assert_eq!(run(&|v| super::closing_box(&old, v, 1.0)), old);
        assert_eq!(run(&|v| super::closing_box(&old, v, 0.0)), new);
        assert_eq!(run(&|v| super::mosaic(&old, v, 1)), old);
        // Blocks of 128 pixels take the colour of their first pixel.
        let m = run(&|v| super::mosaic(&old, v, 128));
        assert!(m[..128].iter().all(|p| *p == old[0]) && m[128] == old[128]);
    }
    #[test]
    fn negative_and_soft_filters() {
        let img = |b: Vec<u8>| Image {
            x: 0,
            y: 0,
            width: 3,
            height: 1,
            canvas: (3, 1),
            alpha: true,
            bgra: b,
        };
        let src = vec![0, 10, 255, 255, 80, 80, 80, 200, 7, 7, 7, 0];
        assert_eq!(
            filter(img(src.clone()), 4).bgra,
            [255, 245, 0, 255, 175, 175, 175, 200, 7, 7, 7, 0]
        );
        assert_eq!(filter(img(src), 3).bgra[4..8], [60, 62, 92, 200]);
    }
    #[test]
    fn half_blend() {
        let mut d = 0u32;
        blend(&mut d, [255, 255, 255, 128], [255; 4], 0);
        assert_eq!(d, 0x808080);
        blend(&mut d, [255, 255, 255, 255], [255; 4], 0);
        assert_eq!(d, 0xffffff);
    }
}
