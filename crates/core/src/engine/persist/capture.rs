//! Turns the running game into a save.
use super::*;

pub(super) fn capture_page(text_box: &TextBox, w: &mut save::Window) {
    w.mode = 1;
    for (i, v) in text_box
        .page_at
        .into_iter()
        .chain([text_box.named as i32, text_box.page_at[0], text_box.used])
        .enumerate()
    {
        put_word(&mut w.body, i * 4, v)
    }
    put_str(&mut w.body[PAGE_TEXT..], fit(&text_box.page, 2047));
}

/// Sprite numbers of the script to indices of the original's sprite table, and back.
pub(super) fn table_index(id: i32) -> i32 {
    match id >> 24 & 15 {
        0 => (id & 0xffff) + 16,
        1 => id & 0xffff,
        _ => (id & 0xffff) + 144 + (id >> 20 & 15) * 128,
    }
}

impl Engine {
    pub(super) fn raw_label(&self, id: i32) -> u32 {
        self.tables.label(id).map_or(0, |l| l - 12)
    }

    pub(super) fn image(&mut self, sprite: &Sprite, merge: bool) -> Image {
        let (w, h, cw, ch) = self
            .cache
            .get(&self.assets, &sprite.src)
            .map_or((0, 0, 0, 0), |f| {
                (f.img.width, f.img.height, f.cell().0, f.cell().1)
            });
        let offset = sprite.act.alpha + sprite.anim_off.alpha;
        let alpha =
            |on: bool| ((sprite.color >> 24) as f32 + if on { offset } else { 0.0 }).clamp(0.0, 255.0) as u32;
        let color = |a: u32| sprite.color & 0xff_ffff | a << 24;
        let rect = sprite.rect.unwrap_or([
            sprite.cell.0 * cw,
            sprite.cell.1 * ch,
            (sprite.cell.0 + 1) * cw,
            (sprite.cell.1 + 1) * ch,
        ]);
        let cut = sprite.rect.is_some() || sprite.cell != (0, 0);
        let mut saved = Image {
            file: sprite.file as u32,
            ..Default::default()
        };
        saved.info = [
            sprite.visible as u32,
            color(alpha(true)),
            ((sprite.x + sprite.ox) as f32).to_bits(),
            ((sprite.y + sprite.oy) as f32).to_bits(),
            (sprite.depth as f32).to_bits(),
            0,
            0,
            w,
            h,
            (rect[2] - rect[0]) as u32,
            (rect[3] - rect[1]) as u32,
            rect[0] as u32,
            rect[1] as u32,
            sprite.z as u32,
            sprite.scale.to_bits(),
            (sprite.rot[0] as f32).to_bits(),
            (sprite.rot[1] as f32).to_bits(),
            (sprite.rot[2] as f32).to_bits(),
            sprite.blend.max(1) as u32,
        ];
        let attributes = &mut saved.attr;
        for (d, v) in attributes.iter_mut().zip([
            sprite.x,
            sprite.y,
            sprite.depth,
            sprite.ox,
            sprite.oy,
            0,
            sprite.rot[0],
            sprite.rot[1],
            sprite.rot[2],
        ]) {
            *d = v as u32
        }
        if cut {
            attributes[12] = 1;
            for (d, v) in attributes[13..17].iter_mut().zip(rect) {
                *d = v as u32
            }
        }
        attributes[17] = sprite.scale.to_bits();
        attributes[19] = color(alpha(merge));
        if let Some(relation) = &sprite.rel {
            for (d, v) in attributes[9..12].iter_mut().zip(relation.rot) {
                *d = v as u32
            }
            attributes[18] = relation.scale.to_bits();
            let c = |i: usize| relation.color[i] as i16 as u16 as u32;
            (attributes[20], attributes[21]) = (c(0) | c(1) << 16, c(2) | c(3) << 16);
        }
        if sprite.file & STR != 0 {
            put_str(&mut saved.name, &sjis_bytes(&sprite.name))
        }
        saved
    }

