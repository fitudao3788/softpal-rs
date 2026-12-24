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
    pub(super) fn run_command(&mut self, category: u8, function: u8) {
        if self.trace {
            let (n, s) = self.names.get(&(category, function)).copied().unwrap_or((0, "?"));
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
                "{:>8} @{:<8} sp{sp} {category:x}:{function:x} {s}({})",
                self.state.now,
                self.state.vm.pc,
                a.join(", ")
            );
        }
        match category {
            2 => self.text_command(function),
            3 => self.sprite_command(function),
            4 => self.music_command(function),
            5 => self.sound_effect_command(function),
            6 => self.choice_command(function),
            7 => self.wait_command(function),
            8 => self.button_command(function),
            9 => self.system_command(function),
            0xa => self.save_command(function),
            0xb => self.movie_command(function),
            0xc => self.shortcut_command(function),
            0xd => self.voice_command(function),
            0xe => self.history_command(function),
            0xf => self.debug_command(function),
            0x10 => self.effect_command(function),
            0x11 => self.action_command(function),
            0x12 => self.content_command(function),
            0x13 => self.raster_command(function),
            0x14 => self.number_command(function),
            0x15 => self.thread_command(function),
            0x16 => self.transition_command(function),
            0x17 => self.notice_command(function),
            _ => self.unknown_command(category, function),
        }
    }

    fn unknown_command(&mut self, category: u8, function: u8) {
        let n = self.names.get(&(category, function)).map_or(0, |n| n.0);
        (0..n).for_each(|_| {
            self.state.vm.pop();
        });
        self.note(category, function);
    }
}
