//! Commands of the list of texts already read.
use super::*;

impl Engine {
    pub(super) fn history_command(&mut self, function: u8) {
        match function {
            // history_init
            0 => {
                self.state.hist = self.args();
                self.state.hist_rect = [0, 0, width() as i32, height() as i32];
                self.history.clear()
            }
            // history_begin
            1 => self.history_begin(),
            // history_end
            2 => self.hist_view = None,
            3 => {
                let v = self.history.len() as i32;
                self.ret(v)
            }
            4 => {
                let [p] = self.args();
                let n = self.history.len();
                if let Some(view) = &mut self.hist_view
                    && p >= 0
                    && p as usize <= n
                {
                    view.pos = p as usize
                }
            }
            // history_get_height
            5 => {
                let v = self.hist_view.as_ref().map_or(0, |v| v.height);
                self.ret(v)
            }
            6 => self.history_input(),
            7 => {
                let v = self.hist_view.as_ref().map_or(0, |v| v.pos) as i32;
                self.ret(v)
            }
            8 => {
                let v = self.hist_view.as_ref().map_or(0, |v| v.top) as i32;
                self.ret(v)
            }
            9 => {
                let v = self.hist_view.as_ref().map_or(0, |v| v.shown) as i32;
                self.ret(v)
            }
            // history_set_rect
            0xa => self.state.hist_rect = self.args(),
            // history_clear
            0xb => self.history.clear(),
            // history_set
            0xc => {
                let [f] = self.args();
                self.state.hist_icon = f
            }
            _ => self.unknown_command(0xe, function),
        }
    }
}
