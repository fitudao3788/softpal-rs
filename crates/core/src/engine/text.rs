//! The text window, its icon and the choices.
use super::*;

impl Engine {
    /// Current colours and effect.
    pub(super) fn ink(&self) -> Ink {
        Ink {
            fg: self.state.text.fg | 0xff00_0000,
            edge: self.state.text.edge | 0xff00_0000,
            effect: self.state.font_effect,
        }
    }

    /// Glyphs are drawn one pixel inside of the picture they belong to.
    pub(super) fn draw_flow(&mut self, flow: &Flow, at: (i32, i32), ink: Ink, out: &mut Frame) {
        let Some(f) = self.assets.font(self.state.font_type) else {
            return;
        };
        out.text(
            &mut self.cache,
            &f,
            self.assets.font(0).as_ref(),
            &flow.glyphs,
            (at.0 + 1, at.1 + 1),
            ink,
            255,
            None,
        );
    }

    pub(super) fn speaker_colors(&self, name: &[u8]) -> Option<(u32, u32)> {
        self.ext
            .colors
            .iter()
            .flatten()
            .find(|c| !name.is_empty() && c.0 == name)
            .map(|c| (c.1 | 0xff00_0000, c.2))
    }

    pub(super) fn draw_preview(&mut self, out: &mut Frame) {
        let ink = self.ink();
        let (now, speed, wait) = (
            self.state.now,
            self.system.config[TEXT_SPEED].max(0) as u64,
            self.system.config[AUTO_SPEED].max(0) as u64,
        );
        let size = self.state.font_size.max(8);
        let Some(p) = &mut self.state.preview else { return };
        let Some(f) = self.assets.font(self.state.font_type) else {
            return;
        };
        let flow = layout(&f, &p.text, size as f32, p.w, 0, 0);
        let length = flow.length + 64;
        let units = (length / size) as u64;
        // It starts over after the time automatic mode would wait. Without a speed it simply stays.
        if p.until.is_some_and(|u| now >= u) {
            (p.start, p.until) = (now, None)
        }
        let done = now >= p.start + speed * units;
        if done && speed > 0 && p.until.is_none() {
            p.until = Some(now + wait * units + 500)
        }
        let reveal = (!done).then(|| Reveal {
            at: ((now - p.start) as f32 / (speed * units).max(1) as f32 * (length + 64) as f32) as i32,
            x: p.x,
            y: p.y,
            width: (p.w + size + 3) & !3,
            step: flow.step,
        });
        out.text(
            &mut self.cache,
            &f,
            self.assets.font(0).as_ref(),
            &flow.glyphs,
            (p.x + 1, p.y + 1),
            ink,
            255,
            reveal,
        );
    }

    /// Puts the waiting icons behind the last character.
    pub(super) fn place_icons(&mut self) {
        let Some(f) = self.assets.font(self.state.font_type) else {
            return;
        };
        let t = &self.state.text;
        let (x, y) = layout(&f, &t.body, t.size as f32, t.w, t.h, t.spacing).pen;
        let at = (self.state.icon_mode == 1).then_some((t.x + x, t.y + y + t.spacing + 3));
        for i in 1..=3 {
            if let Some(s) = self.state.sprites.get_mut(&(BASE_SLOT + i)) {
                (s.ox, s.oy) = at.map_or((0, 0), |a| (a.0 - s.x, a.1 - s.y))
            }
        }
    }

    pub(super) fn draw_text(&mut self, out: &mut Frame) {
        let ink = self.ink();
        let Self {
            state, assets, cache, ..
        } = self;
        let text_box = &state.text;
        if !text_box.visible
            || text_box.body.is_empty() && text_box.name.is_empty() && text_box.page.is_empty()
        {
            return;
        }
        let Some(f) = assets.font(state.font_type) else {
            return;
        };
        let ruby = assets.font(0);
        let alpha = state.sprites.get(&TEXT_SLOT).map_or(255, |s| {
            ((s.color >> 24) as f32 + s.act.alpha).clamp(0.0, 255.0) as u32
        });
        let size = text_box.size.max(8) as f32;
        if text_box.novel && text_box.above > 0 {
            let flow = layout(
                &f,
                &text_box.page[..text_box.above.min(text_box.page.len())],
                size,
                text_box.w,
                0,
                text_box.spacing,
            );
            out.text(
                cache,
                &f,
                ruby.as_ref(),
                &flow.glyphs,
                (text_box.page_at[0] + 1, text_box.page_at[1] + 1),
                ink,
                alpha,
                None,
            );
        }
        let ink = text_box.tint.map_or(ink, |(fg, edge)| Ink {
            fg,
            edge: edge | 0xff00_0000,
            ..ink
        });
        let body = layout(&f, &text_box.body, size, text_box.w, text_box.h, text_box.spacing);
        let reveal = (text_box.done_at.is_none() && text_box.dur > 0).then(|| {
            let part = (state.now.saturating_sub(text_box.start) as f32 / text_box.dur as f32).min(1.0);
            Reveal {
                at: (part * (text_box.length + 64) as f32) as i32,
                x: text_box.x,
                y: text_box.y,
                width: (text_box.w + text_box.size + 3) & !3,
                step: if text_box.body.windows(8).any(|w| w == b"<center>") {
                    text_box.h
                } else {
                    body.step
                },
            }
        });
        out.text(
            cache,
            &f,
            ruby.as_ref(),
            &body.glyphs,
            (text_box.x + 1, text_box.y + 1),
            ink,
            alpha,
            reveal,
        );
        let name = layout(&f, &text_box.name, size, 0, 0, 0);
        out.text(
            cache,
            &f,
            ruby.as_ref(),
            &name.glyphs,
            (text_box.name_x + 1, text_box.name_y + 1),
            ink,
            alpha,
            None,
        );
    }

