//! Turns the running game into a save.
use super::*;

pub(super) fn capture_page(t: &TextBox, w: &mut save::Window) {
    w.mode = 1;
    for (i, v) in t
        .page_at
        .into_iter()
        .chain([t.named as i32, t.page_at[0], t.used])
        .enumerate()
    {
        put_word(&mut w.body, i * 4, v)
    }
    put_str(&mut w.body[PAGE_TEXT..], fit(&t.page, 2047));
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

    pub(super) fn image(&mut self, s: &Sprite, merge: bool) -> Image {
        let (w, h, cw, ch) = self.cache.get(&self.assets, &s.src).map_or((0, 0, 0, 0), |f| {
            (f.img.width, f.img.height, f.cell().0, f.cell().1)
        });
        let offset = s.act.alpha + s.anim_off.alpha;
        let alpha =
            |on: bool| ((s.color >> 24) as f32 + if on { offset } else { 0.0 }).clamp(0.0, 255.0) as u32;
        let color = |a: u32| s.color & 0xff_ffff | a << 24;
        let r = s.rect.unwrap_or([
            s.cell.0 * cw,
            s.cell.1 * ch,
            (s.cell.0 + 1) * cw,
            (s.cell.1 + 1) * ch,
        ]);
        let cut = s.rect.is_some() || s.cell != (0, 0);
        let mut i = Image {
            file: s.file as u32,
            ..Default::default()
        };
        i.info = [
            s.visible as u32,
            color(alpha(true)),
            ((s.x + s.ox) as f32).to_bits(),
            ((s.y + s.oy) as f32).to_bits(),
            (s.depth as f32).to_bits(),
            0,
            0,
            w,
            h,
            (r[2] - r[0]) as u32,
            (r[3] - r[1]) as u32,
            r[0] as u32,
            r[1] as u32,
            s.z as u32,
            s.scale.to_bits(),
            (s.rot[0] as f32).to_bits(),
            (s.rot[1] as f32).to_bits(),
            (s.rot[2] as f32).to_bits(),
            s.blend.max(1) as u32,
        ];
        let a = &mut i.attr;
        for (d, v) in a
            .iter_mut()
            .zip([s.x, s.y, s.depth, s.ox, s.oy, 0, s.rot[0], s.rot[1], s.rot[2]])
        {
            *d = v as u32
        }
        if cut {
            a[12] = 1;
            for (d, v) in a[13..17].iter_mut().zip(r) {
                *d = v as u32
            }
        }
        a[17] = s.scale.to_bits();
        a[19] = color(alpha(merge));
        if let Some(r) = &s.rel {
            for (d, v) in a[9..12].iter_mut().zip(r.rot) {
                *d = v as u32
            }
            a[18] = r.scale.to_bits();
            let c = |i: usize| r.color[i] as i16 as u16 as u32;
            (a[20], a[21]) = (c(0) | c(1) << 16, c(2) | c(3) << 16);
        }
        if s.file & STR != 0 {
            put_str(&mut i.name, &sjis_bytes(&s.name))
        }
        i
    }

    /// `back` is the length of the system call to repeat after loading, in words.
    pub(in crate::engine) fn capture(&mut self, back: usize) -> SaveFile {
        let mut f = SaveFile::default();
        let now = self.state.now;
        f.title = self.state.title;
        put_str(&mut f.text, fit(&self.state.save_text, 511));
        f.reserved = self.state.mosaic as u32;
        f.after = self.state.after.map_or(u32::MAX, |l| self.raw_label(l));
        let vm = &self.state.vm;
        f.pc = (vm.pc - back) as u32 * 4;
        f.globals.copy_from_slice(vm.globals());
        f.pushed = vm.saved.len() as u32;
        for (d, s) in f.arrays.as_chunks_mut::<4096>().0.iter_mut().zip(&vm.saved) {
            d.copy_from_slice(s)
        }
        f.next_string = self.state.next_string as u32;
        for (d, s) in f.strings.chunks_exact_mut(255).zip(&self.state.strings) {
            put_str(d, s)
        }
        f.base_priority = self.state.priority;
        f.sp = vm.sp as u32;
        f.stack.copy_from_slice(vm.stack());
        (f.base, f.arg_top) = (vm.base(), vm.arg_top());
        f.args.copy_from_slice(vm.args());
        f.calls = vm.frames.iter().map(|c| c.pc as u32 * 4).collect();

        for g in 0..4 {
            let src = self.state.groups[g].clone();
            if !src.active {
                continue;
            }
            let d = &mut f.groups[g];
            (d.active, d.se) = (1, src.se.map(|s| if s == NONE { 0 } else { s }));
            for (d, k) in d.linked.iter_mut().zip([0, 2, 1, 3]) {
                *d = self.state.linked[k].filter(|l| l.0 == g).map_or(-1, |l| l.1)
            }
            for (i, b) in &src.buttons {
                let Some(mut s) = self.state.sprites.get(&(BTN_SLOT + g as i32 * 128 + i)).cloned() else {
                    continue;
                };
                // The state shown is set again after loading.
                s.cell = (0, 0);
                let link = [
                    0,
                    self.raw_label(b.click),
                    self.raw_label(b.over),
                    self.raw_label(b.leave),
                ];
                d.buttons.insert(
                    *i as usize,
                    save::Button {
                        link,
                        image: self.image(&s, true),
                    },
                );
            }
        }
        f.select[..4].copy_from_slice(&self.state.select);
        f.select[1..4]
            .iter_mut()
            .for_each(|c| *c |= 0xff00_0000u32 as i32);
        for (d, l) in f.select[4..].iter_mut().zip(self.state.select_proc) {
            *d = if l == 0 { 0 } else { self.raw_label(l) as i32 }
        }
        if let Some((l, on)) = self.state.thread {
            f.thread = [1, on as u32, 0, self.raw_label(l)]
        }
        if let Some(s) = self.state.shake.as_ref().filter(|s| s.dur == -1) {
            f.effects[0] = Some([s.kind, s.amp, s.dur, 0])
        }
        for i in 0..2 {
            f.effects[1 + i] = self.state.weather[i]
                .as_ref()
                .filter(|w| !w.ending())
                .map(Weather::words)
        }
        f.effects[3] = self
            .state
            .raster
            .as_ref()
            .filter(|r| r.1.end.is_none())
            .map(|r| r.0);
        self.capture_player(&mut f.player);

        f.faces = self.state.faces;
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
            let mut d = save::Sprite {
                image: self.image(&s, s.anim.is_none()),
                user: s.user,
                looped: self.movies.contains_key(&i) as u32 & s.looped as u32,
                ..Default::default()
            };
            // A sprite waiting for the next screen update counts as shown, as in the original.
            if let Some(q) = self.state.queue.iter().rfind(|q| q.0 == i) {
                d.image.info[0] = q.1 as u32
            }
            if s.locked {
                d.flags |= FLAG_LOCKED
            }
            for k in &s.filters {
                d.flags |= 1 << k
            }
            if self.movies.contains_key(&i) {
                d.flags |= FLAG_MOVIE
            }
            if let Some(k) = &s.shake {
                d.flags |= FLAG_SHAKE;
                d.shake = [k.kind, k.amp, k.dur, k.start as i32];
            }
            if let Some(a) = &s.anim {
                d.anim = 1;
                d.graphic[8] = FLAG_ANIM;
                let mut n = [0; 32];
                put_str(&mut n, &sjis_bytes(&a.name));
                for (d, s) in d.graphic[17..25].iter_mut().zip(n.as_chunks::<4>().0) {
                    *d = u32::from_le_bytes(*s)
                }
            }
            d.ops = s.ops;
            if s.ops.iter().any(|o| o[0] != 0) {
                d.flags |= FLAG_MIX
            }
            f.sprites[i as usize] = Some(d);
        }
        self.capture_sound(&mut f);

        f.history_count = self.history.len() as u32;
        for (d, h) in f
            .history
            .chunks_exact_mut(save::HISTORY_ENTRY)
            .zip(self.history.iter().rev())
        {
            put_str(&mut d[..255], fit(&h.name, 254));
            put_str(&mut d[255..510], fit(&h.text, 254));
            put_str(&mut d[510..], h.voice.as_bytes());
        }

        let t = self.state.text.clone();
        if t.ready {
            let w = &mut f.window;
            (w.on, w.visible) = (1, self.state.icon_mode as u32);
            w.rect = [
                t.size,
                t.spacing,
                t.x,
                t.y,
                t.w,
                t.h,
                t.nx,
                t.ny,
                t.btn_group.unwrap_or(-1),
            ];
            for (a, x, y) in [(&mut w.text, t.x, t.y), (&mut w.name, t.nx, t.ny)] {
                (a[0], a[1], a[17], a[19]) = (x as u32, y as u32, 1f32.to_bits(), u32::MAX);
            }
            if t.novel {
                capture_page(&t, w)
            }
            if let Some(s) = self.state.sprites.get(&BASE_SLOT).cloned() {
                f.window.base = Some(self.image(&s, false))
            }
            for i in 0..3 {
                let Some(mut s) = self.state.sprites.get(&(BASE_SLOT + 1 + i as i32)).cloned() else {
                    continue;
                };
                (s.visible, s.cell) = (false, (0, 0));
                f.window.icons[i] = Some((self.image(&s, false), self.state.icon_ms[i] as u32));
            }
        }
        f.action = self.state.action_cur as u32;
        for (d, a) in f.actions.iter_mut().zip(&self.state.actions) {
            if a.mode != 0 {
                *d = Some(Self::capture_action(a, now))
            }
        }
        f
    }

    pub(super) fn capture_action(a: &Action, now: u64) -> Vec<u8> {
        let mut b = vec![0; save::ACTION_BYTES];
        let lines = a.lines.keys().next_back().map_or(0, |l| l + 1);
        for (at, v) in [
            (0, 1),
            (8, lines),
            (16, now as i32),
            (20, a.loops),
            (24, a.mode as i32),
        ] {
            put_word(&mut b, at, v)
        }
        for (&l, secs) in &a.lines {
            let line = &mut b[FIRST_LINE + l as usize * LINE..][..LINE];
            put_word(line, 0, secs.len().min(32) as i32);
            for (s, d) in secs.iter().take(32).zip((0..32).map(|i| i * SECTION)) {
                if s.kind != 3 {
                    put_word(
                        line,
                        d + 8,
                        if s.kind == 9 {
                            s.target
                        } else {
                            table_index(s.target)
                        },
                    )
                }
                for (i, v) in s.p.iter().enumerate() {
                    put_word(line, d + 12 + i * 4, *v)
                }
                put_word(line, d + 72, s.kind as i32);
                put_word(line, d + 76, s.dur as i32);
            }
        }
        b
    }

    pub(super) fn capture_sound(&self, f: &mut SaveFile) {
        let get = |b, c| self.state.sounds.get(&(b, c));
        let name = |id: i32, n: &str, d: &mut [u32]| {
            if id & STR != 0 {
                let mut b = [0; 32];
                put_str(&mut b, &sjis_bytes(n.trim_end_matches(".OGG")));
                for (d, s) in d.iter_mut().zip(b.as_chunks::<4>().0) {
                    *d = u32::from_le_bytes(*s)
                }
            }
        };
        for (i, d) in f.bgm.iter_mut().enumerate() {
            let Some(p) = get(Bus::Bgm, i as i32) else {
                continue;
            };
            (d[0], d[1], d[2], d[3]) = (
                HANDLE,
                p.file as u32,
                (p.flags & !PAUSED | if p.paused { PAUSED } else { 0 }) as u32,
                p.volume as u32,
            );
            name(p.file, &p.name, &mut d[8..16]);
            d[16] = p.flags as u32 & 16;
            for (d, v) in d[17..20].iter_mut().zip(p.args) {
                *d = v as u32
            }
        }
        f.se_wait = self.state.se_pan as u32;
        for (i, d) in f.se.iter_mut().enumerate() {
            let i = i as i32;
            if let Some((file, n, kind)) = self.state.loaded.get(&i) {
                (d[0], d[1], d[3]) = (SE_HANDLE, *file as u32, *kind as u32);
                name(*file, n, &mut d[8..16]);
            }
            if let Some(p) = get(Bus::Se, i) {
                (d[0], d[1], d[2], d[3], d[7]) = (
                    SE_HANDLE,
                    p.file as u32,
                    p.flags as u32,
                    p.args[0] as u32,
                    p.pan as u32,
                );
                name(p.file, &p.name, &mut d[8..16]);
            }
        }
        for (d, (i, column, n)) in f.pan.iter_mut().zip(&self.state.pan) {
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
        for (i, d) in f.bgv.iter_mut().enumerate() {
            d[12] = 1;
            let i = i as i32;
            if let Some(p) = get(Bus::Bgv, i) {
                (d[0], d[1], d[2], d[13]) = (HANDLE, p.file as u32, p.flags as u32, p.paused as u32)
            }
            if let Some(n) = self.state.bgv_auto.get(&i) {
                d[14] = 1;
                let mut b = [0; 16];
                put_str(&mut b, n.as_bytes());
                for (d, s) in d[15..19].iter_mut().zip(b.as_chunks::<4>().0) {
                    *d = u32::from_le_bytes(*s)
                }
            }
        }
    }
}
