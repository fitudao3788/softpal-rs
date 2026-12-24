//! Commands for debugging the script.
use super::*;

impl Engine {
    pub(super) fn debug_command(&mut self, function: u8) {
        match function {
            0 => {
                let [t] = self.args();
                if self.debug {
                    let s = sjis(&self.text(t));
                    self.report(s)
                }
            }
            1 => {
                let [t] = self.args();
                let s = sjis(&self.text(t));
                self.report(s.clone());
                self.events.push(Event::Message(s))
            }
            2 => {
                let [t, _] = self.args();
                if self.debug {
                    let message = if t == NONE {
                        String::new()
                    } else {
                        sjis(&self.expand(&self.text(t)))
                    };
                    self.events.push(Event::Title(message))
                }
            }
            3 => self.system.read.fill(0xff),
            4 => {
                let [fmt, rest @ ..] = self.args::<8>();
                if self.debug {
                    let t = self.format(fmt, &rest);
                    self.report(sjis(&t))
                }
            }
            5 => {
                let [v] = self.args();
                self.ext.debug_window = v
            }
            6 => {
                let v = self.ext.debug_window;
                self.ret(v)
            }
            7 => {
                let v = self.state.vm.arg_top();
                self.ret(v)
            }
            _ => self.unknown_command(0xf, function),
        }
    }
}
