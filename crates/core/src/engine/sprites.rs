//! Sprites and the pictures they show.
use super::*;

/// Columns used by scripts to place pictures: 20 across the screen.
pub(super) fn column(n: i32) -> i32 {
    n * width() as i32 / 20
}

pub(super) fn push_op(s: Source, op: Op) -> Source {
    match s {
        Source::Composite(b, mut v) => {
            v.push(op);
            Source::Composite(b, v)
        }
        b => Source::Composite(Box::new(b), vec![op]),
    }
}

impl Engine {
    pub(super) fn source(&self, id: i32) -> Option<Source> {
        let n = self.name(id);
        match self.graphics.get(&n) {
            Some(g) => Self::source_of(&g.image),
            None => Self::source_of(&n),
        }
    }

    pub(super) fn source_of(n: &str) -> Option<Source> {
        if n.is_empty() {
            return None;
        }
        if let Some(h) = n.strip_prefix('#') {
            let c = u32::from_str_radix(h, 16).unwrap_or(0);
            return Some(Source::Solid(
                width(),
                height(),
                if h.len() <= 6 && !h.is_empty() {
                    c | 0xff00_0000
                } else {
                    c
                },
            ));
        }
        Some(Source::File(n.to_string()))
    }

    pub(super) fn info(&mut self, s: &Source) -> Option<(i32, i32, i32, i32)> {
        let f = self.cache.get(&self.assets, s)?;
        let (w, h) = f.cell();
        Some((f.img.x, f.img.y, w, h))
    }

    pub(super) fn slot(&self, id: i32) -> i32 {
        match id >> 24 & 15 {
            0 => id & 0xffff,
            1 => BASE_SLOT + (id & 0xffff),
            _ => BTN_SLOT + (id >> 20 & 15) * 128 + (id & 0xffff),
        }
    }

    pub(super) fn target(&mut self, id: i32) -> Option<&mut Sprite> {
        let s = self.slot(id);
        self.state.sprites.get_mut(&s)
    }

    /// Creates a sprite at its default position. It becomes visible with the next `run`.
    pub(super) fn put(&mut self, slot: i32, file: i32, z: i32) -> Option<&mut Sprite> {
        self.mark(file);
        let g = self.graphics.get(&self.name(file)).cloned();
        let src = match &g {
            Some(g) => Self::source_of(&g.image),
            None => self.source(file),
        }?;
        let Some((x, y, ..)) = self.info(&src) else {
            if self.trace {
                eprintln!("missing image {src:?}")
            }
            return None;
        };
        let mut s = Sprite::new(src, file, z);
        s.name = self.name(file);
        (s.x, s.y) = (x, y);
        if let Some(g) = g {
            s.z += g.layer * 134;
            s.x += g.offset.0;
            s.y += g.offset.1;
            if let Some(b) = g.blend {
                s.blend = b + 1
            }
            if let Some(c) = g.color {
                s.color = c
            }
            if let Some(v) = g.scale {
                s.scale = v as f32 / 100.0
            }
            if let Some(a) = g.anim.and_then(|n| {
                Some(Anim::new(
                    n.clone(),
                    self.assets.get(&format!("{n}.ANI"))?.to_vec(),
                    self.state.now,
                ))
            }) {
                s.anim = Some(a);
                s.anim_pending = true;
            }
        }
        self.state.sprites.insert(slot, s);
        self.state.queue.retain(|q| q.0 != slot);
        self.state.queue.push((slot, true));
        self.state.sprites.get_mut(&slot)
    }

    pub(super) fn remove(&mut self, slot: i32) {
        self.state.sprites.remove(&slot);
        if slot < 128 {
            self.close_movie(slot)
        }
        self.state.queue.retain(|q| q.0 != slot);
    }

    pub(super) fn flush(&mut self) {
        let now = self.state.now;
        for (s, v) in std::mem::take(&mut self.state.queue) {
            if let Some(s) = self.state.sprites.get_mut(&s) {
                s.visible = v;
            }
        }
        for s in self
            .state
            .sprites
            .values_mut()
            .filter(|s| s.visible && s.anim_pending)
        {
            if let Some(a) = &mut s.anim {
                a.restart(now)
            }
            s.anim_pending = false;
        }
        for n in 0..8 {
            if std::mem::take(&mut self.state.clear_action[n]) {
                self.finish_action(n)
            }
        }
    }

    pub(super) fn set_anim(&mut self, slot: i32, file: i32, defer: bool) {
        let n = self.name(file);
        let now = self.state.now;
        let code = self.assets.get(&format!("{n}.ANI")).map(<[u8]>::to_vec);
        if let (Some(s), Some(c)) = (self.state.sprites.get_mut(&slot), code) {
            // The original animates the sprite's own alpha, so the next animation starts from it.
            let a = ((s.color >> 24) as f32 + s.anim_off.alpha).clamp(0.0, 255.0) as u32;
            s.color = s.color & 0xff_ffff | a << 24;
            s.anim = Some(Anim::new(n, c, now));
            s.anim_pending = defer;
            s.anim_off = Offset::default();
        }
    }

