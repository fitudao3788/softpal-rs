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

/// Depth and painter of something that is not a sprite, and the number of draws below it once that is known.
type Part = (i32, fn(&mut Engine, &mut Frame), Option<usize>);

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
        self.effect = Some(Fx {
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

    pub(super) fn jitter(&mut self, shake: &Shake) -> (i32, i32) {
        let strength = if shake.dur > 0 {
            1.0 - (self.state.now.saturating_sub(shake.start)) as f32 / shake.dur as f32
        } else {
            1.0
        };
        let range = ((shake.amp * 2) as f32 * strength.max(0.0)) as i32;
        if range < 1 {
            return (0, 0);
        }
        let (x, y) = (
            (self.random() as i32 & 0xffff) % range - range / 2,
            (self.random() as i32 & 0xffff) % range - range / 2,
        );
        match shake.kind {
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
        let order = self.drawing_order();
        let mut draws = Vec::with_capacity(order.len() + 8);
        // What is not a sprite has its place between them, too.
        let mut parts: Vec<Part> = vec![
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
        for (z, slot) in order {
            while flakes.peek().is_some_and(|f| f.0 >= z) {
                draws.push(flakes.next().unwrap().1)
            }
            if ripple.is_some_and(|r| z >= r.0) {
                behind = draws.len()
                    + 1
                    + self.state.sprites[&slot]
                        .trans
                        .as_ref()
                        .is_some_and(|t| t.from.is_some()) as usize
            }
            parts
                .iter_mut()
                .filter(|p| p.2.is_none() && z < p.0)
                .for_each(|p| p.2 = Some(draws.len()));
            self.paint_sprite(slot, global, &mut draws);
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
        self.change_screen(&mut out);
        out
    }

    /// Depths and slots of the visible sprites, from back to front.
    fn drawing_order(&self) -> Vec<(i32, i32)> {
        let mut order: Vec<(i32, i32)> = self
            .state
            .sprites
            .iter()
            .filter(|(_, s)| s.visible)
            .map(|(k, s)| (s.z, *k))
            .collect();
        order.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        order
    }

    /// `global` is how far the whole screen is shaken.
    fn paint_sprite(&mut self, slot: i32, global: (i32, i32), draws: &mut Vec<Draw>) {
        let now = self.state.now;
        let own = self.state.sprites[&slot]
            .shake
            .clone()
            .map_or((0, 0), |s| self.jitter(&s));
        let sprite = &self.state.sprites[&slot];
        let shift = if sprite.locked || slot >= BTN_SLOT || slot == BASE_SLOT {
            (0, 0)
        } else {
            global
        };
        let (a, b) = (&sprite.act, &sprite.anim_off);
        // Shaking is meant to be rough, and the waiting icons go from one place to the next at once.
        let shaken = (BASE_SLOT + 1..=BASE_SLOT + 3).contains(&slot)
            || sprite.shake.is_some()
            || a.rough
            || self.state.shake.is_some() && !(sprite.locked || slot >= BTN_SLOT || slot == BASE_SLOT);
        let mut painted = Draw {
            id: if shaken { 0 } else { (slot as i64 + 1) * 2 },
            src: sprite.filters.iter().fold(sprite.src.clone(), |source, k| {
                Source::Filter(Box::new(source), *k)
            }),
            x: (sprite.x + sprite.ox + own.0 + shift.0) as f32 + a.x + b.x,
            y: (sprite.y + sprite.oy + own.1 + shift.1) as f32 + a.y + b.y,
            scale: sprite.scale + a.scale + b.scale,
            rot: (sprite.rot[2] as f32 + a.rot + b.rot).to_radians(),
            color: 0,
            cell: b
                .cell
                .map_or(sprite.cell, |c| (sprite.cell.0 + c.0, sprite.cell.1 + c.1)),
            rect: a.rect.or(b.rect).or(sprite.rect),
            blend: sprite.blend,
            wave: sprite.wave.as_ref().and_then(|w| w.at(now)),
        };
        let alpha = ((sprite.color >> 24) as f32 + a.alpha + b.alpha).clamp(0.0, 255.0);
        let color = tinted(sprite.color, std::array::from_fn(|i| a.color[i] + b.color[i]));
        let with = |a: f32| color & 0xff_ffff | (a.round() as u32) << 24;
        if let Some(transition) = &sprite.trans {
            let progress =
                ((now.saturating_sub(transition.start)) as f32 / transition.dur.max(1) as f32).min(1.0);
            if sprite.closing {
                painted.color = with(alpha * (1.0 - progress));
            } else {
                if let Some(f) = &transition.from {
                    draws.push(Draw {
                        id: painted.id | (painted.id != 0) as i64,
                        src: f.clone(),
                        color: with(alpha),
                        ..painted.clone()
                    })
                }
                painted.color = with(alpha * progress);
            }
        } else {
            painted.color = with(alpha)
        }
        draws.push(painted);
    }

    /// Lays what is left of the old screen over the new one.
    fn change_screen(&mut self, out: &mut Frame) {
        let now = self.state.now;
        if let Some(effect) = self.effect
            && let Some(mut from) = self.from.clone()
        {
            let part = ((now - effect.start) as f32 / effect.dur.max(1) as f32).min(1.0);
            let left = (255.0 * (1.0 - part)) as u32;
            let layer = match effect.kind {
                3 => Layer::ClosingBox(from, 1.0 - part),
                5 => Layer::Fade(from, (255.0 * part) as u32),
                6 => {
                    if !effect.half && now - effect.start > effect.dur as u64 / 2 {
                        from = out.pixels();
                        self.from = Some(from.clone());
                        self.effect = Some(Fx { half: true, ..effect });
                    }
                    let k = (255.0 * (1.0 - ((part * 256.0).floor() * std::f32::consts::PI / 256.0).sin()))
                        as u32;
                    Layer::Mosaic(from, ((256 - k) >> 1) + 1)
                }
                10.. => match self.cache.get(
                    &self.assets,
                    &Source::File(format!("MASK{:02}", effect.kind - 10)),
                ) {
                    Some(m) => Layer::Rule(from, Shared(m), left),
                    None => return,
                },
                _ => Layer::Fade(from, left),
            };
            out.layers.push(layer);
        }
    }
}
