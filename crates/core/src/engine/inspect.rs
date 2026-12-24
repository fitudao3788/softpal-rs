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

fn memory(v: impl Iterator<Item = (usize, i32)>) -> Vec<String> {
    let v: Vec<String> = v
        .filter(|m| m.1 != 0)
        .map(|(i, v)| format!("{i:>5} = {v}"))
        .collect();
    v.chunks(5)
        .map(|c| c.iter().map(|s| format!("{s:<22}")).collect())
        .collect()
}

impl Engine {
    pub fn inspect(&self, page: usize) -> Vec<String> {
        let s = &self.state;
        match page {
            0 => {
                let sys = &self.system;
                let mut v = vec![
                    format!("time {} ms   screen {}x{}", s.now, width(), height()),
                    format!("pc {} (0x{:x})   block {:?}", s.vm.pc, s.vm.pc * 4, s.block),
                    format!(
                        "skip {} auto {} scene skip {:?} hidden saves {}",
                        self.skip, self.auto, s.scene_skip, s.no_save
                    ),
                    format!("text {:?}", sjis(&s.text.body)),
                    format!(
                        "name {:?} voice {:?} novel mode {}",
                        sjis(&s.text.name),
                        s.text.voice,
                        s.text.novel
                    ),
                    format!(
                        "font {} effect {} size {}",
                        s.font_type, s.font_effect, s.font_size
                    ),
                    format!("volumes {:?} audible {:?}", sys.volumes, sys.audible),
                    format!(
                        "title {:?}",
                        if s.title > 0 {
                            sjis(&self.text(s.title))
                        } else {
                            String::new()
                        }
                    ),
                    format!(
                        "actions {:?} (current {})",
                        s.actions.iter().map(|a| a.mode).collect::<Vec<_>>(),
                        s.action_cur
                    ),
                    format!(
                        "timers {:?} thread {:?} shortcuts {}",
                        s.timers,
                        s.thread,
                        s.sys_btn.len()
                    ),
                    format!("stack {:?}", &s.vm.stack()[..s.vm.sp.min(16)]),
                ];
                v.extend(
                    s.vm.frames
                        .iter()
                        .rev()
                        .take(16)
                        .map(|f| format!("  called from {} {:?} {:?}", f.pc, f.kind, f.block)),
                );
                v.extend(self.unimplemented.iter().map(|((c, f), n)| {
                    format!("unknown command {c:x}:{f:x} {} x{n}", self.syscall_name(*c, *f))
                }));
                v
            }
            1 => self.sprite_list(),
            2 => self.button_list(),
            3 => {
                let mut v: Vec<String> = s
                    .sounds
                    .iter()
                    .map(|((b, c), p)| {
                        format!(
                            "{b:?} {c}: {} volume {} pan {} {}{}{}",
                            p.name,
                            p.volume,
                            p.pan,
                            if p.looped { "looped " } else { "" },
                            if p.paused { "paused " } else { "" },
                            if !p.looped && p.until <= s.now {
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
            4 => memory(s.vm.globals().iter().copied().enumerate()),
            5 => memory(s.vm.work_mem().iter().copied().enumerate()),
            6 => memory((0..4096).map(|i| (i as usize, s.vm.array_get(i)))),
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
