//! Commands of the small categories: numbers, the background script, transitions and notices.
use super::*;

impl Engine {
    pub(super) fn number_command(&mut self, function: u8) {
        match function {
            // random
            0 => {
                let [a, b] = self.args();
                let n = (b - a + 1).max(1);
                let v = (self.random() >> 1) as i32 % n + a;
                self.ret(v)
            }
            // abs
            1 => {
                let [a] = self.args();
                self.ret(a.wrapping_abs())
            }
            _ => self.unknown_command(0x14, function),
        }
    }

    pub(super) fn thread_command(&mut self, function: u8) {
        match function {
            // create_thread
            0 => {
                let [l] = self.args();
                self.state.thread = Some((l, true))
            }
            // exit_thread
            1 => self.state.thread = None,
            2 => {
                let [on] = self.args();
                if let Some(t) = &mut self.state.thread {
                    t.1 = on != 0
                }
            }
            _ => self.unknown_command(0x15, function),
        }
    }

    pub(super) fn transition_command(&mut self, function: u8) {
        match function {
            // run
            0 => {
                let [kind, time, click] = self.args();
                let on =
                    matches!(kind, 1..=3 | 5 | 6 | 10..=29) && time > 0 && self.effects() && !self.skipping();
                if on {
                    self.begin_effect(time as u32, kind, click != 0)
                }
                self.flush();
                self.state.block = if on { Block::Effect } else { Block::None };
                self.yielded = true;
            }
            // run_no_wait
            1 => self.flush(),
            _ => self.unknown_command(0x16, function),
        }
    }

    pub(super) fn notice_command(&mut self, function: u8) {
        match function {
            // create_message
            0 => (self.notice_proc, self.notice_new, self.notified) = (self.args::<1>()[0], 0, false),
            // get_message
            1 => {
                // A collected notice stays readable, like in the original.
                let i = (0..8).find(|&i| self.notice_new & 1 << i != 0);
                if let Some(i) = i {
                    self.notice_new &= !(1 << i)
                }
                self.ret(i.map_or(-1, |i| i as i32))
            }
            // get_message_param
            2 => {
                let [i] = self.args();
                let v = self.notices.get(i as usize).copied().unwrap_or(0);
                self.ret(v)
            }
            _ => self.unknown_command(0x17, function),
        }
    }
}
