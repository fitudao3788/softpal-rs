//! Commands of the sprites.
use super::*;

impl Engine {
    pub(super) fn sprite_command(&mut self, function: u8) {
        let now = self.state.now;
        match function {
            // sp_set
            2 => {
                let [file, i, px, py] = self.args();
                if !(0..128).contains(&i) {
                    return;
                }
                self.remove(i);
                let z = SPRITE_Z + self.state.priority - i;
                let Some(src) = self.source(file) else { return };
                let Some((_, _, w, h)) = self.info(&src) else {
                    return;
                };
                if let Some(s) = self.put(i, file, z) {
                    (s.x, s.y) = (Self::pos_x(px, w), Self::pos_y(py, h))
                }
            }
            // sp_set_ex
            3 => {
                let a = self.args();
                self.sprite_ex(a)
            }
            // sp_set_pos
            4 => {
                let [i, p] = self.args();
                let Some(s) = self.state.sprites.get(&i) else {
                    return;
                };
                let Some((w, h)) = self.cell_size(s) else { return };
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    (s.x, s.y) = (Self::pos_x(p, w), height() as i32 - h)
                }
            }
            // sp_cls
            5 => {
                let [i] = self.args();
                if i == -1 {
                    (0..128).for_each(|i| self.remove(i))
                } else {
                    self.remove(i)
                }
            }
            // sp_cls_ex
            0xb => {
                let [i, n] = self.args();
                (i.max(0)..i.saturating_add(n).min(128)).for_each(|i| self.remove(i))
            }
            // sp_set_alpha
            6 => {
                let [i, a] = self.args();
                if let Some(s) = self.target(i) {
                    s.color = s.color & 0xff_ffff | (a.clamp(0, 255) as u32) << 24
                }
            }
            // set_priority
            7 => {
                let [n] = self.args();
                self.state.priority += n * 134
            }
            8 => {
                let [i, dst] = self.args();
                let id = self.target(i).map(|s| (s.file, s.name.clone()));
                if let Some((_, n)) = &id {
                    self.set_string(dst, encoding_rs::SHIFT_JIS.encode(n).0.into_owned())
                }
                let id = id.map(|i| i.0);
                self.ret(id.unwrap_or(-1))
            }
            // sp_set_center
            9 => {
                let [i, x, y] = self.args();
                if let Some(s) = self.target(i) {
                    s.center = (x, y)
                }
            }
            // set_filter
            0xc => {
                let [i, m] = self.args();
                let filter = if (0..13).contains(&m) { m as u8 } else { 0 };
                for (k, s) in self.state.sprites.iter_mut() {
                    // Filters add up until they are taken off.
                    if *k == i || i == -1 && *k < 128 {
                        if filter == 0 {
                            s.filters.clear()
                        } else if s.filters.len() < 16 {
                            s.filters.push(filter)
                        }
                    }
                }
            }
            // face_init
            0x13 => {
                let [n, i, x, y, layer] = self.args();
                if let Some(v) = self.state.faces.get_mut(n as usize) {
                    *v = [i, layer * -134, x, y]
                }
            }
            // face_set
            0x14 => {
                let [file, n, dx, dy] = self.args();
                let Some(&[i, dz, cx, by]) = self.state.faces.get(n as usize) else {
                    return;
                };
                if i < 0 {
                    return;
                }
                self.remove(i);
                if file == NONE {
                    return;
                }
                let z = SPRITE_Z + self.state.priority - i - dz;
                let size = self.source(file).and_then(|s| self.info(&s));
                if let (Some(s), Some((_, _, w, h))) = (self.put(i, file, z), size) {
                    if cx != -1 && by != -1 {
                        (s.x, s.y) = (cx - w / 2, by - h)
                    }
                    s.x += dx;
                    s.y += dy;
                }
            }
            0x17 => {
                let [n] = self.args();
                if let Some(&[i, ..]) = self.state.faces.get(n as usize)
                    && i >= 0
                {
                    self.remove(i)
                }
            }
            // sp_copy_image
            0x33 => {
                let [i] = self.args();
                match self.state.sprites.get(&i) {
                    Some(s) if s.visible => {
                        self.state.copies.insert(i, s.src.clone());
                    }
                    _ => {
                        self.state.copies.remove(&i);
                    }
                }
            }
            // sp_transition
            0x34 => {
                let [i, _, d] = self.args();
                let from = self.state.copies.remove(&i);
                let on = !self.skipping() && self.effects();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.trans = on.then_some(Transition {
                        from,
                        start: now,
                        dur: d.max(1) as u32,
                    });
                    self.state.queue.push((i, true));
                    self.flush();
                }
            }
            // get_backbuffer
            0x36 => {
                let [i] = self.args();
                if self.fast() {
                    return;
                }
                self.state.shots += 1;
                let last = self.last_pixels();
                self.cache.set_shot(self.state.shots, &last);
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.src = Source::Shot(self.state.shots)
                }
            }
            // sp_cls_transition
            0xd => {
                let [i, _, d] = self.args();
                if self.skipping() || !self.effects() {
                    return self.remove(i);
                }
                if let Some(s) = self.state.sprites.get_mut(&i).filter(|s| !s.closing) {
                    s.trans = Some(Transition {
                        from: None,
                        start: now,
                        dur: d.max(1) as u32,
                    });
                    s.closing = true
                }
            }
            // sp_set_pos_ex
            0xe => {
                let [i, x, y, z] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    (s.x, s.y, s.depth) = (x, y, z)
                }
            }
            // sp_set_rect_pos
            0xf => {
                let [i, x, y] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.cell = (x, y);
                    s.rect = None
                }
            }
            0x10 => {
                let [i, m] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.blend = m + 1
                }
            }
            // sp_set_scale
            0x11 => {
                let [i, v] = self.args();
                if let Some(s) = self.target(i) {
                    s.scale = v as f32 / 100.0
                }
            }
            // sp_set_rotate
            0x12 => {
                let [i, x, y, z] = self.args();
                if let Some(s) = self.target(i) {
                    s.rot = [x, y, z]
                }
            }
            // sprite
            0x16 => {
                let [i, text, x, y, z] = self.args();
                self.text_sprite(i, text, (x, y, z))
            }
            // sp_set_rect
            0x18 => {
                let [i, x, y, w, h] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.rect = Some([x, y, x + w, y + h])
                }
            }
            // sp_set_pos_move
            0x19 => {
                let [i, x, y, z] = self.args();
                if let Some(s) = self.target(i) {
                    s.x += x;
                    s.y += y;
                    s.depth += z
                }
            }
            // sp_get_alpha
            0x1a => {
                let [i] = self.args();
                let v = self.target(i).map_or(-1, |s| (s.color >> 24) as i32);
                self.ret(v)
            }
            0x1c => {
                let [i, x, y, z] = self.args();
                let Some(p) = self.target(i).map(|s| {
                    (
                        s.x + s.ox + (s.act.x + s.anim_off.x) as i32,
                        s.y + s.oy + (s.act.y + s.anim_off.y) as i32,
                        s.depth,
                    )
                }) else {
                    return;
                };
                for (d, v) in [(x, p.0), (y, p.1), (z, p.2)] {
                    self.state.vm.array_set(d, v)
                }
            }
            0x1d | 0x1e => {
                let [i] = self.args();
                let slot = self.slot(i);
                if let Some(src) = self.state.sprites.get(&slot).map(|s| s.src.clone()) {
                    self.info(&src);
                }
                let v = self
                    .state
                    .sprites
                    .get(&slot)
                    .and_then(|s| self.cell_size(s))
                    .map_or(-1, |s| if function == 0x1d { s.0 } else { s.1 });
                self.ret(v)
            }
            // sp_mix_file_to_sprite, sp_bitblt, sp_set_mask, sp_bitblt_file
            0x1f | 0x26 | 0x37 | 0x38 => {
                let [i, dx, dy, w, h, src, sx, sy, slot] = self.args();
                let kind = match function {
                    0x1f => 1,
                    0x26 => 2,
                    0x38 => 3,
                    _ => 4,
                };
                let op = [kind, src, dx, dy, sx, sy, w, h];
                self.mix(i, op);
                if let Some(o) = self
                    .state
                    .sprites
                    .get_mut(&i)
                    .and_then(|s| s.ops.get_mut(slot as usize))
                {
                    *o = op
                }
            }
            0x22 => {
                let [i, v] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.user = v
                }
            }
            0x23 => {
                let [i] = self.args();
                let v = self.state.sprites.get(&i).map_or(0, |s| s.user);
                self.ret(v)
            }
            // sp_set_child
            0x31 => {
                let [parent, child, x, y, slot] = self.args();
                let Ok(slot) = usize::try_from(slot) else { return };
                let Some(p) = self.state.sprites.get_mut(&parent) else {
                    return;
                };
                let Some(o) = p.ops.get_mut(slot) else { return };
                if child < 0 {
                    let old = std::mem::replace(o, [0, -1, 0, 0, 0, 0, 0, 0]);
                    if old[0] & persist::CHILD != 0
                        && let Some(c) = self.state.sprites.get_mut(&old[1])
                    {
                        c.rel = None
                    }
                    return;
                }
                let p = p.clone();
                let Some(c) = self.state.sprites.get_mut(&child) else {
                    return;
                };
                c.rel = Some(Relation {
                    parent,
                    scale: c.scale * p.scale - p.scale,
                    rot: std::array::from_fn(|i| c.rot[i] - p.rot[i]),
                    color: std::array::from_fn(|i| (c.color >> (24 - 8 * i) & 255) as i32 - 255),
                });
                (c.ox, c.oy) = (x, y);
                let o = &mut self.state.sprites.get_mut(&parent).unwrap().ops[slot];
                (o[0], o[1]) = (o[0] | persist::CHILD, child);
            }
            // sp_create
            0x20 => {
                let [i, file, x, y, w, h] = self.args();
                self.remove(i);
                let z = SPRITE_Z + self.state.priority - i;
                let Some(Source::Solid(_, _, col)) = self.source(file) else {
                    return;
                };
                let mut sprite = Sprite::new(
                    Source::Solid(w.clamp(1, 2048) as u32, h.clamp(1, 2048) as u32, col),
                    file,
                    z,
                );
                sprite.name = self.name(file);
                (sprite.x, sprite.y) = (x, y);
                self.state.sprites.insert(i, sprite);
                self.state.queue.push((i, true));
            }
            0x24 => {
                let [i] = self.args();
                let v = self.target(i).map_or(-1, |s| (s.scale * 100.0) as i32);
                self.ret(v)
            }
            // sp_set_color
            0x25 => {
                let [i, col] = self.args();
                if let Some(s) = self.target(i) {
                    s.color = s.color & 0xff00_0000 | col as u32 & 0xff_ffff
                }
            }
            // sp_set_shake
            0x27 => {
                let [i, kind, amp, dur] = self.args();
                if dur > 0 && (!self.effects() || self.skipping()) {
                    return;
                }
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.shake = (dur != 0).then_some(Shake {
                        kind,
                        amp: if amp == 0 { 1 } else { amp },
                        start: now,
                        dur,
                    })
                }
            }
            // sp_paint
            0x28 => {
                let [i, col, x, y, w, h] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    let base = std::mem::replace(&mut s.src, Source::Solid(1, 1, 0));
                    s.src = push_op(
                        base,
                        Op {
                            kind: OpKind::Copy,
                            src: Source::Solid(w.clamp(1, 2048) as u32, h.clamp(1, 2048) as u32, col as u32),
                            dx: x,
                            dy: y,
                            w,
                            h,
                            sx: 0,
                            sy: 0,
                        },
                    );
                }
            }
            // sp_lock, sp_unlock
            0x2c | 0x2d => {
                let [i] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.locked = function == 0x2c
                }
            }
            // sp_show, sp_hide
            0x2e | 0x2f => {
                let [i] = self.args();
                if self.state.sprites.contains_key(&i) {
                    self.state.queue.push((i, function == 0x2e))
                }
            }
            // is_sp
            0x30 => {
                let [i] = self.args();
                let v = self.state.sprites.contains_key(&i) as i32;
                self.ret(v)
            }
            // sp_set_transition
            0x32 => {
                let [file, i, _, d] = self.args();
                self.mark(file);
                let Some(src) = self.source(file) else { return };
                let on = !self.skipping() && self.effects();
                let name = self.name(file);
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    let old = std::mem::replace(&mut s.src, src);
                    (s.file, s.name, s.ops, s.filters) = (file, name, Default::default(), vec![]);
                    s.trans = on.then_some(Transition {
                        from: Some(old),
                        start: now,
                        dur: d.max(1) as u32,
                    });
                }
            }
            // sp_set_anime
            0x39 => {
                let [i, file, defer] = self.args();
                self.set_anim(i, file, defer != 0)
            }
            // sp_get_color
            0x15 => {
                let [i] = self.args();
                let v = self.target(i).map_or(-1, |s| (s.color & 0xff_ffff) as i32);
                self.ret(v)
            }
            0x1b => {
                let [i, axis] = self.args();
                let v = self
                    .target(i)
                    .and_then(|s| s.rot.get(axis as usize).copied())
                    .unwrap_or(-1);
                self.ret(v)
            }
            // sp_anime_clear
            0x21 => {
                let [i] = self.args();
                if let Some(s) = self.target(i) {
                    s.anim = None;
                    s.anim_off = Offset::default()
                }
            }
            0x29 => {
                // Pictures are decoded on first use, there is nothing to wait for.
                let [file, i, _] = self.args();
                if file != NONE && (0..128).contains(&i) {
                    self.remove(i);
                    self.put(i, file, SPRITE_Z + self.state.priority - i);
                }
            }
            // sp_load_wait
            0x2a => {
                let _ = self.args::<1>();
            }
            // sp_draw
            0x2b => {
                let [i] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.visible = true;
                    self.state.queue.retain(|q| q.0 != i)
                }
            }
            // set_aspect_position_type
            0x35 => {
                let _ = self.args::<2>();
            } // only matters for windows of another shape
            _ => self.unknown_command(3, function),
        }
    }

    /// Writes a text onto a sprite, or makes a new sprite of it.
    fn text_sprite(&mut self, i: i32, text: i32, (x, y, z): (i32, i32, i32)) {
        let expanded = self.expand(&self.text(text));
        let (head, t) = label_header(&expanded);
        let size = head[0].map_or(self.state.font_size, |v| v as i32).clamp(6, 200);
        let Some((_, w, h)) = self
            .assets
            .font(self.state.font_type)
            .map(|f| crate::font::label(&f, t, size))
        else {
            return;
        };
        if t.is_empty() {
            return;
        }
        let ink = self.ink();
        let label = Source::Text {
            text: t.to_vec(),
            size: size as u32,
            color: ink.fg,
            edge: ink.edge,
            effect: ink.effect,
            font: self.state.font_type,
            width: w as u32,
            height: h as u32,
        };
        let draw_on = |src, dx, dy| Op {
            kind: OpKind::Copy,
            src,
            dx,
            dy,
            w,
            h,
            sx: 0,
            sy: 0,
        };
        if let Some(s) = self.state.sprites.get_mut(&i) {
            let base = std::mem::replace(&mut s.src, Source::Solid(1, 1, 0));
            s.src = push_op(base, draw_on(label, x, y));
        } else {
            let src = match head[1] {
                Some(c) => push_op(Source::Solid(w as u32, h as u32, c), draw_on(label, 0, 0)),
                None => label,
            };
            let mut s = Sprite::new(src, 0, SPRITE_Z + self.state.priority - i);
            (s.x, s.y, s.depth) = (x, y, z);
            self.state.sprites.insert(i, s);
            self.state.queue.push((i, true));
        }
    }
}
