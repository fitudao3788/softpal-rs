//! Commands of the settings and the state of the system.
use super::*;

impl Engine {
    pub(super) fn system_command(&mut self, function: u8) {
        match function {
            // skip_set
            0 => {
                let [v] = self.args();
                // Skipping cannot start on a text that has not been read before.
                if v != 0 && self.system.config[SKIP_UNREAD] == 0 && !self.state.text.seen {
                    self.notify(NOTICE_SKIP, 0)
                } else {
                    self.skip = v != 0
                }
            }
            // skip_is
            1 => {
                let v = self.skip as i32;
                self.ret(v)
            }
            // auto_set
            2 => {
                let [v] = self.args();
                self.auto = v != 0;
                // Turning it on shows its icon at once, until the text goes on.
                let t = &mut self.state.text;
                t.icon = t.waiting || self.auto && t.visible && !t.novel;
            }
            // auto_is
            3 => {
                let v = self.auto as i32;
                self.ret(v)
            }
            4 => {
                let [v] = self.args();
                self.system.config[AUTO_SPEED] = v.clamp(0, 100)
            }
            // auto_get_time
            5 => {
                let v = self.system.config[AUTO_SPEED];
                self.ret(v)
            }
            6 => {
                let [v] = self.args();
                self.system.config[FULLSCREEN] = v;
                self.events.push(Event::Fullscreen(v != 0))
            }
            7 => {
                let [v] = self.args();
                self.system.config[SKIP_UNREAD] = v
            }
            8 => {
                let [v] = self.args();
                self.system.config[EFFECT] = v
            }
            9 => {
                let v = self.system.config[FULLSCREEN];
                self.ret(v)
            }
            0xa => {
                let v = self.system.config[SKIP_UNREAD];
                self.ret(v)
            }
            0xb => {
                let v = self.effects() as i32;
                self.ret(v)
            }
            0xc => {
                let [x, y] = self.args();
                let m = self.input.mouse;
                self.state.vm.array_set(x, m.0);
                self.state.vm.array_set(y, m.1)
            }
            0xe => self.state.vm.clear_globals(),
            // set_font_type
            0x11 => {
                let [v] = self.args();
                if (0..4).contains(&v) || v == crate::font::BUNDLED && self.assets.fonts.has_packed() {
                    self.state.font_type = v
                }
            }
            // set_font_color
            0x13 => {
                let [fg, bk] = self.args();
                (self.state.text.fg, self.state.text.edge) = (fg as u32 | 0xff00_0000, bk as u32)
            }
            // push
            0x15 => self.state.vm.save_array(),
            0x16 => self.state.vm.restore_array(),
            // lpush
            0x17 => {
                let [l] = self.args();
                if let Some(p) = self.tables.label(l) {
                    let pc = std::mem::replace(&mut self.state.vm.pc, p as usize / 4);
                    self.state.vm.call(pc, FrameKind::Call, Block::None);
                }
            }
            // lpop
            0x18 => {
                let [n] = self.args();
                for _ in 0..n.max(1) {
                    let Some(i) = self
                        .state
                        .vm
                        .frames
                        .iter()
                        .rposition(|f| f.kind != FrameKind::Thread)
                    else {
                        break;
                    };
                    self.state.vm.frames.remove(i);
                }
            }
            // set_font_size
            0x1b => {
                let [v] = self.args();
                self.state.font_size = v.clamp(6, 200)
            }
            // get_font_size
            0x1c => {
                let v = self.state.font_size;
                self.ret(v)
            }
            // get_font_type
            0x1d => {
                let v = self.state.font_type;
                self.ret(v)
            }
            // set_font_type
            0x1e => {
                let [v] = self.args();
                self.state.font_effect = v
            }
            // get_font_effect
            0x1f => {
                let v = self.state.font_effect;
                self.ret(v)
            }
            // input_clear
            0x23 => {
                let i = &mut self.input;
                (i.click, i.right, i.keys, i.wheel) = (false, false, 0, 0)
            }
            // set_hide_cursor_time
            0x31 => {
                let [v] = self.args();
                self.system.config[CURSOR_TIME] = v
            }
            // get_hide_cursor_time
            0x32 => {
                let v = self.system.config[CURSOR_TIME];
                self.ret(v)
            }
            // scene_skip
            0x33 => {
                let [l] = self.args();
                // What the script prepared stays on the screen meanwhile.
                self.from = None;
                self.frame();
                self.from = Some(self.last_pixels());
                self.state.scene_skip = Some(l);
                self.cancel_waits()
            }
            // cancel
            0x34 => {
                self.end_scene_skip(0);
            }
            // lsize
            0x35 => {
                let v = self
                    .state
                    .vm
                    .frames
                    .iter()
                    .filter(|f| f.kind != FrameKind::Thread)
                    .count() as i32;
                self.ret(v)
            }
            0xd => {
                use chrono::Datelike;
                let (at, t) = (self.args::<3>(), chrono::Local::now());
                for (d, v) in at.into_iter().zip([t.year(), t.month() as i32, t.day() as i32]) {
                    self.state.vm.array_set(d, v)
                }
            }
            // load_font
            0xf => {
                let [n] = self.args();
                let name = self.name(n);
                if self.assets.load_font(&name) {
                    self.cache.forget_text()
                } else {
                    self.report(format!("font {name} not found"))
                }
            }
            // unload_font
            0x10 => {
                self.assets.fonts.unload();
                if self.state.font_type == crate::font::BUNDLED {
                    self.state.font_type = 0
                }
            }
            // key_canncel
            0x12 => {
                self.ext.cancel = {
                    let [on, push] = self.args();
                    (on as u32, push as u32)
                }
            }
            // load_font_ex
            0x14 => {
                let [n] = self.args();
                let n = self.name(n);
                self.assets.load_symbols(&n)
            }
            0x19 => self.ext.sum = 0,
            0x1a => {
                let v = self.ext.sum as i32;
                self.ret(v)
            }
            // get_pull_key
            0x20 => {
                let v = self.ext.pull as i32;
                self.ret(v)
            }
            // get_on_key
            0x21 => {
                let v = self.ext.on as i32;
                self.ret(v)
            }
            // get_push_key
            0x22 => {
                let v = self.ext.push as i32;
                self.ret(v)
            }
            // change_window_size
            0x24 => {
                let [w, h] = self.args();
                if w > 0 && h > 0 {
                    self.events.push(Event::Resize(w as u32, h as u32))
                }
            }
            // change_aspect_mode
            0x25 => {
                let [m] = self.args();
                self.ext.aspect.0 = m.clamp(0, 3)
            }
            // aspect_position_enable
            0x26 => {
                let [v] = self.args();
                self.ext.aspect.1 = v
            }
            0x27 => {
                let v = self.ext.aspect.1;
                self.ret(v)
            }
            // get_aspect_mode
            0x28 => {
                let v = self.ext.aspect.0;
                self.ret(v)
            }
            // get_monitor_size
            0x29 | 0x2a => {
                let [x, y] = self.args();
                let v = if function == 0x29 {
                    self.ext.monitor
                } else {
                    self.ext.window_at
                };
                for (d, v) in [(x, v.0), (y, v.1)] {
                    if d != -1 {
                        self.state.vm.array_set(d, v)
                    }
                }
            }
            // get_system_metrics
            0x2b => {
                let [i] = self.args();
                let m = self.ext.monitor;
                self.ret(match i {
                    0 | 16 | 78 => m.0,
                    1 | 17 | 79 => m.1,
                    80 => 1,
                    _ => 0,
                })
            }
            // set_system_path
            0x2c => {
                let _ = self.args::<1>();
                self.ret(1)
            } // the folder for settings is the player's choice here
            // set_allmosaicthumbnail
            0x2d => {
                let [v] = self.args();
                self.system.config[1] = v
            }
            // enable_window_change
            0x2e => {
                let [v] = self.args();
                self.ext.resizable = v
            }
            // is_enable_window_change
            0x2f => {
                let v = self.ext.resizable;
                self.ret(v)
            }
            // set_cursor
            0x30 => {
                let [n, x, y] = self.args();
                let n = (n != NONE).then(|| self.name(n));
                self.events.push(Event::Cursor(n, x, y))
            }
            // get_async_key
            0x36 => {
                let [k] = self.args();
                let v = (self.input.held & vk_bit(k) != 0) as i32;
                self.ret(v)
            }
            _ => self.unknown_command(9, function),
        }
    }
}
