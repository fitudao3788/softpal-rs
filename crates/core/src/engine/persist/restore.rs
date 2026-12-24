//! Continues the game from a save.
use super::*;

pub(super) fn restore_page(text_box: &mut TextBox, w: &save::Window) {
    text_box.novel = true;
    text_box.page_at = std::array::from_fn(|i| word(&w.body, i * 4));
    (text_box.named, text_box.used, text_box.page) = (
        word(&w.body, 16) != 0,
        word(&w.body, 24),
        get_str(&w.body[PAGE_TEXT..]).to_vec(),
    );
    (text_box.above, text_box.body, text_box.name) = (text_box.page.len(), vec![], vec![]);
}

pub(super) fn table_id(i: i32) -> i32 {
    match i {
        ..16 => 0x100_0000 | i & 0xffff,
        16..144 => i - 16,
        _ => 0x200_0000 | (((i - 144) / 128) << 20) | ((i - 144) % 128),
    }
}

impl Engine {
    pub(super) fn restore_action(bytes: &[u8], now: u64) -> Action {
        let mut action = Action {
            mode: word(bytes, 24).clamp(1, 3) as u8,
            start: now,
            loops: word(bytes, 20),
            ..Default::default()
        };
        for line_number in 0..32 {
            let line = &bytes[FIRST_LINE + line_number * LINE..][..LINE];
            let secs: Vec<Section> = (0..word(line, 0).clamp(0, 32) as usize)
                .map(|i| i * SECTION)
                .map(|d| Section {
                    kind: word(line, d + 72) as u8,
                    target: if word(line, d + 72) == 9 {
                        word(line, d + 8)
                    } else {
                        table_id(word(line, d + 8))
                    },
                    params: std::array::from_fn(|i| word(line, d + 12 + i * 4)),
                    dur: word(line, d + 76).max(1) as u32,
                })
                .collect();
            if !secs.is_empty() {
                action.lines.insert(line_number as i32, secs);
            }
        }
        action
    }

    pub(super) fn restore_image(&mut self, image: &Image) -> Option<Sprite> {
        let file = image.file as i32;
        let name = if file & STR != 0 {
            sjis(&image.name).to_uppercase()
        } else {
            self.name(file)
        };
        let src = match self.graphics.get(&name) {
            Some(g) => Self::source_of(&g.image),
            None => Self::source_of(&name),
        }?;
        let src = match src {
            Source::Solid(.., c) if image.info[7] != 0 && image.info[8] != 0 => {
                Source::Solid(image.info[7].min(2048), image.info[8].min(2048), c)
            }
            s => s,
        };
        self.info(&src)?;
        let attributes = &image.attr;
        let attribute = |n: usize| attributes[n] as i32;
        let mut sprite = Sprite::new(src, file, image.info[13] as i32);
        sprite.name = name;
        (
            sprite.visible,
            sprite.x,
            sprite.y,
            sprite.depth,
            sprite.ox,
            sprite.oy,
        ) = (
            image.info[0] != 0,
            attribute(0),
            attribute(1),
            attribute(2),
            attribute(3),
            attribute(4),
        );
        sprite.rot = [attribute(6), attribute(7), attribute(8)];
        if attributes[12] != 0 {
            sprite.rect = Some([attribute(13), attribute(14), attribute(15), attribute(16)])
        }
        sprite.scale = f32::from_bits(attributes[17]);
        if !sprite.scale.is_finite() {
            sprite.scale = 1.0
        }
        sprite.color = attributes[19];
        sprite.blend = image.info[18] as i32;
        Some(sprite)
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
        let state = &mut self.state;
        state.vm = old.vm;
        state.vm.clear();
        (
            state.now,
            state.files,
            state.sys_btn,
            state.shots,
            state.strings,
            state.next_string,
        ) = (
            old.now,
            old.files,
            old.sys_btn,
            old.shots,
            old.strings,
            old.next_string,
        );
        (
            state.font_size,
            state.font_type,
            state.font_effect,
            state.save_type,
            state.save_effect,
        ) = (
            old.font_size,
            old.font_type,
            old.font_effect,
            old.save_type,
            old.save_effect,
        );
        (
            state.thumb_file,
            state.bgv_off,
            state.pan,
            state.copies,
            state.title,
            state.save_text,
        ) = (
            old.thumb_file,
            old.bgv_off,
            old.pan,
            old.copies,
            old.title,
            old.save_text,
        );
        (
            state.hist,
            state.hist_rect,
            state.hist_icon,
            state.save_font,
            state.thumb,
            state.save_rect,
        ) = (
            old.hist,
            old.hist_rect,
            old.hist_icon,
            old.save_font,
            old.thumb,
            old.save_rect,
        );
        (state.text.fg, state.text.edge, state.mosaic) = (old.text.fg, old.text.edge, old.mosaic);
    }

