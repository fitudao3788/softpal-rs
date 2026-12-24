//! Pictures and glyphs that are ready to paint.
use super::*;

pub struct Cache {
    pub(super) map: HashMap<Source, (Arc<Surface>, u64)>,
    pub(super) bytes: usize,
    pub(super) clock: u64,
    pub limit: usize,
    pub(super) glyphs: HashMap<(u8, u16, u32, Pass), Arc<Mask>>,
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

pub(super) const EXTS: &[&str] = &["PGD", "TGA", "BMP"];

impl Cache {
    pub fn get(&mut self, assets: &Assets, source: &Source) -> Option<Arc<Surface>> {
        self.clock += 1;
        if let Some(e) = self.map.get_mut(source) {
            e.1 = self.clock;
            return Some(e.0.clone());
        }
        let surface = Arc::new(Surface::new(self.build(assets, source)?));
        self.bytes += surface.img.bgra.len();
        self.map.insert(source.clone(), (surface.clone(), self.clock));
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
        Some(surface)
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
    pub(super) fn mask(&mut self, font: &Font, code: u16, size: f32, pass: Pass) -> Arc<Mask> {
        let key = (font.id, code, size.to_bits(), pass);
        if let Some(m) = self.glyphs.get(&key) {
            return m.clone();
        }
        if self.glyphs.len() > 8192 {
            self.glyphs.clear()
        }
        let made = if pass == Pass::Shadow {
            let base = self.mask(font, code, size, Pass::Fill);
            Mask {
                x: base.x + 1,
                y: base.y + 1,
                w: base.w,
                h: base.h,
                alpha: base.alpha.clone(),
            }
        } else if pass == Pass::Outline {
            // The glyph moved by one pixel in each of the four directions.
            let b = self.mask(font, code, size, Pass::Fill);
            let (w, h) = (b.w + 2, b.h + 2);
            let mut spread = vec![0u8; w * h];
            for y in 0..b.h {
                for x in 0..b.w {
                    let v = b.alpha[y * b.w + x];
                    if v == 0 {
                        continue;
                    }
                    for (i, j) in [(1, 0), (0, 1), (2, 1), (1, 2)] {
                        let d = &mut spread[(y + j) * w + x + i];
                        *d = (*d).max(v)
                    }
                }
            }
            Mask {
                x: b.x - 1,
                y: b.y - 1,
                w,
                h,
                alpha: spread,
            }
        } else {
            let (pad, dim) = (size.ceil() as usize, size.ceil() as usize * 3 + 2);
            let mut alpha = vec![0u8; dim * dim];
            let placed = Placed {
                code,
                x: pad as f32,
                y: pad as f32,
                size,
                color: None,
                edge: None,
                ruby: false,
            };
            glyph(font, &placed, (dim, dim), |o, c| alpha[o] = c, 0.0, 0.0);
            // Trim to the used rows and columns.
            let used = |r: &[usize]| r.first().zip(r.last()).map_or((0, 0), |(a, b)| (*a, b + 1));
            let rows: Vec<usize> = (0..dim)
                .filter(|y| alpha[y * dim..(y + 1) * dim].iter().any(|v| *v != 0))
                .collect();
            let cols: Vec<usize> = (0..dim)
                .filter(|x| (0..dim).any(|y| alpha[y * dim + x] != 0))
                .collect();
            let ((y0, y1), (x0, x1)) = (used(&rows), used(&cols));
            let text = (y0..y1)
                .flat_map(|y| alpha[y * dim + x0..y * dim + x1].iter().copied())
                .collect();
            Mask {
                x: x0 as i32 - pad as i32,
                y: y0 as i32 - pad as i32,
                w: x1 - x0,
                h: y1 - y0,
                alpha: text,
            }
        };
        let m = Arc::new(made);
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
        let surface = Arc::new(Surface {
            spans: vec![(0, width); height as usize],
            opaque: true,
            img,
        });
        let old = self
            .map
            .insert(Source::Movie(id), (surface, self.clock))
            .map_or(0, |(s, _)| s.img.bgra.len());
        self.bytes = self.bytes + n - old;
    }
    pub fn peek(&self, s: &Source) -> Option<&Surface> {
        self.map.get(s).map(|v| &*v.0)
    }
    pub(super) fn build(&mut self, assets: &Assets, from: &Source) -> Option<Image> {
        let blank = |w: u32, h: u32, c: u32| Image {
            x: 0,
            y: 0,
            width: w,
            height: h,
            canvas: (w, h),
            alpha: true,
            bgra: c.to_le_bytes().repeat(w as usize * h as usize),
        };
        Some(match from {
            Source::File(n) => {
                let (_, d) = assets.find(n, EXTS)?;
                pgd::decode_any(d, &|b| assets.get(b)).ok()?
            }
            Source::Raw(w, h, d) => Image {
                bgra: d.clone(),
                ..blank(*w, *h, 0)
            },
            Source::Movie(_) | Source::Shot(_) => return None,
            Source::Filter(source, k) => filter(self.get(assets, source)?.img.clone(), *k),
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
                let face = assets.font(*font)?;
                let (g, ..) = label(&face, text, *size as i32);
                for (pass, color) in (Ink {
                    fg: *color,
                    edge: *edge,
                    effect: *effect,
                })
                .passes()
                {
                    for p in &g {
                        let m = self.mask(&face, p.code, p.size, pass);
                        let (px, py) = (1 + p.x as i32 + m.x, 1 + p.y as i32 + m.y);
                        for (o, &c) in m.alpha.iter().enumerate().filter(|c| *c.1 != 0) {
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
                let mut i = self.get(assets, b)?.img.clone();
                for op in ops {
                    let Some(s) = self.get(assets, &op.src) else {
                        continue;
                    };
                    let image = &s.img;
                    for y in 0..op.h.min(height() as i32 * 3) {
                        for x in 0..op.w.min(width() as i32 * 3) {
                            let (dx, dy, sx, sy) = (op.dx + x, op.dy + y, op.sx + x, op.sy + y);
                            if dx < 0
                                || dy < 0
                                || sx < 0
                                || sy < 0
                                || dx >= i.width as i32
                                || dy >= i.height as i32
                                || sx >= image.width as i32
                                || sy >= image.height as i32
                            {
                                continue;
                            }
                            let d = (dy as usize * i.width as usize + dx as usize) * 4;
                            let p = (sy as usize * image.width as usize + sx as usize) * 4;
                            let p: [u8; 4] = image.bgra[p..p + 4].try_into().unwrap();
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
pub(super) fn over(d: &mut [u8], s: [u8; 4]) {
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

pub(super) fn glyph(
    font: &Font,
    placed: &Placed,
    (w, h): (usize, usize),
    mut put: impl FnMut(usize, u8),
    ox: f32,
    oy: f32,
) {
    let Some(g) = font.glyph(placed.code) else { return };
    let scale = placed.size / font.height as f32;
    let (x0, y0) = (
        ox + placed.x + g.x as f32 * scale,
        oy + placed.y + (font.ascent - g.y) as f32 * scale,
    );
    let (gw, gh) = (g.w as f32 * scale, g.h as f32 * scale);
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
    let inv = 1.0 / scale;
    for y in y0.floor().max(0.0) as i32..((y0 + gh).ceil() as i32).min(h as i32) {
        for x in x0.floor().max(0.0) as i32..((x0 + gw).ceil() as i32).min(w as i32) {
            // Box filter over the source footprint when shrinking, bilinear otherwise.
            let (sx, sy) = ((x as f32 - x0) * inv, (y as f32 - y0) * inv);
            let samples = (inv.ceil() as i32).clamp(1, 4);
            let mut sum = 0.0;
            for j in 0..samples {
                for i in 0..samples {
                    let (u, v) = (
                        sx + (i as f32 + 0.5) * inv / samples as f32 - 0.5,
                        sy + (j as f32 + 0.5) * inv / samples as f32 - 0.5,
                    );
                    let (iu, iv) = (u.floor(), v.floor());
                    let (fu, fv) = (u - iu, v - iv);
                    let (iu, iv) = (iu as i32, iv as i32);
                    sum += (cov(iu, iv) * (1.0 - fu) + cov(iu + 1, iv) * fu) * (1.0 - fv)
                        + (cov(iu, iv + 1) * (1.0 - fu) + cov(iu + 1, iv + 1) * fu) * fv;
                }
            }
            let c = (sum / (samples * samples) as f32).round().clamp(0.0, 255.0) as u8;
            if c > 0 {
                put(y as usize * w + x as usize, c)
            }
        }
    }
}
