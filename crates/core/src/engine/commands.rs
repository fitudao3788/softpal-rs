//! The commands of the script, sorted by their category.
use super::*;

mod actions;
mod buttons;
mod choices;
mod content;
mod debugging;
mod effects;
mod history;
mod misc;
mod movies;
mod saves;
mod shortcuts;
mod sound;
mod sprites;
mod system;
mod text;
mod waits;

impl Engine {
    pub(super) fn syscall(&mut self, c: u8, f: u8) {
        if self.trace {
            let (n, s) = self.names.get(&(c, f)).copied().unwrap_or((0, "?"));
            let sp = self.state.vm.sp;
            let mut vm = self.state.vm.clone();
            let a: Vec<String> = (0..n.min(sp))
                .map(|_| {
                    let v = vm.pop();
                    let mut s = if v == NONE {
                        "none".into()
                    } else if (v as u32) > 0xffff {
                        format!("{v:#x}")
                    } else {
                        v.to_string()
                    };
                    if v & STR != 0 && v > 0 {
                        s += &format!("{:?}", sjis(&self.text(v)))
                    } else if (1000..17000).contains(&v) {
                        s += &format!("[{}]", self.name(v))
                    }
                    s
                })
                .collect();
            eprintln!(
                "{:>8} @{:<8} sp{sp} {c:x}:{f:x} {s}({})",
                self.state.now,
                self.state.vm.pc,
                a.join(", ")
            );
        }
        match c {
            2 => self.text_command(f),
            3 => self.sprite_command(f),
            4 => self.music_command(f),
            5 => self.sound_effect_command(f),
            6 => self.choice_command(f),
            7 => self.wait_command(f),
            8 => self.button_command(f),
            9 => self.system_command(f),
            0xa => self.save_command(f),
            0xb => self.movie_command(f),
            0xc => self.shortcut_command(f),
            0xd => self.voice_command(f),
            0xe => self.history_command(f),
            0xf => self.debug_command(f),
            0x10 => self.effect_command(f),
            0x11 => self.action_command(f),
            0x12 => self.content_command(f),
            0x13 => self.raster_command(f),
            0x14 => self.number_command(f),
            0x15 => self.thread_command(f),
            0x16 => self.transition_command(f),
            0x17 => self.notice_command(f),
            _ => self.unknown_command(c, f),
        }
    }

    fn unknown_command(&mut self, c: u8, f: u8) {
        let n = self.names.get(&(c, f)).map_or(0, |n| n.0);
        (0..n).for_each(|_| {
            self.state.vm.pop();
        });
        self.note(c, f);
    }
}