    pub(super) fn restore(&mut self, save: &SaveFile) {
        for bus in [Bus::Bgm, Bus::Se, Bus::Voice, Bus::Bgv] {
            self.stop(bus, -1, 0)
        }
        let playing: Vec<i32> = self.movies.keys().copied().collect();
        playing.into_iter().for_each(|k| self.close_movie(k));
        self.hist_view = None;
        self.thumb = None;
        self.effect = None;
        let now = self.state.now;
        // What the file does not cover keeps its current value: settings, shortcuts, layout of lists.
        let old = std::mem::replace(&mut self.state, Self::blank(Vm::new(&self.tables)));
        let state = &mut self.state;
        (
            state.vm,
            state.now,
            state.files,
            state.sys_btn,
            state.shots,
            state.font_size,
        ) = (old.vm, now, old.files, old.sys_btn, old.shots, old.font_size);
        (
            state.font_type,
            state.font_effect,
            state.save_type,
            state.save_effect,
        ) = (old.font_type, old.font_effect, old.save_type, old.save_effect);
        (state.thumb_file, state.bgv_off) = (old.thumb_file, old.bgv_off);
        (
            state.hist,
            state.hist_rect,
            state.hist_icon,
            state.save_font,
            state.thumb,
            state.save_rect,
        ) = (
            old.hist,
            old.hist_rect,
            old.hist_icon,
            old.save_font,
            old.thumb,
            old.save_rect,
        );
        (state.text.fg, state.text.edge, state.no_save, state.mosaic) =
            (old.text.fg, old.text.edge, old.no_save, save.reserved as i32);
        state.title = save.title;
        state.save_text = get_str(&save.text).to_vec();
        state.after = (save.after != u32::MAX).then(|| self.tables.label_id(save.after));

        self.restore_script(save);
        self.restore_buttons(save);
        self.state.select.copy_from_slice(&save.select[..4]);
        self.state.select_proc = std::array::from_fn(|i| {
            if save.select[4 + i] == 0 {
                0
            } else {
                self.tables.label_id(save.select[4 + i] as u32)
            }
        });
        if save.thread[0] != 0 {
            self.state.thread = Some((self.tables.label_id(save.thread[3]), save.thread[1] != 0))
        }
        self.restore_effects(save, now);
        self.restore_player(&save.player);

        self.restore_sprites(save, now);
        self.restore_mixes(save);
        self.restore_sound(save);

        self.restore_history(save);
        self.restore_window(save);
        self.state.action_cur = save.action as usize % 8;
        for (d, a) in self.state.actions.iter_mut().zip(&save.actions) {
            if let Some(b) = a {
                *d = Self::restore_action(b, now)
            }
        }
    }

    /// Where the script was, with its variables and texts.
    fn restore_script(&mut self, save: &SaveFile) {
        let state = &mut self.state;
        let vm = &mut state.vm;
        vm.restore(&save.globals, &save.stack, &save.args, save.base, save.arg_top);
        (vm.pc, vm.sp) = (save.pc as usize / 4, save.sp as usize);
        vm.saved = (0..save.pushed.min(32) as usize)
            .map(|i| {
                save.arrays
                    .get(i * 4096..(i + 1) * 4096)
                    .map_or_else(|| vec![0; 4096], <[i32]>::to_vec)
            })
            .collect();
        vm.frames = save
            .calls
            .iter()
            .map(|c| crate::vm::Frame {
                pc: *c as usize / 4,
                kind: FrameKind::Call,
                block: Block::None,
            })
            .collect();
        state.next_string = save.next_string as usize % 8;
        for (d, b) in state.strings.iter_mut().zip(save.strings.as_chunks::<255>().0) {
            *d = get_str(b).to_vec()
        }
        state.priority = save.base_priority;
    }

