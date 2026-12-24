//! Commands of the choices.
use super::*;

impl Engine {
    pub(super) fn choice_command(&mut self, function: u8) {
        match function {
            0 => self.state.select = self.args(),
            // The jump comes back to this command.
            1 if self.fast() && self.end_scene_skip(3) => {}
            1 => {
                self.checkpoint();
                let [v] = self.args();
                self.show_text(v != 0);
                self.state.scene_skip = None;
                self.state.choices.clear();
                self.state.select_z = TEXT_Z + self.state.priority;
                (self.state.select_hover, self.state.select_key) = (None, -1);
                self.notify(NOTICE_CHOICE, 0)
            }
            2 => {
                let [text, label, x, y, flags, cell] = self.args();
                if flags & 1 != 0 {
                    self.state.choices.push(Choice {
                        text,
                        label,
                        x,
                        y,
                        flags,
                        cell,
                    })
                }
            }
            3 => {
                self.flush();
                self.state.block = Block::Select
            }
            4 => self.state.choices.clear(),
            6 => self.state.select_proc = self.args(),
            5 => {
                let [i, v] = self.args();
                if let Some(c) = self.state.choices.get_mut(i as usize) {
                    c.cell = v * 3
                }
            }
            7 => {
                let [v] = self.args();
                self.state.select_lock = v != 0
            }
            8 => {
                let v = self.state.select_hover.map_or(-1, |i| i as i32);
                self.ret(v)
            }
            9 | 0xa => {
                let v = self.ext.chosen;
                self.ret(v)
            }
            _ => self.unknown_command(6, function),
        }
    }
}
