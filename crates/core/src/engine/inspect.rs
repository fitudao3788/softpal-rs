//! Views of the running game for debugging.
use super::*;

/// Titles of the pages of [`Engine::inspect`].
pub const PAGES: &[&str] = &[
    "状態",
    "スプライト",
    "ボタン",
    "音",
    "ユーザーメモリ (type 1)",
    "システムメモリ (type 2)",
    "一時メモリ (type 5)",
    "履歴",
    "出力",
];

fn memory(values: impl Iterator<Item = (usize, i32)>) -> Vec<String> {
    let v: Vec<String> = values
        .filter(|m| m.1 != 0)
        .map(|(i, v)| format!("{i:>5} = {v}"))
        .collect();
    v.chunks(5)
        .map(|c| c.iter().map(|s| format!("{s:<22}")).collect())
        .collect()
}

impl Engine {
    pub fn inspect(&self, page: usize) -> Vec<String> {
        let state = &self.state;
        match page {
            0 => {
                let sys = &self.system;
                let mut lines = vec![
                    format!("time {} ms   screen {}x{}", state.now, width(), height()),
                    format!(
                        "pc {} (0x{:x})   block {:?}",
                        state.vm.pc,
                        state.vm.pc * 4,
                        state.block
                    ),
                    format!(
                        "skip {} auto {} scene skip {:?} hidden saves {}",
                        self.skip, self.auto, state.scene_skip, state.no_save
                    ),
                    format!("text {:?}", sjis(&state.text.body)),
                    format!(
                        "name {:?} voice {:?} novel mode {}",
                        sjis(&state.text.name),
                        state.text.voice,
                        state.text.novel
                    ),
                    format!(
                        "font {} effect {} size {}",
                        state.font_type, state.font_effect, state.font_size
                    ),
                    format!("volumes {:?} audible {:?}", sys.volumes, sys.audible),
                    format!(
                        "title {:?}",
                        if state.title > 0 {
                            sjis(&self.text(state.title))
                        } else {
                            String::new()
                        }
                    ),
                    format!(
                        "actions {:?} (current {})",
                        state.actions.iter().map(|a| a.mode).collect::<Vec<_>>(),
                        state.action_cur
                    ),
                    format!(
                        "timers {:?} thread {:?} shortcuts {}",
                        state.timers,
                        state.thread,
                        state.sys_btn.len()
                    ),
                    format!("stack {:?}", &state.vm.stack()[..state.vm.sp.min(16)]),
                ];
                lines.extend(
                    state
                        .vm
                        .frames
                        .iter()
                        .rev()
                        .take(16)
                        .map(|f| format!("  called from {} {:?} {:?}", f.pc, f.kind, f.block)),
                );
                lines.extend(self.unimplemented.iter().map(|((c, f), n)| {
                    format!("unknown command {c:x}:{f:x} {} x{n}", self.syscall_name(*c, *f))
                }));
                lines
            }
            1 => self.sprite_list(),
            2 => self.button_list(),
            3 => {
                let mut v: Vec<String> = state
                    .sounds
                    .iter()
                    .map(|((b, c), playing)| {
                        format!(
                            "{b:?} {c}: {} volume {} pan {} {}{}{}",
                            playing.name,
                            playing.volume,
                            playing.pan,
                            if playing.looped { "looped " } else { "" },
                            if playing.paused { "paused " } else { "" },
                            if !playing.looped && playing.until <= state.now {
                                "ended"
                            } else {
                                ""
                            }
                        )
                    })
                    .collect();
                v.sort();
                v.extend(self.movies.keys().map(|k| format!("movie {k}")));
                v
            }
            4 => memory(state.vm.globals().iter().copied().enumerate()),
            5 => memory(state.vm.work_mem().iter().copied().enumerate()),
            6 => memory((0..4096).map(|i| (i as usize, state.vm.array_get(i)))),
            7 => self
                .history
                .iter()
                .rev()
                .map(|h| format!("{} {} {}", sjis(&h.name), sjis(&h.text), h.voice))
                .collect(),
            _ => self.log.iter().cloned().collect(),
        }
    }
    /// Changes a word of the user (1), system (2) or temporary (5) memory.
    pub fn poke(&mut self, region: i32, i: i32, v: i32) -> bool {
        match region {
            1 if (0..1024).contains(&i) => self.state.vm.globals_mut()[i as usize] = v,
            2 if (0..512).contains(&i) => self.state.vm.work_mem_mut()[i as usize] = v,
            5 if (0..4096).contains(&i) => self.state.vm.array_set(i, v),
            _ => return false,
        }
        true
    }
    /// Draws a page over the picture. Returns the number of lines.
    pub fn draw_inspect(&mut self, out: &mut Frame, page: usize, top: usize) -> usize {
        let lines = self.inspect(page);
        out.layers.push(Layer::Dim(2));
        let Some(f) = self
            .assets
            .font(0)
            .or_else(|| self.assets.font(crate::font::BUNDLED))
        else {
            return lines.len();
        };
        let (size, step) = (16, 20);
        let head = format!(
            "[{}/{}] {}   {} 行",
            page + 1,
            PAGES.len(),
            PAGES.get(page).unwrap_or(&""),
            lines.len()
        );
        let rows = (height() as i32 / step - 2).max(1) as usize;
        for (i, l) in std::iter::once(&head)
            .chain(lines.iter().skip(top).take(rows))
            .enumerate()
        {
            // "<" would start a tag.
            let l = encoding_rs::SHIFT_JIS
                .encode(&l.replace('<', "＜"))
                .0
                .into_owned();
            let (mut g, ..) = crate::font::label(&f, &l, size);
            g.retain(|p| p.x < width() as f32);
            out.text(
                &mut self.cache,
                &f,
                None,
                &g,
                (8, 6 + i as i32 * step),
                Ink::plain(if i == 0 { 0xffff_ff80 } else { 0xffff_ffff }),
                255,
                None,
            );
        }
        lines.len()
    }
}
