//! Commands of the text window.
use super::*;

impl Engine {
    pub(super) fn text_command(&mut self, function: u8) {
        let now = self.state.now;
        match function {
            // text_init
            0 => {
                let [size, x, y, w, h, nx, ny, spacing] = self.args();
                let t = &mut self.state.text;
                // The width is a multiple of four.
                (t.ready, t.size, t.x, t.y, t.w, t.h, t.name_x, t.name_y, t.spacing) =
                    (true, size, x, y, w.saturating_add(3) & !3, h, nx, ny, spacing);
            }
            // text_set_icon
            1 => {
                let [i, file, x, y] = self.args();
                let slot = BASE_SLOT + 1 + i.clamp(0, 9);
                if let Some(s) = self.put(slot, file, TEXT_Z - (slot - BASE_SLOT)) {
                    if (x, y) != (NONE, NONE) {
                        (s.x, s.y) = (x, y)
                    }
                }
                self.state.queue.retain(|q| q.0 != slot);
            }
            // text_w, text_a, text_wa, text_n
            2 | 0xf..=0x12 if self.stops_at_unread() && self.end_scene_skip(3) => {}
            2 => {
                self.checkpoint();
                self.begin_text(true, true, true)
            }
            // text_a
            0x10 => {
                self.checkpoint();
                self.begin_text(true, false, true)
            }
            // text_w, text_wa, text_n: The last one leaves no trace in the history.
            0xf | 0x11 | 0x12 => {
                self.checkpoint();
                self.begin_text(false, function != 0x11, function != 0x12)
            }
            // text_hide, text_show: The choices disappear and return together with the text.
            3 | 4 => {
                let _ = self.args::<1>();
                if !self.fast() {
                    self.show_text(function == 4);
                    self.state.choices_off = function == 3;
                    if function == 4 {
                        self.state.text.icon = self.state.text.waiting
                    }
                }
            }
            // text_set_btn
            5 => {
                let [g] = self.args();
                self.state.text.btn_group = (0..16).contains(&g).then_some(g);
            }
            // text_clear
            8 => {
                let t = &mut self.state.text;
                t.body.clear();
                t.name.clear();
                t.page.clear();
                (t.above, t.used) = (0, 0);
            }
            9 => {
                let [v] = self.args();
                self.system.config[TEXT_SPEED] = v.clamp(0, 100);
            }
            // text_get_time
            0xa => {
                let v = self.system.config[TEXT_SPEED];
                self.ret(v)
            }
            // text_window_set_alpha
            0xb => {
                let [a, keep] = self.args();
                if keep != 0 {
                    self.system.config[WINDOW_ALPHA] = a
                }
                if let Some(s) = self.state.sprites.get_mut(&BASE_SLOT) {
                    s.color = s.color & 0xff_ffff | (a.clamp(0, 255) as u32) << 24
                }
            }
            // text_cat
            0x13 => {
                let [voice, name, text, time] = self.args();
                let more = self.expand(&self.text(text));
                if name != NONE {
                    self.state.text.name = self.expand(&self.text(name))
                }
                let vn = self.name(voice);
                if !vn.is_empty() {
                    self.stop(Bus::Voice, -1, 0);
                    self.voice(0, voice, 0, 0);
                    self.state.text.voice = vn
                }
                // What is already there stays; only the new part appears.
                let speed = self.system.config[TEXT_SPEED].max(0) as u64;
                let had = speed * self.state.text.units();
                self.state.text.body.extend(more);
                self.state.text.length = self.text_length(&self.state.text.body);
                self.place_icons();
                let t = &mut self.state.text;
                t.dur = if time > 0 {
                    time as u32
                } else {
                    (speed * t.units()) as u32
                };
                (t.start, t.done_at) = (now.saturating_sub(had), None);
                self.state.block = Block::Text { stop: false };
            }
            // text_set_icon_animation_time
            0xe => {
                let [i, ms] = self.args();
                if let Some(v) = self.state.icon_ms.get_mut(i.max(0) as usize) {
                    *v = ms
                }
            }
            // enable_voice_cut
            0x17 => {
                let [v] = self.args();
                self.system.voice_cut = v
            }
            // is_voice_cut
            0x18 => {
                let v = self.system.voice_cut;
                self.ret(v)
            }
            // text_set_icon_mode
            0x20 => {
                let [v] = self.args();
                self.state.icon_mode = v
            }
            0x14 => {
                // Adds a line to the history without showing it.
                let [voice, text, name] = self.args();
                let text = self.expand(&self.text(text));
                self.state.save_text.clone_from(&text);
                let voice = if voice == NONE {
                    String::new()
                } else {
                    self.name(voice)
                };
                let name = self.expand(&self.text(name));
                self.history.push_back(History { name, text, voice });
                if self.history.len() > crate::save::HISTORY_LEN {
                    self.history.pop_front();
                }
            }
            0x15 => {
                let v = self.state.text.visible as i32;
                self.ret(v)
            }
            // text_set_base
            0x16 => {
                let [file, x, y, keep] = self.args();
                if keep == 1 {
                    self.system.config[WINDOW_FILE] = file
                }
                let vis = self.state.text.visible;
                if let Some(sprite) = self.put(BASE_SLOT, file, TEXT_Z) {
                    if (x, y) != (NONE, NONE) {
                        (sprite.x, sprite.y) = (x, y)
                    }
                    sprite.visible = vis;
                } else {
                    self.remove(BASE_SLOT)
                }
                self.state.queue.retain(|q| q.0 != BASE_SLOT);
            }
            0x19 => {
                let [t, x, y, w, _] = self.args();
                self.state.preview = Some(Preview {
                    text: self.text(t),
                    x,
                    y,
                    w,
                    z: BUTTON_Z + self.state.priority,
                    start: now,
                    until: None,
                })
            }
            0x1a => self.state.preview = None,
            0x1b | 0x1d => {} // draw the sample or the message again, which happens in every frame here
            6 => {
                (0..=3).for_each(|i| self.remove(BASE_SLOT + i));
                let text_box = &self.state.text;
                self.state.text = TextBox {
                    size: text_box.size,
                    fg: text_box.fg,
                    edge: text_box.edge,
                    ..Default::default()
                };
            }
            // text_set_rect
            7 => {
                let [kind, w, h, x, y] = self.args();
                if (0..=3).contains(&kind)
                    && let Some(s) = self.state.sprites.get_mut(&(BASE_SLOT + kind))
                {
                    (s.rect, s.x, s.y) = (Some([0, 0, w, h]), x, y)
                }
            }
            // text_voice_play
            0xc => {
                let _ = self.args::<1>();
                let v = self.state.text.voice.clone();
                self.stop(Bus::Voice, -1, 0);
                if !v.is_empty() {
                    self.voice_name(0, &v, 8, 0);
                }
            }
            0xd => {} // an internal flag of the text renderer
            // text_set_color
            0x1c => {
                let [i, name, fg, edge] = self.args();
                let name = self.text(name);
                if let Some(c) = self.ext.colors.get_mut(i as usize) {
                    *c = Some((name, fg as u32, edge as u32))
                }
            }
            // set_text_mode
            0x1e => {
                let [m] = self.args();
                let t = &mut self.state.text;
                t.novel = m == 1;
                t.page.clear();
                (t.above, t.used) = (0, 0)
            }
            // text_init_visualnovelmode
            0x1f => {
                let at = self.args();
                let t = &mut self.state.text;
                t.page_at = at;
                t.page.clear();
                (t.above, t.used, t.named) = (0, 0, false)
            }
            // text_vn_br
            0x21 => self.state.text.page.extend(b"<br>"),
            _ => self.unknown_command(2, function),
        }
    }
}