    pub(super) fn draw_choices(&mut self, out: &mut Frame) {
        if self.state.choices.is_empty() || self.state.choices_off {
            return;
        }
        let Some(src) = self.source(self.state.select[0]) else {
            return;
        };
        let Some((_, _, w, h)) = self.info(&src) else {
            return;
        };
        let (mut draws, ink, font) = (vec![], self.ink(), self.state.font_type);
        let size = self.state.font_size.max(8);
        for (i, choice) in self.state.choices.iter().enumerate() {
            let on = self.state.select_hover == Some(i);
            // The text takes the colour too; one that cannot be chosen is half transparent.
            let color = self.state.select[if on { 2 } else { 1 }] as u32 | 0xff00_0000;
            let (color, inner) = if choice.flags & 2 == 0 {
                (color & 0xff_ffff | 0x7f00_0000, 0x7fff_ffff)
            } else {
                (color, color)
            };
            draws.push(Draw {
                color,
                cell: (0, choice.cell + on as i32),
                ..Draw::image(src.clone(), choice.x as f32, choice.y as f32)
            });
            let text = self.text(choice.text);
            let Some((_, tw, th)) = self
                .assets
                .font(font)
                .map(|f| crate::font::label(&f, &text, size))
            else {
                continue;
            };
            let label = Source::Text {
                text,
                size: size as u32,
                color: ink.fg,
                edge: ink.edge,
                effect: ink.effect,
                font,
                width: tw as u32,
                height: th as u32,
            };
            draws.push(Draw {
                color: inner,
                ..Draw::image(
                    label,
                    (choice.x + (w >> 1) - (tw >> 1)) as f32,
                    (choice.y + (h >> 1) - (th >> 1)) as f32,
                )
            });
        }
        out.draw(&self.assets, &mut self.cache, &draws);
    }

    pub(super) fn text_length(&self, body: &[u8]) -> i32 {
        let t = &self.state.text;
        self.assets.font(self.state.font_type).map_or(0, |f| {
            layout(&f, body, t.size.max(8) as f32, t.w, t.h, t.spacing).length
        }) + 64
    }

    /// `timed` functions take the display time as another argument.
    pub(super) fn begin_text(&mut self, stop: bool, timed: bool, keep: bool) {
        let [voice, name, text] = self.args();
        let speed = if timed { self.args::<1>()[0] } else { 0 };
        self.thumb = None;
        let body = self.expand(&self.text(text));
        let name = if name == NONE {
            vec![]
        } else {
            self.expand(&self.name_or_text(name))
        };
        let seen = self.mark_read(text);
        self.state.text.seen = seen;
        if self.skip && !seen && self.system.config[SKIP_UNREAD] == 0 {
            self.skip = false;
            self.notify(NOTICE_SKIP, 0);
        }
        let voice_name = self.name(voice);
        if !voice_name.is_empty() {
            self.stop(Bus::Voice, -1, 0);
            self.voice(0, voice, 0, 0);
        } else if self.system.voice_cut != 0 {
            self.stop(Bus::Voice, -1, 0)
        }
        self.state.save_text.clone_from(&body);
        if keep {
            self.history.push_back(History {
                name: name.clone(),
                text: body.clone(),
                voice: voice_name.clone(),
            });
            if self.history.len() > 128 {
                self.history.pop_front();
            }
        }
        let length = self.text_length(&body);
        let now = self.state.now;
        let tint = self
            .ext
            .colors
            .iter()
            .flatten()
            .find(|c| !name.is_empty() && c.0 == name)
            .map(|c| (c.1 | 0xff00_0000, c.2));
        if self.state.text.novel {
            self.turn_page(&name, &body)
        }
        let text_box = &mut self.state.text;
        text_box.tint = tint;
        (
            text_box.body,
            text_box.name,
            text_box.voice,
            text_box.start,
            text_box.length,
            text_box.done_at,
        ) = (body, name, voice_name, now, length, None);
        text_box.dur = if speed > 0 {
            speed as u32
        } else {
            (self.system.config[TEXT_SPEED].max(0) as u64 * text_box.units()) as u32
        };
        self.place_icons();
        self.show_text(true);
        self.flush();
        self.state.block = Block::Text { stop };
    }

    /// Speaker names are text ids, not file ids.
    pub(super) fn name_or_text(&self, id: i32) -> Vec<u8> {
        self.text(id)
    }

    pub(super) fn show_text(&mut self, visible: bool) {
        self.state.text.visible = visible;
        let g = self.state.text.btn_group;
        for (k, sprite) in self.state.sprites.iter_mut() {
            if *k == BASE_SLOT
                || g.is_some_and(|g| (BTN_SLOT + g * 128..BTN_SLOT + (g + 1) * 128).contains(k))
            {
                sprite.visible = visible
            }
        }
        self.state.queue.retain(|q| q.0 != BASE_SLOT);
    }
}
