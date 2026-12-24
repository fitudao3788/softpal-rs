//! Commands of the movements over time.
use super::*;

impl Engine {
    pub(super) fn action_command(&mut self, function: u8) {
        let now = self.state.now;
        match function {
            // action_run
            0 => self.start_action(1),
            // action_sync_run
            1 => self.start_action(2),
            // action_loop_run
            2 => self.start_action(3),
            // action_clear
            3 => {
                let [n] = self.args();
                if let Some(n) = self.action_index(n) {
                    self.finish_action(n)
                }
            }
            // action_sync_wait
            4 => {
                let [n] = self.args();
                if let Some(n) = self.action_index(n) {
                    self.state.block = Block::Action(n)
                }
            }
            // action_add
            5 => self.add_section(0, 3),
            // action_add
            6 => self.add_section(6, 2),
            // action_add
            7 => self.add_section(1, 2),
            // action_add
            8 => self.add_section(2, 1),
            // action_add
            9 => self.add_section(3, 0),
            // action_add
            0xa => self.add_section(4, 3),
            // action_add
            0xb => self.add_section(5, 1),
            // action_add
            0xe => self.add_section(7, 3),
            // action_add
            0xf => self.add_section(8, 3),
            // action_add
            0x11 => self.add_section(10, 3),
            // action_add
            0x10 => self.add_section(9, 2),
            // action_add
            0x1f => self.add_section(16, 5),
            // action_add
            0x20 => self.add_section(17, 3),
            // action_add
            0x21 => self.add_section(18, 8),
            // action_add
            0x22 => self.add_section(19, 8),
            // action_add
            0x12 => self.add_section(11, 2),
            // action_add
            0x13 => self.add_section(12, 4),
            // action_add
            0x14 => self.add_section(13, 2),
            // action_add
            0x15 => self.add_section(14, 4),
            // action_add
            0x1d => self.add_section(15, 3),
            // set_active_action
            0x17 => {
                let [n] = self.args();
                let v = self.state.action_cur as i32;
                self.ret(v);
                if (0..8).contains(&n) {
                    self.state.action_cur = n as usize
                }
            }
            // get_active_action
            0x18 => {
                let v = self.state.action_cur as i32;
                self.ret(v)
            }
            // action_clear_all
            0x1c => (0..8).for_each(|n| self.finish_action(n)),
            // set_action_clear
            0x1e => {
                let [n] = self.args();
                if let Some(n) = self.action_index(n) {
                    self.state.clear_action[n] = true
                }
            }
            // action_push
            0xc => {
                let n = self.state.action_cur;
                self.state.set_aside = Some((n, std::mem::take(&mut self.state.actions[n])))
            }
            // action_pop
            0xd => {
                if let Some((n, a)) = self.state.set_aside.take() {
                    self.state.actions[n] = a
                }
            }
            // action_add, action_sync_run_all, action_add
            0x19..=0x1b => {
                let [v] = self.args();
                let (mode, instant) = (function - 0x18, !self.effects() || self.fast());
                for n in 0..8 {
                    let action = &mut self.state.actions[n];
                    if action.mode != 0 || action.lines.is_empty() {
                        continue;
                    }
                    (action.mode, action.start, action.loops) = (mode, now, if mode == 3 { v } else { 0 });
                    action.done.clear();
                    if instant {
                        self.finish_action(n)
                    }
                }
                if function == 0x1a && !instant {
                    self.state.block = Block::Actions
                }
            }
            _ => self.unknown_command(0x11, function),
        }
    }
}
