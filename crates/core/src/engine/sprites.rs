//! Sprites and the pictures they show.
use super::*;

/// Columns used by scripts to place pictures: 20 across the screen.
pub(super) fn column(n: i32) -> i32 {
    n * width() as i32 / 20
}

pub(super) fn push_op(s: Source, op: Op) -> Source {
    match s {
        Source::Composite(source, mut v) => {
            v.push(op);
            Source::Composite(source, v)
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

    pub(super) fn source_of(name: &str) -> Option<Source> {
        if name.is_empty() {
            return None;
        }
        if let Some(h) = name.strip_prefix('#') {
            let color = u32::from_str_radix(h, 16).unwrap_or(0);
            return Some(Source::Solid(
                width(),
                height(),
                if h.len() <= 6 && !h.is_empty() {
                    color | 0xff00_0000
                } else {
                    color
                },
            ));
        }
        Some(Source::File(name.to_string()))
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
        let listed = self.graphics.get(&self.name(file)).cloned();
        let src = match &listed {
            Some(g) => Self::source_of(&g.image),
            None => self.source(file),
        }?;
        let Some((x, y, ..)) = self.info(&src) else {
            if self.trace {
                eprintln!("missing image {src:?}")
            }
            return None;
        };
        let mut sprite = Sprite::new(src, file, z);
        sprite.name = self.name(file);
        (sprite.x, sprite.y) = (x, y);
        if let Some(graphic) = listed {
            sprite.z += graphic.layer * 134;
            sprite.x += graphic.offset.0;
            sprite.y += graphic.offset.1;
            if let Some(b) = graphic.blend {
                sprite.blend = b + 1
            }
            if let Some(c) = graphic.color {
                sprite.color = c
            }
            if let Some(v) = graphic.scale {
                sprite.scale = v as f32 / 100.0
            }
            if let Some(anim) = graphic.anim.and_then(|n| {
                Some(Anim::new(
                    n.clone(),
                    self.assets.get(&format!("{n}.ANI"))?.to_vec(),
                    self.state.now,
                ))
            }) {
                sprite.anim = Some(anim);
                sprite.anim_pending = true;
            }
        }
        self.state.sprites.insert(slot, sprite);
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
        for (slot, v) in std::mem::take(&mut self.state.queue) {
            if let Some(s) = self.state.sprites.get_mut(&slot) {
                s.visible = v;
            }
        }
        for s in self
            .state
            .sprites
            .values_mut()
            .filter(|sprite| sprite.visible && sprite.anim_pending)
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
        let name = self.name(file);
        let now = self.state.now;
        let code = self.assets.get(&format!("{name}.ANI")).map(<[u8]>::to_vec);
        if let (Some(sprite), Some(c)) = (self.state.sprites.get_mut(&slot), code) {
            // The original animates the sprite's own alpha, so the next animation starts from it.
            let a = ((sprite.color >> 24) as f32 + sprite.anim_off.alpha).clamp(0.0, 255.0) as u32;
            sprite.color = sprite.color & 0xff_ffff | a << 24;
            sprite.anim = Some(Anim::new(name, c, now));
            sprite.anim_pending = defer;
            sprite.anim_off = Offset::default();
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
    pub(super) fn source_size(&self, source: &Source) -> Option<(i32, i32)> {
        match source {
            &Source::Solid(w, h, _)
            | &Source::Raw(w, h, _)
            | &Source::Text {
                width: w, height: h, ..
            } => Some((w as i32, h as i32)),
            Source::Filter(b, _) => self.source_size(b),
            _ => self.cache.peek(source).map(|f| f.cell()),
        }
    }

    pub(super) fn cell_size(&self, sprite: &Sprite) -> Option<(i32, i32)> {
        if let Some(r) = sprite.rect {
            return Some((r[2] - r[0], r[3] - r[1]));
        }
        self.source_size(&sprite.src)
    }

    /// Children keep their place relative to the centre of the sprite they belong to.
    pub(super) fn follow_parents(&mut self) {
        let v: Vec<(i32, Relation)> = self
            .state
            .sprites
            .iter()
            .filter_map(|(k, s)| Some((*k, s.rel.clone()?)))
            .collect();
        for (child, relation) in v {
            let Some((p, (pw, ph))) = self
                .state
                .sprites
                .get(&relation.parent)
                .and_then(|p| Some((p.clone(), self.cell_size(p)?)))
            else {
                continue;
            };
            let Some((w, h)) = self.state.sprites.get(&child).and_then(|s| self.cell_size(s)) else {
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
            let sprite = self.state.sprites.get_mut(&child).unwrap();
            (sprite.x, sprite.y, sprite.depth) =
                (place(x, pw, w, sprite.ox), place(y, ph, h, sprite.oy), p.depth);
            sprite.scale = scale + relation.scale;
            sprite.rot = std::array::from_fn(|i| p.rot[i] + relation.rot[i]);
            sprite.rot[2] += (p.act.rot + p.anim_off.rot) as i32;
            sprite.color = (0..4).fold(0, |c, i| {
                let sh = 24 - 8 * i;
                let v =
                    (p.color >> sh & 255) as i32 + relation.color[i] + if i == 0 { alpha as i32 } else { 0 };
                c | (v.clamp(0, 255) as u32) << sh
            });
        }
    }

    pub fn sprite_list(&self) -> Vec<String> {
        self.state
            .sprites
            .iter()
            .map(|(k, sprite)| {
                format!(
                    "sprite {k:#x} {} at={:?} z={} color={:08x} visible={} {:?}",
                    sprite.name,
                    (sprite.x + sprite.ox, sprite.y + sprite.oy),
                    sprite.z,
                    sprite.color,
                    sprite.visible,
                    sprite.src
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
        if let (Some(from), Some(sprite)) = (from, self.state.sprites.get_mut(&i)) {
            let kind = if kind & 15 == 4 {
                OpKind::Mask
            } else {
                OpKind::Copy
            };
            let base = std::mem::replace(&mut sprite.src, Source::Solid(1, 1, 0));
            sprite.src = push_op(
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