    fn restore_buttons(&mut self, save: &SaveFile) {
        for (number, saved) in save.groups.iter().enumerate().filter(|g| g.1.active != 0) {
            let mut group = Group {
                active: true,
                sounds: saved.se.map(|s| if s == 0 { NONE } else { s }),
                pushed: -1,
                onmouse: -1,
                offmouse: -1,
                ..Default::default()
            };
            for (l, k) in saved.linked.iter().zip([0, 2, 1, 3]) {
                if *l >= 0 {
                    self.state.linked[k] = Some((number, *l))
                }
            }
            for (&i, button) in &saved.buttons {
                let Some(mut s) = self.restore_image(&button.image) else {
                    continue;
                };
                // Buttons are cut by their state, a stored cell is only the last one shown.
                if s.rect.is_some_and(|r| {
                    Some((r[2] - r[0], r[3] - r[1])) == self.cache.peek(&s.src).map(|f| f.cell())
                }) {
                    s.rect = None
                }
                let label = |n: usize| self.tables.label_id(button.link[n]);
                group.buttons.insert(
                    i as i32,
                    Button {
                        click: label(1),
                        over: label(2),
                        leave: label(3),
                        enabled: true,
                        toggle: 0,
                        flags: 1,
                        look: 0,
                    },
                );
                self.state
                    .sprites
                    .insert(BTN_SLOT + number as i32 * 128 + i as i32, s);
            }
            self.state.groups[number] = group;
        }
    }

