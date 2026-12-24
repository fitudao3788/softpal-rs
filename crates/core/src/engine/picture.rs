//! Puts the picture together.
use super::*;

/// Adds offsets to red, green and blue.
pub(super) fn tinted(c: u32, add: [f32; 3]) -> u32 {
    if add == [0.0; 3] {
        return c;
    }
    (0..3).fold(c & 0xff00_0000, |o, i| {
        let s = 16 - 8 * i;
        o | (((c >> s & 255) as f32 + add[i]).round().clamp(0.0, 255.0) as u32) << s
    })
}

/// Multiplies two colours channel by channel.
pub(super) fn multiply(a: u32, b: u32) -> u32 {
    (0..4)
        .map(|i| ((a >> (8 * i) & 255) * (b >> (8 * i) & 255) / 255) << (8 * i))
        .sum()
}

/// Replaces `n` x `n` blocks by their average colour.
pub(super) fn mosaic(px: &mut [u8], w: usize, h: usize, n: usize) {
    for by in (0..h).step_by(n) {
        for bx in (0..w).step_by(n) {
            let at: Vec<usize> = (by..(by + n).min(h))
                .flat_map(|y| (bx..(bx + n).min(w)).map(move |x| (y * w + x) * 4))
                .collect();
            for c in 0..3 {
                let v = at.iter().map(|i| px[i + c] as usize).sum::<usize>() / at.len();
                at.iter().for_each(|i| px[i + c] = v as u8);
            }
        }
    }
}

impl Engine {
    // ---- frame ----------------------------------------------------------------------------
    /// A screen change; `click` tells whether a click ends it.
    pub(super) fn begin_effect(&mut self, dur: u32, kind: i32, click: bool) {
        let last = self.last_pixels();
        self.from = Some(match kind {
            2 => {
                let mut v = last.to_vec();
                render::soften_frame(&mut v);
                Shared(Arc::new(v))
            }
            5 => Shared(Arc::new(vec![0xffff_ffff; last.len()])),
            _ => last,
        });
        self.fx = Some(Fx {
            start: self.state.now,
            dur,
            kind,
            click,
            half: false,
        });
    }

