//! Pictures as lists of layers, and the deterministic painter for the processor. Rows are split into bands and blended in parallel.
use crate::{
    font::{Font, Placed, label},
    pac::Assets,
    pgd::{self, Image},
    scene::{Draw, OpKind, Source, height, width},
};
use rayon::prelude::*;
use std::{collections::HashMap, sync::Arc};

mod cache;
mod filters;
mod transitions;

pub use cache::Cache;
use filters::*;
pub use transitions::soften_frame;
use transitions::*;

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
    pub alpha: Vec<u8>,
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
    pub fn draw(&mut self, assets: &Assets, cache: &mut Cache, draws: &[Draw]) {
        self.layers.extend(
            draws
                .iter()
                .filter(|d| d.color >> 24 != 0 && d.scale > 0.0)
                .filter_map(|layer| {
                    let surf = cache.get(assets, &layer.src)?;
                    let (iw, ih) = (surf.img.width as i32, surf.img.height as i32);
                    let part = layer.rect.unwrap_or_else(|| {
                        let (cw, ch) = surf.cell();
                        let (cols, rows) = ((iw / cw).max(1), (ih / ch).max(1));
                        let col = (layer.cell.0 + layer.cell.1 / rows).clamp(0, cols - 1);
                        let (cx, cy) = (col * cw, layer.cell.1.rem_euclid(rows) * ch);
                        [cx, cy, cx + cw, cy + ch]
                    });
                    let rect = [
                        part[0].clamp(0, iw),
                        part[1].clamp(0, ih),
                        part[2].clamp(0, iw),
                        part[3].clamp(0, ih),
                    ];
                    let (x, y, scale, rot, color, blend, wave) = (
                        layer.x,
                        layer.y,
                        layer.scale,
                        layer.rot,
                        layer.color,
                        layer.blend,
                        layer.wave,
                    );
                    (rect[2] > rect[0] && rect[3] > rect[1]).then_some({
                        Layer::Quad(Quad {
                            id: layer.id,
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
        font: &Font,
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
            for placed in text {
                let f = if placed.ruby { ruby.unwrap_or(font) } else { font };
                let mask = cache.mask(f, placed.code, placed.size, pass);
                if mask.alpha.is_empty() {
                    continue;
                }
                let color = if pass == Pass::Fill {
                    placed.color.unwrap_or(color)
                } else {
                    placed.edge.unwrap_or(color)
                };
                glyphs.push(Glyph {
                    x: x + placed.x.round() as i32 + mask.x,
                    y: y + placed.y.round() as i32 + mask.y,
                    mask: Shared(mask),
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
        while let Some(layer) = rest.first() {
            let quads: Vec<&Quad> = rest
                .iter()
                .map_while(|s| if let Layer::Quad(q) = s { Some(q) } else { None })
                .collect();
            rest = &rest[quads.len().max(1)..];
            match layer {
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
                Layer::Dim(n) => out
                    .iter_mut()
                    .for_each(|p| *p = (*p >> n) & ((255 >> n) * 0x01_0101)),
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

fn draw_glyph(glyph: &Glyph, alpha: u32, reveal: Option<Reveal>, out: &mut [u32]) {
    for (j, row) in glyph.mask.alpha.chunks_exact(glyph.mask.w.max(1)).enumerate() {
        let dy = glyph.y + j as i32;
        if dy < 0 || dy >= height() as i32 {
            continue;
        }
        for (i, &a) in row.iter().enumerate() {
            let dx = glyph.x + i as i32;
            if a == 0 || dx < 0 || dx >= width() as i32 {
                continue;
            }
            let (a, c) = (reveal.map_or(a, |r| r.alpha(dx, dy, a)), glyph.color);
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

fn draw_band(quad: &Quad, top: i32, buf: &mut [u32]) {
    let rows = (buf.len() / width() as usize) as i32;
    let color = quad.color;
    let tint = [color & 255, color >> 8 & 255, color >> 16 & 255, color >> 24];
    let pixels = quad.surf.img.bgra.as_chunks::<4>().0;
    let image_width = quad.surf.img.width as usize;
    let (rw, rh) = (quad.rect[2] - quad.rect[0], quad.rect[3] - quad.rect[1]);
    let plain = color == !0 && quad.blend <= 1;
    if quad.straight() {
        let (x, y) = (quad.x.round() as i32, quad.y.round() as i32);
        for row in (y.max(top) - y).max(0)..(top + rows - y).min(rh) {
            let sy = (quad.rect[1] + row) as usize;
            let (s0, s1) = quad.surf.spans[sy];
            let left = quad.rect[0].max(s0 as i32).max(quad.rect[0] - x);
            let r = quad.rect[2].min(s1 as i32).min(quad.rect[0] + width() as i32 - x);
            if left >= r {
                continue;
            }
            let src = &pixels[sy * image_width + left as usize..sy * image_width + r as usize];
            let o = (y + row - top) as usize * width() as usize + (x + left - quad.rect[0]) as usize;
            let dst = &mut buf[o..o + src.len()];
            if plain && quad.surf.opaque {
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
                    blend(d, *s, tint, quad.blend)
                }
            }
        }
        return;
    }
    // Scaled / rotated around the cell centre with bilinear sampling.
    let (sin, cos) = quad.rot.sin_cos();
    let (hw, hh) = (rw as f32 / 2.0, rh as f32 / 2.0);
    let (cx, cy) = (quad.x + hw, quad.y + hh);
    let ext = (
        (hw * cos).abs() + (hh * sin).abs(),
        (hw * sin).abs() + (hh * cos).abs(),
    );
    let (ex, ey) = (ext.0 * quad.scale, ext.1 * quad.scale);
    let inv = 1.0 / quad.scale;
    let wave = quad.wave.map(|[t, x, y]| {
        (
            crate::scene::ripple(rh as usize, t, x),
            crate::scene::ripple(rw as usize, t, y),
        )
    });
    let at = |x: i32, y: i32| -> [f32; 4] {
        if x < 0 || y < 0 || x >= rw || y >= rh {
            return [0.0; 4];
        }
        let s = pixels[(quad.rect[1] + y) as usize * image_width + (quad.rect[0] + x) as usize];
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
                quad.blend,
            );
        }
    }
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