    /// Shaking, weather and waves of the whole screen.
    fn restore_effects(&mut self, save: &SaveFile, now: u64) {
        self.state.shake = save.effects[0].map(|a| Shake {
            kind: a[0],
            amp: a[1],
            start: now,
            dur: a[2],
        });
        for i in 0..2 {
            self.state.weather[i] = save.effects[1 + i].map(|a| Weather::from_words(i, a, now))
        }
        self.state.raster = save.effects[3].map(|a| {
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
    }

    fn restore_sprites(&mut self, save: &SaveFile, now: u64) {
        self.state.faces = save.faces;
        for (i, stored) in save.sprites.iter().enumerate() {
            let (Some(d), i) = (stored, i as i32) else {
                continue;
            };
            if d.flags & FLAG_MOVIE != 0 {
                let id = d.image.file as i32;
                let name = if id & STR != 0 {
                    sjis(&d.image.name).to_uppercase()
                } else {
                    self.name(id)
                };
                if !self.open_movie(i, &name, d.looped != 0) {
                    continue;
                }
                let mut movie = Sprite::new(Source::Movie(i), id, d.image.info[13] as i32);
                (
                    movie.x,
                    movie.y,
                    movie.depth,
                    movie.color,
                    movie.visible,
                    movie.name,
                    movie.looped,
                ) = (
                    d.image.attr[0] as i32,
                    d.image.attr[1] as i32,
                    d.image.attr[2] as i32,
                    d.image.attr[19],
                    d.image.info[0] != 0,
                    name,
                    d.looped != 0,
                );
                // The pictures have their own size, so what stretches and blends them has to come back too.
                let scale = f32::from_bits(d.image.attr[17]);
                if scale.is_finite() && scale > 0.0 {
                    movie.scale = scale
                }
                movie.rot = std::array::from_fn(|k| d.image.attr[6 + k] as i32);
                movie.blend = d.image.info[18] as i32;
                self.state.sprites.insert(i, movie);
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
    }

    /// Sprites that belong to others or are painted on them. All sprites have to be there already.
    fn restore_mixes(&mut self, save: &SaveFile) {
        for (i, d) in save.sprites.iter().enumerate() {
            let Some(d) = d.as_ref().filter(|d| d.flags & FLAG_MIX != 0) else {
                continue;
            };
            for (slot, op) in d.ops.iter().enumerate().filter(|o| o.1[0] != 0) {
                if op[0] & CHILD != 0 {
                    let Some(a) = save
                        .sprites
                        .get(op[1] as usize)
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
                    if let Some(c) = self.state.sprites.get_mut(&op[1]) {
                        c.rel = Some(rel)
                    }
                }
                if op[0] & !CHILD != 0 {
                    self.mix(i as i32, *op)
                }
                if let Some(s) = self.state.sprites.get_mut(&(i as i32)) {
                    s.ops[slot] = *op
                }
            }
        }
    }

    fn restore_history(&mut self, save: &SaveFile) {
        self.history = save
            .history
            .as_chunks::<{ save::HISTORY_ENTRY }>()
            .0
            .iter()
            .take(save.history_count.min(save::HISTORY_LEN as u32) as usize)
            .map(|e| History {
                name: get_str(&e[..255]).to_vec(),
                text: get_str(&e[255..510]).to_vec(),
                voice: sjis(&e[510..]),
            })
            .rev()
            .collect();
    }

    /// The text box with its background and icons.
    fn restore_window(&mut self, save: &SaveFile) {
        let w = &save.window;
        if w.on != 0 {
            let rect = &w.rect;
            let text_box = &mut self.state.text;
            (
                text_box.ready,
                text_box.size,
                text_box.spacing,
                text_box.x,
                text_box.y,
                text_box.w,
                text_box.h,
                text_box.name_x,
                text_box.name_y,
            ) = (
                true, rect[0], rect[1], rect[2], rect[3], rect[4], rect[5], rect[6], rect[7],
            );
            text_box.btn_group = (0..16).contains(&rect[8]).then_some(rect[8]);
            self.state.icon_mode = w.visible as i32;
            // The newest history entry is what the window was showing.
            if let Some(h) = self.history.back() {
                (text_box.name, text_box.body, text_box.voice) =
                    (h.name.clone(), h.text.clone(), h.voice.clone());
                self.state.text.length = self.text_length(&self.state.text.body);
            }
            if w.mode == 1 {
                restore_page(&mut self.state.text, w)
            }
            if let Some(b) = &w.base {
                let mut image = b.clone();
                let [file, alpha] = [self.system.config[WINDOW_FILE], self.system.config[WINDOW_ALPHA]];
                if file != -1 {
                    image.file = file as u32
                }
                if let Some(mut s) = self.restore_image(&image) {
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
                for (_, sprite) in self
                    .state
                    .sprites
                    .range_mut(BTN_SLOT + g * 128..BTN_SLOT + (g + 1) * 128)
                {
                    sprite.visible = false
                }
            }
        }
    }

    pub(super) fn restore_sound(&mut self, save: &SaveFile) {
        let name = |e: &Self, id: u32, w: &[u32]| {
            if id as i32 & STR != 0 {
                sjis(&w.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>()).to_uppercase()
            } else {
                e.name(id as i32)
            }
        };
        for (i, saved) in save.bgm.iter().enumerate().filter(|d| d.1[1] != 0) {
            let n = name(self, saved[1], &saved[8..16]);
            let flags = saved[2] as i32 & !PAUSED;
            self.play(
                Bus::Bgm,
                i as i32,
                &n,
                Playing {
                    file: saved[1] as i32,
                    flags,
                    volume: saved[3] as i32,
                    args: [saved[17] as i32, saved[18] as i32, saved[19] as i32],
                    ..Default::default()
                },
                2000,
            );
            if saved[2] as i32 & PAUSED != 0 {
                self.pause(Bus::Bgm, i as i32, true, 0)
            }
        }
        self.state.se_pan = save.se_wait as i32;
        for (i, effect) in save.se.iter().enumerate().filter(|d| d.1[1] != 0) {
            let n = name(self, effect[1], &effect[8..16]);
            if effect[2] & 1 != 0 {
                self.play(
                    Bus::Se,
                    i as i32,
                    &n,
                    Playing {
                        file: effect[1] as i32,
                        flags: effect[2] as i32,
                        args: [effect[3] as i32, 0, 0],
                        pan: if effect[2] & 32 != 0 { effect[7] as i32 } else { 0 },
                        ..Default::default()
                    },
                    2000,
                );
            }
            self.state
                .loaded
                .insert(i as i32, (effect[1] as i32, n, effect[3] as i32));
        }
        self.state.pan = save
            .pan
            .iter()
            .map(|pan| {
                (
                    if pan.1 != 0 || pan.2[0] == 0 {
                        pan.0
                    } else {
                        table_id(pan.0)
                    },
                    pan.1 != 0,
                    sjis(&pan.2).to_uppercase(),
                )
            })
            .collect();
        for (i, voice) in save.bgv.iter().enumerate() {
            let i = i as i32;
            if voice[14] != 0 {
                let b: Vec<u8> = voice[15..19].iter().flat_map(|w| w.to_le_bytes()).collect();
                self.state.bgv_auto.insert(i, sjis(&b).to_uppercase());
            }
            if voice[1] != 0 && voice[2] & 1 != 0 {
                let n = self.name(voice[1] as i32);
                self.play(
                    Bus::Bgv,
                    i,
                    &n,
                    Playing {
                        file: voice[1] as i32,
                        flags: voice[2] as i32,
                        ..Default::default()
                    },
                    2000,
                );
                if voice[13] != 0 {
                    self.pause(Bus::Bgv, i, true, 0)
                }
            }
        }
    }
}
