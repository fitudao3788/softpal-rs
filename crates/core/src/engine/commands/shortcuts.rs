//! Commands of the keyboard shortcuts of the game.
use super::*;

impl Engine {
    pub(super) fn shortcut_command(&mut self, function: u8) {
        match function {
            // system_btn_set
            0 => {
                let [k, l, _] = self.args();
                self.state.sys_btn.insert(k, (l, true));
            }
            // system_btn_release
            1 => {
                let [k] = self.args();
                if k == 0xffff {
                    self.state.sys_btn.clear()
                } else {
                    self.state.sys_btn.remove(&k);
                }
            }
            // system_btn_enable
            2 => {
                let [k, on] = self.args();
                for (i, v) in self.state.sys_btn.iter_mut() {
                    if k == 0xffff || *i == k {
                        v.1 = on != 0
                    }
                }
            }
            _ => self.unknown_command(0xc, function),
        }
    }
}
