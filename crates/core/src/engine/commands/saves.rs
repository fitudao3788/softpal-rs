//! Commands of the saves.
use super::*;

impl Engine {
    pub(super) fn save_command(&mut self, function: u8) {
        match function {
            // save
            0 => {
                let [n, newest] = self.args();
                if self.save(n) && newest != 0 {
                    self.system.config[NEWEST] = n;
                }
                self.save_system()
            }
            // load
            1 => {
                let [n] = self.args();
                self.load(n);
            }
            // save_set_title
            2 => {
                let [t] = self.args();
                self.state.title = t
            }
            3 => {
                let [n, h, m, sec] = self.args();
                if let Some(t) = self.save_time(n) {
                    use chrono::Timelike;
                    for (d, v) in [(h, t.hour()), (m, t.minute()), (sec, t.second())] {
                        self.state.vm.array_set(d, v as i32)
                    }
                }
            }
            // save_set_thumbnail_size
            4 => {
                let [w, h] = self.args();
                self.state.thumb = (
                    w.clamp(1, width() as i32) as u32,
                    h.clamp(1, height() as i32) as u32,
                )
            }
            // thumbnail_set
            5 => {
                let [i, n, x, y] = self.args();
                let Some(f) = self.read_save(n) else { return };
                let [w, h] = f.size;
                if w > 0 && f.thumb.len() == w as usize * h as usize * 4 {
                    self.stamp(i, Source::Raw(w, h, f.thumb), x, y, w, h)
                }
            }
            // save_get_title, get_save_text
            6 | 0x10 => {
                let [i, n, x, y] = self.args();
                let Some(s) = self.read_save(n) else { return };
                let t = if function == 6 {
                    self.text(s.title)
                } else {
                    crate::save::get_str(&s.text).to_vec()
                };
                let (size, (w, h)) = (self.state.save_font.0.clamp(6, 100), self.state.save_rect);
                let text = match self.assets.font(self.state.save_type) {
                    Some(font) if function == 0x10 => crate::font::wrap(&font, &t, size, w as i32, h as i32),
                    _ => t,
                };
                self.label(i, text, x, y, (w, h))
            }
            // save_set_font_size
            7 => {
                let [v] = self.args();
                self.state.save_font.0 = v
            }
            8 => {
                let [n, y, m, d, w] = self.args();
                if let Some(date) = self.save_time(n) {
                    use chrono::Datelike;
                    for (slot, v) in [
                        (y, date.year()),
                        (m, date.month() as i32),
                        (d, date.day() as i32),
                        (w, date.weekday().num_days_from_sunday() as i32),
                    ] {
                        self.state.vm.array_set(slot, v)
                    }
                }
            }
            // is_save
            9 => {
                let [n] = self.args();
                let v = if n == -1 {
                    (0..1000).any(|n| self.save_path(n).exists())
                } else {
                    self.save_path(n).exists()
                } as i32;
                self.ret(v)
            }
            0xd | 0xe => {
                let [i, n, x, y, kind] = self.args();
                let Some(t) = self.save_time(n) else { return };
                let shown = match (function, kind) {
                    (0xd, 0) => t.format("%H:%M:%S"),
                    (0xd, _) => t.format("%H:%M"),
                    (_, 0) => t.format("%Y/%m/%d"),
                    _ => t.format("%Y/%m/%d %a"),
                }
                .to_string();
                // The bundled font has wide digits. Where it stands in for a system font, which has narrow ones, make up for that.
                let (size, wide) = (
                    self.state.save_font.0,
                    self.assets
                        .font(self.state.save_type)
                        .is_some_and(|f| f.id & 7 == crate::font::BUNDLED as u8)
                        && self.state.save_type != crate::font::BUNDLED,
                );
                if wide {
                    self.state.save_font.0 = size * 5 / 7
                }
                self.label(
                    i,
                    shown.into_bytes(),
                    x,
                    y + if wide { size / 7 } else { 0 },
                    (self.state.save_rect.0, size.clamp(6, 100) as u32 + 6),
                );
                self.state.save_font.0 = size
            }
            // save_set_text_rect
            0xf => {
                let [w, h] = self.args();
                self.state.save_rect = (
                    w.clamp(1, width() as i32) as u32,
                    h.clamp(1, height() as i32) as u32,
                )
            }
            // get_new_savefile
            0x11 => {
                let v = self.system.config[NEWEST];
                self.ret(v)
            }
            // save_set_text
            0x15 => {
                let [t] = self.args();
                self.state.save_text = self.expand(&self.text(t))
            }
            // thumbnail_renew
            0x16 => self.thumb = Some(self.thumbnail()),
            // save_set_font_color
            0x1b => {
                let [fg, bk] = self.args();
                (self.state.save_font.1, self.state.save_font.2) = (fg as u32 & 0xff_ffff, bk as u32)
            }
            // delete_file
            0x1c => {
                let [n] = self.args();
                let v = self.delete_save(n) as i32;
                self.ret(v)
            }
            // move_file
            0x1d => {
                let [a, b] = self.args();
                let v = self.swap_saves(a, b) as i32;
                self.ret(v)
            }
            // copy_file
            0x1e => {
                let [a, b] = self.args();
                let v = self.copy_save(a, b) as i32;
                self.ret(v)
            }
            // save_lock
            0x20 => {
                let [n, on] = self.args();
                self.set_locked(n, on)
            }
            // is_save_lock
            0x21 => {
                let [n] = self.args();
                let v = self.is_locked(n) as i32;
                self.ret(v)
            }
            // save_thumbnail_mosaic_set
            0xc => {
                let [v] = self.args();
                self.state.mosaic = v
            }
            // set_load_after_process
            0x18 => {
                let [l] = self.args();
                self.state.after = (l != -1).then_some(l)
            }
            0x19 => self.save_system(),
            // is_prev_data
            0x22 => {
                let v = self.previous.is_some() as i32;
                self.ret(v)
            }
            // save_point_clear
            0x23 => (self.snapshot, self.previous) = (None, None),
            // save_point_lock
            0x24 => {
                let [v] = self.args();
                self.state.no_save = v != 0
            }
            // save_point
            0xb => {
                let [n] = self.args();
                if n == persist::PREVIOUS {
                    self.previous.clone_from(&self.snapshot);
                }
                self.checkpoint_at(0)
            }
            0xa => {
                let [n, i] = self.args();
                let v = self
                    .read_save(n)
                    .and_then(|s| s.globals.get(i as usize).copied())
                    .unwrap_or(0);
                self.ret(v)
            }
            // save_set_font_type
            0x17 => {
                let [v] = self.args();
                self.state.save_type = v
            }
            // save_set_font_effect
            0x1a => {
                let [v] = self.args();
                self.state.save_effect = v
            }
            // load_thumbnail
            0x1f => {
                let [n] = self.args();
                self.state.thumb_file = (n != NONE).then(|| self.name(n))
            }
            _ => self.unknown_command(0xa, function),
        }
    }
}
