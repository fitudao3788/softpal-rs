//! Continues the game from a save.
use super::*;

pub(super) fn restore_page(t: &mut TextBox, w: &save::Window) {
    t.novel = true;
    t.page_at = std::array::from_fn(|i| word(&w.body, i * 4));
    (t.named, t.used, t.page) = (
        word(&w.body, 16) != 0,
        word(&w.body, 24),
        get_str(&w.body[PAGE_TEXT..]).to_vec(),
    );
    (t.above, t.body, t.name) = (t.page.len(), vec![], vec![]);
}

pub(super) fn table_id(i: i32) -> i32 {
    match i {
        ..16 => 0x100_0000 | i & 0xffff,
        16..144 => i - 16,
        _ => 0x200_0000 | (((i - 144) / 128) << 20) | ((i - 144) % 128),
    }
}

impl Engine {
    pub(super) fn restore_action(b: &[u8], now: u64) -> Action {
        let mut a = Action {
            mode: word(b, 24).clamp(1, 3) as u8,
            start: now,
            loops: word(b, 20),
            ..Default::default()
        };
        for l in 0..32 {
            let line = &b[FIRST_LINE + l * LINE..][..LINE];
            let secs: Vec<Section> = (0..word(line, 0).clamp(0, 32) as usize)
                .map(|i| i * SECTION)
                .map(|d| Section {
                    kind: word(line, d + 72) as u8,
                    target: if word(line, d + 72) == 9 {
                        word(line, d + 8)
                    } else {
                        table_id(word(line, d + 8))
                    },
                    p: std::array::from_fn(|i| word(line, d + 12 + i * 4)),
                    dur: word(line, d + 76).max(1) as u32,
                })
                .collect();
            if !secs.is_empty() {
                a.lines.insert(l as i32, secs);
            }
        }
        a
    }

    pub(super) fn restore_image(&mut self, i: &Image) -> Option<Sprite> {
        let file = i.file as i32;
        let name = if file & STR != 0 {
            sjis(&i.name).to_uppercase()
        } else {
            self.name(file)
        };
        let src = match self.graphics.get(&name) {
            Some(g) => Self::source_of(&g.image),
            None => Self::source_of(&name),
        }?;
        let src = match src {
            Source::Solid(.., c) if i.info[7] != 0 && i.info[8] != 0 => {
                Source::Solid(i.info[7].min(2048), i.info[8].min(2048), c)
            }
            s => s,
        };
        self.info(&src)?;
        let a = &i.attr;
        let v = |n: usize| a[n] as i32;
        let mut s = Sprite::new(src, file, i.info[13] as i32);
        s.name = name;
        (s.visible, s.x, s.y, s.depth, s.ox, s.oy) = (i.info[0] != 0, v(0), v(1), v(2), v(3), v(4));
        s.rot = [v(6), v(7), v(8)];
        if a[12] != 0 {
            s.rect = Some([v(13), v(14), v(15), v(16)])
        }
        s.scale = f32::from_bits(a[17]);
        if !s.scale.is_finite() {
            s.scale = 1.0
        }
        s.color = a[19];
        s.blend = i.info[18] as i32;
        Some(s)
    }

    /// Takes down everything on the screen and all sounds. Settings, tables and the layout of lists stay.
    pub(in crate::engine) fn reset(&mut self) {
        for bus in [Bus::Bgm, Bus::Se, Bus::Voice, Bus::Bgv] {
            self.stop(bus, -1, 0)
        }
        let playing: Vec<i32> = self.movies.keys().copied().collect();
        playing.into_iter().for_each(|k| self.close_movie(k));
        self.hist_view = None;
        self.history.clear();
        if self.ext.entry.take().is_some() {
            self.events.push(Event::TextInput(None))
        }
        (self.notice_proc, self.notices, self.notice_new, self.notified) = (0, [0; 8], 0, false);
        let old = std::mem::replace(&mut self.state, Self::blank(Vm::new(&self.tables)));
        let s = &mut self.state;
        s.vm = old.vm;
        s.vm.clear();
        (s.now, s.files, s.sys_btn, s.shots, s.strings, s.next_string) = (
            old.now,
            old.files,
            old.sys_btn,
            old.shots,
            old.strings,
            old.next_string,
        );
        (
            s.font_size,
            s.font_type,
            s.font_effect,
            s.save_type,
            s.save_effect,
        ) = (
            old.font_size,
            old.font_type,
            old.font_effect,
            old.save_type,
            old.save_effect,
        );
        (s.thumb_file, s.bgv_off, s.pan, s.copies, s.title, s.save_text) = (
            old.thumb_file,
            old.bgv_off,
            old.pan,
            old.copies,
            old.title,
            old.save_text,
        );
        (
            s.hist,
            s.hist_rect,
            s.hist_icon,
            s.save_font,
            s.thumb,
            s.save_rect,
        ) = (
            old.hist,
            old.hist_rect,
            old.hist_icon,
            old.save_font,
            old.thumb,
            old.save_rect,
        );
        (s.text.fg, s.text.edge, s.mosaic) = (old.text.fg, old.text.edge, old.mosaic);
    }