    pub(super) fn pos_x(p: i32, w: i32) -> i32 {
        if p < 0 {
            -w
        } else if p <= 20 {
            column(p) - (w >> 1)
        } else {
            width() as i32
        }
    }

    pub(super) fn pos_y(p: i32, h: i32) -> i32 {
        match p {
            1 => (height() as i32 - h) / 2,
            2 => height() as i32 - h,
            _ => 0,
        }
    }

    /// Cell of a picture; only files have to be loaded for this.
    pub(super) fn source_size(&self, s: &Source) -> Option<(i32, i32)> {
        match s {
            &Source::Solid(w, h, _)
            | &Source::Raw(w, h, _)
            | &Source::Text {
                width: w, height: h, ..
            } => Some((w as i32, h as i32)),
            Source::Filter(b, _) => self.source_size(b),
            _ => self.cache.peek(s).map(|f| f.cell()),
        }
    }

    pub(super) fn cell_size(&self, s: &Sprite) -> Option<(i32, i32)> {
        if let Some(r) = s.rect {
            return Some((r[2] - r[0], r[3] - r[1]));
        }
        self.source_size(&s.src)
    }

    /// Children keep their place relative to the centre of the sprite they belong to.
    pub(super) fn follow_parents(&mut self) {
        let v: Vec<(i32, Relation)> = self
            .state
            .sprites
            .iter()
            .filter_map(|(k, s)| Some((*k, s.rel.clone()?)))
            .collect();
        for (k, r) in v {
            let Some((p, (pw, ph))) = self
                .state
                .sprites
                .get(&r.parent)
                .and_then(|p| Some((p.clone(), self.cell_size(p)?)))
            else {
                continue;
            };
            let Some((w, h)) = self.state.sprites.get(&k).and_then(|s| self.cell_size(s)) else {
                continue;
            };
            let scale = p.scale + p.act.scale + p.anim_off.scale;
            let place = |at: f32, size: i32, own: i32, off: i32| {
                let d = (size / 2 - own / 2 - off) as f32;
                (at + d - d * scale) as i32
            };
            let x = (p.x + p.ox) as f32 + p.act.x + p.anim_off.x;
            let y = (p.y + p.oy) as f32 + p.act.y + p.anim_off.y;
            let alpha = p.act.alpha + p.anim_off.alpha;
            let s = self.state.sprites.get_mut(&k).unwrap();
            (s.x, s.y, s.depth) = (place(x, pw, w, s.ox), place(y, ph, h, s.oy), p.depth);
            s.scale = scale + r.scale;
            s.rot = std::array::from_fn(|i| p.rot[i] + r.rot[i]);
            s.rot[2] += (p.act.rot + p.anim_off.rot) as i32;
            s.color = (0..4).fold(0, |c, i| {
                let sh = 24 - 8 * i;
                let v = (p.color >> sh & 255) as i32 + r.color[i] + if i == 0 { alpha as i32 } else { 0 };
                c | (v.clamp(0, 255) as u32) << sh
            });
        }
    }

    pub fn sprite_list(&self) -> Vec<String> {
        self.state
            .sprites
            .iter()
            .map(|(k, s)| {
                format!(
                    "sprite {k:#x} {} at={:?} z={} color={:08x} visible={} {:?}",
                    s.name,
                    (s.x + s.ox, s.y + s.oy),
                    s.z,
                    s.color,
                    s.visible,
                    s.src
                )
            })
            .collect()
    }

    /// Draws into the picture of a sprite: kind, source, destination, source position, size.
    pub(super) fn mix(&mut self, i: i32, [kind, src, dx, dy, sx, sy, w, h]: [i32; 8]) {
        let from = if kind & 15 == 2 {
            self.state.sprites.get(&src).map(|s| s.src.clone())
        } else {
            self.source(src)
        };
        if let (Some(from), Some(s)) = (from, self.state.sprites.get_mut(&i)) {
            let kind = if kind & 15 == 4 {
                OpKind::Mask
            } else {
                OpKind::Copy
            };
            let base = std::mem::replace(&mut s.src, Source::Solid(1, 1, 0));
            s.src = push_op(
                base,
                Op {
                    kind,
                    src: from,
                    dx,
                    dy,
                    w,
                    h,
                    sx,
                    sy,
                },
            );
        }
    }

    pub(super) fn sprite_ex(&mut self, [file, i, x, y, depth]: [i32; 5]) {
        if !(0..128).contains(&i) {
            return;
        }
        self.remove(i);
        let z = SPRITE_Z + self.state.priority - i;
        if let Some(s) = self.put(i, file, z)
            && (x, y) != (0xffff, 0xffff)
        {
            (s.x, s.y, s.depth) = (x, y, depth)
        }
    }
}
