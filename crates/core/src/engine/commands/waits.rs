//! Commands that make the script wait.
use super::*;

impl Engine {
    pub(super) fn wait_command(&mut self, function: u8) {
        let now = self.state.now;
        match function {
            // wait: -1 waits for a click, without end if clicks do not count.
            0 => {
                let [t, skip] = self.args();
                self.state.block = Block::Time {
                    until: if t == -1 {
                        u64::MAX
                    } else {
                        now + (t as u32).max(1) as u64
                    },
                    skip: skip != 0,
                }
            }
            // wait_click
            1 | 7 => {
                let [t] = self.args();
                if (function, t) == (1, -1) {
                    self.set_waiting(true)
                }
                self.state.block = if t == -1 {
                    Block::Click
                } else {
                    Block::Time {
                        until: now + t.max(1) as u64,
                        skip: true,
                    }
                }
            }
            // wait_sync_begin
            2 => self.state.timers[0] = now,
            // wait_sync
            3 => {
                let [t] = self.args();
                self.state.block = Block::Time {
                    until: self.state.timers[0] + t.max(0) as u64,
                    skip: false,
                }
            }
            // wait_sync_end
            4 => self.state.timers[0] = 0,
            // wait_clear
            6 => self.cancel_waits(),
            5 => self.yielded = true,
            // wait_sync_get_time
            8 => {
                let v = (now - self.state.timers[0]) as i32;
                self.ret(v)
            }
            // wait_time_push
            9 => self.state.timers[1] = self.state.timers[0],
            // wait_time_pop
            0xa => self.state.timers = [self.state.timers[1], 0],
            _ => self.unknown_command(7, function),
        }
    }
}