    /// `back` is the length of the system call to repeat after loading, in words.
    pub(in crate::engine) fn capture(&mut self, back: usize) -> SaveFile {
        let mut save = SaveFile::default();
        let now = self.state.now;
        save.title = self.state.title;
        put_str(&mut save.text, fit(&self.state.save_text, 511));
        save.reserved = self.state.mosaic as u32;
        save.after = self.state.after.map_or(u32::MAX, |l| self.raw_label(l));
        self.capture_script(&mut save, back);
        self.capture_buttons(&mut save);
        save.select[..4].copy_from_slice(&self.state.select);
        save.select[1..4]
            .iter_mut()
            .for_each(|c| *c |= 0xff00_0000u32 as i32);
        for (d, l) in save.select[4..].iter_mut().zip(self.state.select_proc) {
            *d = if l == 0 { 0 } else { self.raw_label(l) as i32 }
        }
        if let Some((l, on)) = self.state.thread {
            save.thread = [1, on as u32, 0, self.raw_label(l)]
        }
        self.capture_effects(&mut save);
        self.capture_player(&mut save.player);

        self.capture_sprites(&mut save);
        self.capture_sound(&mut save);

        save.history_count = self.history.len() as u32;
        for (d, h) in save
            .history
            .as_chunks_mut::<{ save::HISTORY_ENTRY }>()
            .0
            .iter_mut()
            .zip(self.history.iter().rev())
        {
            put_str(&mut d[..255], fit(&h.name, 254));
            put_str(&mut d[255..510], fit(&h.text, 254));
            put_str(&mut d[510..], h.voice.as_bytes());
        }

        self.capture_window(&mut save);
        save.action = self.state.action_cur as u32;
        for (d, a) in save.actions.iter_mut().zip(&self.state.actions) {
            if a.mode != 0 {
                *d = Some(Self::capture_action(a, now))
            }
        }
        save
    }

    /// Where the script is, with its variables and texts.
    fn capture_script(&self, save: &mut SaveFile, back: usize) {
        let vm = &self.state.vm;
        save.pc = (vm.pc - back) as u32 * 4;
        save.globals.copy_from_slice(vm.globals());
        save.pushed = vm.saved.len() as u32;
        for (d, s) in save.arrays.as_chunks_mut::<4096>().0.iter_mut().zip(&vm.saved) {
            d.copy_from_slice(s)
        }
        save.next_string = self.state.next_string as u32;
        for (d, s) in save
            .strings
            .as_chunks_mut::<255>()
            .0
            .iter_mut()
            .zip(&self.state.strings)
        {
            put_str(d, s)
        }
        save.base_priority = self.state.priority;
        save.sp = vm.sp as u32;
        save.stack.copy_from_slice(vm.stack());
        (save.base, save.arg_top) = (vm.base(), vm.arg_top());
        save.args.copy_from_slice(vm.args());
        save.calls = vm.frames.iter().map(|c| c.pc as u32 * 4).collect();
    }

    fn capture_buttons(&mut self, save: &mut SaveFile) {
        for g in 0..4 {
            let src = self.state.groups[g].clone();
            if !src.active {
                continue;
            }
            let group = &mut save.groups[g];
            (group.active, group.se) = (1, src.sounds.map(|s| if s == NONE { 0 } else { s }));
            for (d, k) in group.linked.iter_mut().zip([0, 2, 1, 3]) {
                *d = self.state.linked[k].filter(|l| l.0 == g).map_or(-1, |l| l.1)
            }
            for (i, button) in &src.buttons {
                let Some(mut s) = self.state.sprites.get(&(BTN_SLOT + g as i32 * 128 + i)).cloned() else {
                    continue;
                };
                // The state shown is set again after loading.
                s.cell = (0, 0);
                let link = [
                    0,
                    self.raw_label(button.click),
                    self.raw_label(button.over),
                    self.raw_label(button.leave),
                ];
                group.buttons.insert(
                    *i as usize,
                    save::Button {
                        link,
                        image: self.image(&s, true),
                    },
                );
            }
        }
    }