    pub(super) fn random(&mut self) -> u32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 33) as u32
    }

    pub(super) fn jitter(&mut self, s: &Shake) -> (i32, i32) {
        let k = if s.dur > 0 {
            1.0 - (self.state.now.saturating_sub(s.start)) as f32 / s.dur as f32
        } else {
            1.0
        };
        let a = ((s.amp * 2) as f32 * k.max(0.0)) as i32;
        if a < 1 {
            return (0, 0);
        }
        let (x, y) = (
            (self.random() as i32 & 0xffff) % a - a / 2,
            (self.random() as i32 & 0xffff) % a - a / 2,
        );
        match s.kind {
            0 => (0, y),
            1 => (x, 0),
            _ => (x, y),
        }
    }

    /// Renders the current state into an XRGB buffer.
    pub fn render(&mut self, out: &mut [u32]) {
        self.frame();
        out.copy_from_slice(&self.last_pixels());
    }

    pub(super) fn last_pixels(&self) -> Pixels {
        self.last.1.get_or_init(|| self.last.0.pixels()).clone()
    }

    /// The current picture. It is the same one as before unless something changed.
    pub fn frame(&mut self) -> Arc<Frame> {
        // The scenes that a jump passes over are not seen.
        if !self.fast() {
            let new = self.compose();
            if new != *self.last.0 {
                self.last = (Arc::new(new), OnceLock::new())
            }
        }
        self.last.0.clone()
    }

    pub(super) fn compose(&mut self) -> Frame {
        let mut out = Frame::default();
        let now = self.state.now;
        for (k, m) in &mut self.movies {
            if m.advance(now) {
                self.cache.set_movie(*k, m.size, &mut m.frame)
            }
        }
        if self.movies.contains_key(&-1) {
            let d = Draw::image(Source::Movie(-1), 0.0, 0.0);
            out.draw(&self.assets, &mut self.cache, &[d]);
            return out;
        }
        let global = self.state.shake.clone().map_or((0, 0), |s| self.jitter(&s));
        let mut order: Vec<(i32, i32)> = self
            .state
            .sprites
            .iter()
            .filter(|(_, s)| s.visible)
            .map(|(k, s)| (s.z, *k))
            .collect();
        order.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut draws = Vec::with_capacity(order.len() + 8);
        // What is not a sprite has its place between them, too: the depth, the part, and what it comes before.
        let mut parts: Vec<(i32, fn(&mut Self, &mut Frame), Option<usize>)> = vec![
            (TEXT_DRAW_Z, Self::draw_text, None),
            (self.state.select_z, Self::draw_choices, None),
        ];
        if let Some(v) = &self.hist_view {
            parts.push((v.z, Self::draw_history, None))
        }
        if let Some(p) = &self.state.preview {
            parts.push((p.z, Self::draw_preview, None))
        }
        parts.sort_by_key(|p| std::cmp::Reverse(p.0));
        let mut flakes: std::iter::Peekable<_> = self.flakes().into_iter().peekable();
        let ripple = self
            .state
            .raster
            .as_ref()
            .and_then(|(a, w)| Some((SPRITE_Z + self.state.priority - a[0], w.at(now)?)));
        let mut behind = 0;
        for (z, k) in order {
            while flakes.peek().is_some_and(|f| f.0 >= z) {
                draws.push(flakes.next().unwrap().1)
            }
            if ripple.is_some_and(|r| z >= r.0) {
                behind = draws.len()
                    + 1
                    + self.state.sprites[&k]
                        .trans
                        .as_ref()
                        .is_some_and(|t| t.from.is_some()) as usize
            }
            parts
                .iter_mut()
                .filter(|p| p.2.is_none() && z < p.0)
                .for_each(|p| p.2 = Some(draws.len()));
            let own = self.state.sprites[&k]
                .shake
                .clone()
                .map_or((0, 0), |s| self.jitter(&s));
            let s = &self.state.sprites[&k];
            let g = if s.locked || k >= BTN_SLOT || k == BASE_SLOT {
                (0, 0)
            } else {
                global
            };
            let (a, b) = (&s.act, &s.anim_off);
            // Shaking is meant to be rough, and the waiting icons go from one place to the next at once.
            let shaken = (BASE_SLOT + 1..=BASE_SLOT + 3).contains(&k)
                || s.shake.is_some()
                || a.rough
                || self.state.shake.is_some() && !(s.locked || k >= BTN_SLOT || k == BASE_SLOT);
            let mut d = Draw {
                id: if shaken { 0 } else { (k as i64 + 1) * 2 },
                src: s
                    .filters
                    .iter()
                    .fold(s.src.clone(), |b, k| Source::Filter(Box::new(b), *k)),
                x: (s.x + s.ox + own.0 + g.0) as f32 + a.x + b.x,
                y: (s.y + s.oy + own.1 + g.1) as f32 + a.y + b.y,
                scale: s.scale + a.scale + b.scale,
                rot: (s.rot[2] as f32 + a.rot + b.rot).to_radians(),
                color: 0,
                cell: b.cell.map_or(s.cell, |c| (s.cell.0 + c.0, s.cell.1 + c.1)),
                rect: a.rect.or(b.rect).or(s.rect),
                blend: s.blend,
                wave: s.wave.as_ref().and_then(|w| w.at(now)),
            };
            let alpha = ((s.color >> 24) as f32 + a.alpha + b.alpha).clamp(0.0, 255.0);
            let color = tinted(s.color, std::array::from_fn(|i| a.color[i] + b.color[i]));
            let with = |a: f32| color & 0xff_ffff | (a.round() as u32) << 24;
            if let Some(t) = &s.trans {
                let p = ((now.saturating_sub(t.start)) as f32 / t.dur.max(1) as f32).min(1.0);
                if s.closing {
                    d.color = with(alpha * (1.0 - p));
                } else {
                    if let Some(f) = &t.from {
                        draws.push(Draw {
                            id: d.id | (d.id != 0) as i64,
                            src: f.clone(),
                            color: with(alpha),
                            ..d.clone()
                        })
                    }
                    d.color = with(alpha * p);
                }
            } else {
                d.color = with(alpha)
            }
            draws.push(d);
        }
        draws.extend(flakes.map(|f| f.1));
        let end = draws.len();
        let mut rest = draws.split_off(parts[0].2.unwrap_or(end));
        if let Some((_, w)) = ripple {
            let near = draws.split_off(behind.min(draws.len()));
            out.draw(&self.assets, &mut self.cache, &draws);
            out.layers.push(Layer::Ripple(w));
            out.draw(&self.assets, &mut self.cache, &near);
        } else {
            out.draw(&self.assets, &mut self.cache, &draws)
        }
        for (i, (_, draw, at)) in parts.iter().enumerate() {
            draw(self, &mut out);
            let next = parts.get(i + 1).map_or(end, |p| p.2.unwrap_or(end));
            let after = rest.split_off(next - at.unwrap_or(end));
            out.draw(&self.assets, &mut self.cache, &rest);
            rest = after;
        }
        self.draw_entry(&mut out);
        if let Some((c, s, d)) = self.state.flash {
            let p = 1.0 - (now - s) as f32 / d.max(1) as f32;
            out.layers.push(Layer::Fill(c, (p * 256.0) as u32));
        }
        if let Some(f) = self.fx
            && let Some(mut from) = self.from.clone()
        {
            let part = ((now - f.start) as f32 / f.dur.max(1) as f32).min(1.0);
            let left = (255.0 * (1.0 - part)) as u32;
            let layer = match f.kind {
                3 => Layer::ClosingBox(from, 1.0 - part),
                5 => Layer::Fade(from, (255.0 * part) as u32),
                6 => {
                    if !f.half && now - f.start > f.dur as u64 / 2 {
                        from = out.pixels();
                        self.from = Some(from.clone());
                        self.fx = Some(Fx { half: true, ..f });
                    }
                    let k = (255.0 * (1.0 - ((part * 256.0).floor() * std::f32::consts::PI / 256.0).sin()))
                        as u32;
                    Layer::Mosaic(from, ((256 - k) >> 1) + 1)
                }
                10.. => match self
                    .cache
                    .get(&self.assets, &Source::File(format!("MASK{:02}", f.kind - 10)))
                {
                    Some(m) => Layer::Rule(from, Shared(m), left),
                    None => return out,
                },
                _ => Layer::Fade(from, left),
            };
            out.layers.push(layer);
        }
        out
    }
}