    pub(super) fn restore(&mut self, f: &SaveFile) {
        for bus in [Bus::Bgm, Bus::Se, Bus::Voice, Bus::Bgv] {
            self.stop(bus, -1, 0)
        }
        let playing: Vec<i32> = self.movies.keys().copied().collect();
        playing.into_iter().for_each(|k| self.close_movie(k));
        self.hist_view = None;
        self.thumb = None;
        self.fx = None;
        let now = self.state.now;
        // What the file does not cover keeps its current value: settings, shortcuts, layout of lists.
        let old = std::mem::replace(&mut self.state, Self::blank(Vm::new(&self.tables)));
        let s = &mut self.state;
        (s.vm, s.now, s.files, s.sys_btn, s.shots, s.font_size) =
            (old.vm, now, old.files, old.sys_btn, old.shots, old.font_size);
        (s.font_type, s.font_effect, s.save_type, s.save_effect) =
            (old.font_type, old.font_effect, old.save_type, old.save_effect);
        (s.thumb_file, s.bgv_off) = (old.thumb_file, old.bgv_off);
        (
            s.hist,
            s.hist_rect,
            s.hist_icon,
            s.save_font,
            s.thumb,
            s.save_rect,
        ) = (
            old.hist,
            old.hist_rect,
            old.hist_icon,
            old.save_font,
            old.thumb,
            old.save_rect,
        );
        (s.text.fg, s.text.edge, s.no_save, s.mosaic) =
            (old.text.fg, old.text.edge, old.no_save, f.reserved as i32);
        s.title = f.title;
        s.save_text = get_str(&f.text).to_vec();
        s.after = (f.after != u32::MAX).then(|| self.tables.label_id(f.after));

        let vm = &mut s.vm;
        vm.restore(&f.globals, &f.stack, &f.args, f.base, f.arg_top);
        (vm.pc, vm.sp) = (f.pc as usize / 4, f.sp as usize);
        vm.saved = (0..f.pushed.min(32) as usize)
            .map(|i| {
                f.arrays
                    .get(i * 4096..(i + 1) * 4096)
                    .map_or_else(|| vec![0; 4096], <[i32]>::to_vec)
            })
            .collect();
        vm.frames = f
            .calls
            .iter()
            .map(|c| crate::vm::Frame {
                pc: *c as usize / 4,
                kind: FrameKind::Call,
                block: Block::None,
            })
            .collect();
        s.next_string = f.next_string as usize % 8;
        for (d, b) in s.strings.iter_mut().zip(f.strings.chunks_exact(255)) {
            *d = get_str(b).to_vec()
        }
        s.priority = f.base_priority;

        for (g, d) in f.groups.iter().enumerate().filter(|g| g.1.active != 0) {
            let mut gr = Group {
                active: true,
                se: d.se.map(|s| if s == 0 { NONE } else { s }),
                pushed: -1,
                onmouse: -1,
                offmouse: -1,
                ..Default::default()
            };
            for (l, k) in d.linked.iter().zip([0, 2, 1, 3]) {
                if *l >= 0 {
                    self.state.linked[k] = Some((g, *l))
                }
            }
            for (&i, b) in &d.buttons {
                let Some(mut s) = self.restore_image(&b.image) else {
                    continue;
                };
                // Buttons are cut by their state, a stored cell is only the last one shown.
                if s.rect.is_some_and(|r| {
                    Some((r[2] - r[0], r[3] - r[1])) == self.cache.peek(&s.src).map(|f| f.cell())
                }) {
                    s.rect = None
                }
                let l = |n: usize| self.tables.label_id(b.link[n]);
                gr.buttons.insert(
                    i as i32,
                    Button {
                        click: l(1),
                        over: l(2),
                        leave: l(3),
                        enabled: true,
                        toggle: 0,
                        flags: 1,
                        look: 0,
                    },
                );
                self.state.sprites.insert(BTN_SLOT + g as i32 * 128 + i as i32, s);
            }
            self.state.groups[g] = gr;
        }
        self.state.select.copy_from_slice(&f.select[..4]);
        self.state.select_proc = std::array::from_fn(|i| {
            if f.select[4 + i] == 0 {
                0
            } else {
                self.tables.label_id(f.select[4 + i] as u32)
            }
        });
        if f.thread[0] != 0 {
            self.state.thread = Some((self.tables.label_id(f.thread[3]), f.thread[1] != 0))
        }
        self.state.shake = f.effects[0].map(|a| Shake {
            kind: a[0],
            amp: a[1],
            start: now,
            dur: a[2],
        });
        for i in 0..2 {
            self.state.weather[i] = f.effects[1 + i].map(|a| Weather::from_words(i, a, now))
        }
        self.state.raster = f.effects[3].map(|a| {
            (
                a,
                Wave {
                    x: a[1],
                    y: a[2],
                    period: a[3].max(1) as u32,
                    start: now,
                    end: None,
                },
            )
        });
        self.restore_player(&f.player);

        self.state.faces = f.faces;
        for (i, d) in f.sprites.iter().enumerate() {
            let (Some(d), i) = (d, i as i32) else { continue };
            if d.flags & FLAG_MOVIE != 0 {
                let id = d.image.file as i32;
                let n = if id & STR != 0 {
                    sjis(&d.image.name).to_uppercase()
                } else {
                    self.name(id)
                };
                if !self.open_movie(i, &n, d.looped != 0) {
                    continue;
                }
                let mut s = Sprite::new(Source::Movie(i), id, d.image.info[13] as i32);
                (s.x, s.y, s.depth, s.color, s.visible, s.name, s.looped) = (
                    d.image.attr[0] as i32,
                    d.image.attr[1] as i32,
                    d.image.attr[2] as i32,
                    d.image.attr[19],
                    d.image.info[0] != 0,
                    n,
                    d.looped != 0,
                );
                // The pictures have their own size, so what stretches and blends them has to come back too.
                let scale = f32::from_bits(d.image.attr[17]);
                if scale.is_finite() && scale > 0.0 {
                    s.scale = scale
                }
                s.rot = std::array::from_fn(|k| d.image.attr[6 + k] as i32);
                s.blend = d.image.info[18] as i32;
                self.state.sprites.insert(i, s);
                continue;
            }
            let Some(mut s) = self.restore_image(&d.image) else {
                continue;
            };
            s.user = d.user;
            s.locked = d.flags & FLAG_LOCKED != 0;
            s.filters = (1..13).filter(|k| d.flags & 1 << k != 0).collect();
            if d.flags & FLAG_SHAKE != 0 && d.shake[2] == -1 {
                s.shake = Some(Shake {
                    kind: d.shake[0],
                    amp: d.shake[1],
                    start: now,
                    dur: -1,
                })
            }
            let named: Vec<u8> = d.graphic[17..25].iter().flat_map(|w| w.to_le_bytes()).collect();
            let anim = if d.graphic[8] & FLAG_ANIM != 0 && d.anim != 0 {
                Some(sjis(&named).to_uppercase())
            } else {
                self.graphics.get(&s.name).and_then(|g| g.anim.clone())
            };
            s.anim = anim.and_then(|n| {
                Some(Anim::new(
                    n.clone(),
                    self.assets.get(&format!("{n}.ANI"))?.to_vec(),
                    now,
                ))
            });
            self.state.sprites.insert(i, s);
        }
        for (i, d) in f.sprites.iter().enumerate() {
            let Some(d) = d.as_ref().filter(|d| d.flags & FLAG_MIX != 0) else {
                continue;
            };
            for (slot, o) in d.ops.iter().enumerate().filter(|o| o.1[0] != 0) {
                if o[0] & CHILD != 0 {
                    let Some(a) = f
                        .sprites
                        .get(o[1] as usize)
                        .and_then(Option::as_ref)
                        .map(|c| &c.image.attr)
                    else {
                        continue;
                    };
                    let half = |w: u32, hi: bool| (if hi { w >> 16 } else { w }) as u16 as i16 as i32;
                    let rel = Relation {
                        parent: i as i32,
                        scale: f32::from_bits(a[18]),
                        rot: [a[9] as i32, a[10] as i32, a[11] as i32],
                        color: [
                            half(a[20], false),
                            half(a[20], true),
                            half(a[21], false),
                            half(a[21], true),
                        ],
                    };
                    if let Some(c) = self.state.sprites.get_mut(&o[1]) {
                        c.rel = Some(rel)
                    }
                }
                if o[0] & !CHILD != 0 {
                    self.mix(i as i32, *o)
                }
                if let Some(s) = self.state.sprites.get_mut(&(i as i32)) {
                    s.ops[slot] = *o
                }
            }
        }
        self.restore_sound(f);

        self.history = f
            .history
            .chunks_exact(save::HISTORY_ENTRY)
            .take(f.history_count.min(save::HISTORY_LEN as u32) as usize)
            .map(|e| History {
                name: get_str(&e[..255]).to_vec(),
                text: get_str(&e[255..510]).to_vec(),
                voice: sjis(&e[510..]),
            })
            .rev()
            .collect();

        let w = &f.window;
        if w.on != 0 {
            let r = &w.rect;
            let t = &mut self.state.text;
            (t.ready, t.size, t.spacing, t.x, t.y, t.w, t.h, t.nx, t.ny) =
                (true, r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7]);
            t.btn_group = (0..16).contains(&r[8]).then_some(r[8]);
            self.state.icon_mode = w.visible as i32;
            // The newest history entry is what the window was showing.
            if let Some(h) = self.history.back() {
                (t.name, t.body, t.voice) = (h.name.clone(), h.text.clone(), h.voice.clone());
                self.state.text.length = self.text_length(&self.state.text.body);
            }
            if w.mode == 1 {
                restore_page(&mut self.state.text, w)
            }
            if let Some(b) = &w.base {
                let mut b = b.clone();
                let [file, alpha] = [self.system.config[WINDOW_FILE], self.system.config[WINDOW_ALPHA]];
                if file != -1 {
                    b.file = file as u32
                }
                if let Some(mut s) = self.restore_image(&b) {
                    if alpha != -1 {
                        s.color = s.color & 0xff_ffff | (alpha.clamp(0, 255) as u32) << 24
                    }
                    s.visible = false;
                    self.state.sprites.insert(BASE_SLOT, s);
                }
            }
            for (i, d) in w.icons.iter().enumerate() {
                let Some((d, ms)) = d else { continue };
                self.state.icon_ms[i] = *ms as i32;
                if let Some(mut s) = self.restore_image(d) {
                    (s.visible, s.rect) = (false, None);
                    self.state.sprites.insert(BASE_SLOT + 1 + i as i32, s);
                }
            }
            if let Some(g) = self.state.text.btn_group {
                for (_, s) in self
                    .state
                    .sprites
                    .range_mut(BTN_SLOT + g * 128..BTN_SLOT + (g + 1) * 128)
                {
                    s.visible = false
                }
            }
        }
        self.state.action_cur = f.action as usize % 8;
        for (d, a) in self.state.actions.iter_mut().zip(&f.actions) {
            if let Some(b) = a {
                *d = Self::restore_action(b, now)
            }
        }
    }

    pub(super) fn restore_sound(&mut self, f: &SaveFile) {
        let name = |e: &Self, id: u32, w: &[u32]| {
            if id as i32 & STR != 0 {
                sjis(&w.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>()).to_uppercase()
            } else {
                e.name(id as i32)
            }
        };
        for (i, d) in f.bgm.iter().enumerate().filter(|d| d.1[1] != 0) {
            let n = name(self, d[1], &d[8..16]);
            let flags = d[2] as i32 & !PAUSED;
            self.play(
                Bus::Bgm,
                i as i32,
                &n,
                Playing {
                    file: d[1] as i32,
                    flags,
                    volume: d[3] as i32,
                    args: [d[17] as i32, d[18] as i32, d[19] as i32],
                    ..Default::default()
                },
                2000,
            );
            if d[2] as i32 & PAUSED != 0 {
                self.pause(Bus::Bgm, i as i32, true, 0)
            }
        }
        self.state.se_pan = f.se_wait as i32;
        for (i, d) in f.se.iter().enumerate().filter(|d| d.1[1] != 0) {
            let n = name(self, d[1], &d[8..16]);
            if d[2] & 1 != 0 {
                self.play(
                    Bus::Se,
                    i as i32,
                    &n,
                    Playing {
                        file: d[1] as i32,
                        flags: d[2] as i32,
                        args: [d[3] as i32, 0, 0],
                        pan: if d[2] & 32 != 0 { d[7] as i32 } else { 0 },
                        ..Default::default()
                    },
                    2000,
                );
            }
            self.state.loaded.insert(i as i32, (d[1] as i32, n, d[3] as i32));
        }
        self.state.pan = f
            .pan
            .iter()
            .map(|p| {
                (
                    if p.1 != 0 || p.2[0] == 0 {
                        p.0
                    } else {
                        table_id(p.0)
                    },
                    p.1 != 0,
                    sjis(&p.2).to_uppercase(),
                )
            })
            .collect();
        for (i, d) in f.bgv.iter().enumerate() {
            let i = i as i32;
            if d[14] != 0 {
                let b: Vec<u8> = d[15..19].iter().flat_map(|w| w.to_le_bytes()).collect();
                self.state.bgv_auto.insert(i, sjis(&b).to_uppercase());
            }
            if d[1] != 0 && d[2] & 1 != 0 {
                let n = self.name(d[1] as i32);
                self.play(
                    Bus::Bgv,
                    i,
                    &n,
                    Playing {
                        file: d[1] as i32,
                        flags: d[2] as i32,
                        ..Default::default()
                    },
                    2000,
                );
                if d[13] != 0 {
                    self.pause(Bus::Bgv, i, true, 0)
                }
            }
        }
    }
}