    /// Shaking, weather and waves that go on until they are stopped.
    fn capture_effects(&self, save: &mut SaveFile) {
        if let Some(s) = self.state.shake.as_ref().filter(|s| s.dur == -1) {
            save.effects[0] = Some([s.kind, s.amp, s.dur, 0])
        }
        for i in 0..2 {
            save.effects[1 + i] = self.state.weather[i]
                .as_ref()
                .filter(|w| !w.ending())
                .map(Weather::words)
        }
        save.effects[3] = self
            .state
            .raster
            .as_ref()
            .filter(|r| r.1.end.is_none())
            .map(|r| r.0);
    }

    fn capture_sprites(&mut self, save: &mut SaveFile) {
        save.faces = self.state.faces;
        for i in 0..64 {
            let Some(s) = self
                .state
                .sprites
                .get(&i)
                .filter(|s| s.file != 0 && !s.closing)
                .cloned()
            else {
                continue;
            };
            let mut saved = save::Sprite {
                image: self.image(&s, s.anim.is_none()),
                user: s.user,
                looped: self.movies.contains_key(&i) as u32 & s.looped as u32,
                ..Default::default()
            };
            // A sprite waiting for the next screen update counts as shown, as in the original.
            if let Some(q) = self.state.queue.iter().rfind(|q| q.0 == i) {
                saved.image.info[0] = q.1 as u32
            }
            if s.locked {
                saved.flags |= FLAG_LOCKED
            }
            for k in &s.filters {
                saved.flags |= 1 << k
            }
            if self.movies.contains_key(&i) {
                saved.flags |= FLAG_MOVIE
            }
            if let Some(k) = &s.shake {
                saved.flags |= FLAG_SHAKE;
                saved.shake = [k.kind, k.amp, k.dur, k.start as i32];
            }
            if let Some(anim) = &s.anim {
                saved.anim = 1;
                saved.graphic[8] = FLAG_ANIM;
                let mut n = [0; 32];
                put_str(&mut n, &sjis_bytes(&anim.name));
                for (d, s) in saved.graphic[17..25].iter_mut().zip(n.as_chunks::<4>().0) {
                    *d = u32::from_le_bytes(*s)
                }
            }
            saved.ops = s.ops;
            if s.ops.iter().any(|o| o[0] != 0) {
                saved.flags |= FLAG_MIX
            }
            save.sprites[i as usize] = Some(saved);
        }
    }

    /// The text box with its background and icons.
    fn capture_window(&mut self, save: &mut SaveFile) {
        let text_box = self.state.text.clone();
        if text_box.ready {
            let w = &mut save.window;
            (w.on, w.visible) = (1, self.state.icon_mode as u32);
            w.rect = [
                text_box.size,
                text_box.spacing,
                text_box.x,
                text_box.y,
                text_box.w,
                text_box.h,
                text_box.name_x,
                text_box.name_y,
                text_box.btn_group.unwrap_or(-1),
            ];
            for (a, x, y) in [
                (&mut w.text, text_box.x, text_box.y),
                (&mut w.name, text_box.name_x, text_box.name_y),
            ] {
                (a[0], a[1], a[17], a[19]) = (x as u32, y as u32, 1f32.to_bits(), u32::MAX);
            }
            if text_box.novel {
                capture_page(&text_box, w)
            }
            if let Some(sprite) = self.state.sprites.get(&BASE_SLOT).cloned() {
                save.window.base = Some(self.image(&sprite, false))
            }
            for i in 0..3 {
                let Some(mut s) = self.state.sprites.get(&(BASE_SLOT + 1 + i as i32)).cloned() else {
                    continue;
                };
                (s.visible, s.cell) = (false, (0, 0));
                save.window.icons[i] = Some((self.image(&s, false), self.state.icon_ms[i] as u32));
            }
        }
    }

    pub(super) fn capture_action(action: &Action, now: u64) -> Vec<u8> {
        let mut bytes = vec![0; save::ACTION_BYTES];
        let lines = action.lines.keys().next_back().map_or(0, |l| l + 1);
        for (at, v) in [
            (0, 1),
            (8, lines),
            (16, now as i32),
            (20, action.loops),
            (24, action.mode as i32),
        ] {
            put_word(&mut bytes, at, v)
        }
        for (&l, secs) in &action.lines {
            let line = &mut bytes[FIRST_LINE + l as usize * LINE..][..LINE];
            put_word(line, 0, secs.len().min(32) as i32);
            for (section, d) in secs.iter().take(32).zip((0..32).map(|i| i * SECTION)) {
                if section.kind != 3 {
                    put_word(
                        line,
                        d + 8,
                        if section.kind == 9 {
                            section.target
                        } else {
                            table_index(section.target)
                        },
                    )
                }
                for (i, v) in section.params.iter().enumerate() {
                    put_word(line, d + 12 + i * 4, *v)
                }
                put_word(line, d + 72, section.kind as i32);
                put_word(line, d + 76, section.dur as i32);
            }
        }
        bytes
    }

    pub(super) fn capture_sound(&self, save: &mut SaveFile) {
        let get = |bus, c| self.state.sounds.get(&(bus, c));
        let name = |id: i32, n: &str, d: &mut [u32]| {
            if id & STR != 0 {
                let mut b = [0; 32];
                put_str(&mut b, &sjis_bytes(n.trim_end_matches(".OGG")));
                for (d, s) in d.iter_mut().zip(b.as_chunks::<4>().0) {
                    *d = u32::from_le_bytes(*s)
                }
            }
        };
        for (i, saved) in save.bgm.iter_mut().enumerate() {
            let Some(p) = get(Bus::Bgm, i as i32) else {
                continue;
            };
            (saved[0], saved[1], saved[2], saved[3]) = (
                HANDLE,
                p.file as u32,
                (p.flags & !PAUSED | if p.paused { PAUSED } else { 0 }) as u32,
                p.volume as u32,
            );
            name(p.file, &p.name, &mut saved[8..16]);
            saved[16] = p.flags as u32 & 16;
            for (d, v) in saved[17..20].iter_mut().zip(p.args) {
                *d = v as u32
            }
        }
        save.se_wait = self.state.se_pan as u32;
        for (i, effect) in save.se.iter_mut().enumerate() {
            let i = i as i32;
            if let Some((file, n, kind)) = self.state.loaded.get(&i) {
                (effect[0], effect[1], effect[3]) = (SE_HANDLE, *file as u32, *kind as u32);
                name(*file, n, &mut effect[8..16]);
            }
            if let Some(playing) = get(Bus::Se, i) {
                (effect[0], effect[1], effect[2], effect[3], effect[7]) = (
                    SE_HANDLE,
                    playing.file as u32,
                    playing.flags as u32,
                    playing.args[0] as u32,
                    playing.pan as u32,
                );
                name(playing.file, &playing.name, &mut effect[8..16]);
            }
        }
        for (d, (i, column, n)) in save.pan.iter_mut().zip(&self.state.pan) {
            (d.0, d.1) = (
                if *column || n.is_empty() {
                    *i
                } else {
                    table_index(*i)
                },
                *column as i32,
            );
            put_str(&mut d.2, n.as_bytes());
        }
        for (i, voice) in save.bgv.iter_mut().enumerate() {
            voice[12] = 1;
            let i = i as i32;
            if let Some(p) = get(Bus::Bgv, i) {
                (voice[0], voice[1], voice[2], voice[13]) =
                    (HANDLE, p.file as u32, p.flags as u32, p.paused as u32)
            }
            if let Some(n) = self.state.bgv_auto.get(&i) {
                voice[14] = 1;
                let mut b = [0; 16];
                put_str(&mut b, n.as_bytes());
                for (d, s) in voice[15..19].iter_mut().zip(b.as_chunks::<4>().0) {
                    *d = u32::from_le_bytes(*s)
                }
            }
        }
    }
}
