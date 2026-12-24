//! Conversion between the running game and the original's save structures.
use super::*;
use crate::save::{self, Image, SaveFile, get_str, put_str};
use std::time::SystemTime;

mod capture;
mod restore;

/// Slots handled specially by the save functions.
const CONTINUE: i32 = -1;

/// The state right before the previous choice, kept in memory only.
pub(super) const PREVIOUS: i32 = 1000;

/// Marks a slot of the original's sound table; the value itself is not used when loading.
const HANDLE: u32 = 0x2000_0000;

const SE_HANDLE: u32 = 0x4000_0000;

const PAUSED: i32 = 0x1000_0000;

/// Mix operation: the source is a child sprite that follows this one.
pub(super) const CHILD: i32 = 0x1000_0000;

const FLAG_MIX: u32 = 0x4_0000;

const FLAG_SHAKE: u32 = 0x20_0000;

const FLAG_MOVIE: u32 = 0x40_0000;

const FLAG_LOCKED: u32 = 0x100_0000;

/// GRAPHIC.DAT record flag: has an animation.
const FLAG_ANIM: u32 = 0x4000;

const FIRST_LINE: usize = 28 + 384;

const LINE: usize = 2312;

const SECTION: usize = 72;

fn put_word(b: &mut [u8], at: usize, v: i32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes())
}

fn word(b: &[u8], at: usize) -> i32 {
    u32_at(b, at).unwrap_or(0) as i32
}

/// Cuts at a character boundary so that a truncated field stays valid Shift_JIS.
fn fit(text: &[u8], max: usize) -> &[u8] {
    if text.len() <= max {
        return text;
    }
    let mut n = 0;
    while n < text.len() {
        let w = if matches!(text[n], 0x81..=0x9f | 0xe0..=0xfc) {
            2
        } else {
            1
        };
        if n + w > max {
            break;
        }
        n += w;
    }
    &text[..n]
}

fn sjis_bytes(s: &str) -> Vec<u8> {
    encoding_rs::SHIFT_JIS.encode(s).0.into_owned()
}

/// Page of the novel mode inside the window structure: x, y, w, h, has speaker, bottom, text.
const PAGE_TEXT: usize = 36;

impl Engine {
    pub(super) fn save_path(&self, slot: i32) -> PathBuf {
        self.save_dir.join(if slot == CONTINUE {
            "continue.dat".into()
        } else {
            format!("save{slot:03}.dat")
        })
    }

    fn write(&self, target: &Path, bytes: &[u8]) -> bool {
        let path = target.with_extension("tmp");
        let written = std::fs::create_dir_all(&self.save_dir)
            .and_then(|()| std::fs::write(&path, bytes))
            .and_then(|()| std::fs::rename(&path, target));
        if let Err(error) = &written {
            eprintln!("cannot write {}: {error}", target.display())
        }
        written.is_ok()
    }

    pub fn save_system(&mut self) {
        self.system.work.copy_from_slice(self.state.vm.work_mem());
        self.write(&self.save_dir.join("system.dat"), &self.system.to_bytes());
        if !self.extra_access.is_empty() {
            let b = save::write_access(self.extra_access.iter().map(|(n, f)| (&n[..], *f)));
            self.write(&self.save_dir.join("access.dat"), &b);
        }
    }

    pub fn save(&mut self, slot: i32) -> bool {
        let Some(mut f) = self.snapshot.clone().filter(|_| (CONTINUE..1000).contains(&slot)) else {
            return false;
        };
        put_str(&mut f.text, fit(&self.state.save_text, 511));
        f.thumb = self.thumb.clone().unwrap_or_else(|| self.thumbnail());
        f.size = [self.state.thumb.0, self.state.thumb.1];
        self.write(&self.save_path(slot), &f.to_bytes())
    }

    pub(super) fn read_save(&self, slot: i32) -> Option<SaveFile> {
        SaveFile::parse(&std::fs::read(self.save_path(slot)).ok()?)
    }

    pub(super) fn save_time(&self, slot: i32) -> Option<chrono::DateTime<chrono::Local>> {
        Some(
            std::fs::metadata(self.save_path(slot))
                .ok()?
                .modified()
                .ok()?
                .into(),
        )
    }

    pub(super) fn is_locked(&self, slot: i32) -> bool {
        use std::io::Read;
        let mut b = [0; 4];
        std::fs::File::open(self.save_path(slot))
            .and_then(|mut f| f.read_exact(&mut b))
            .is_ok()
            && b != [0; 4]
    }

    /// The lock is the first word of the file; the date shown in the list must not change.
    pub(super) fn set_locked(&self, slot: i32, on: i32) {
        use std::io::Write;
        let written = std::fs::OpenOptions::new()
            .write(true)
            .open(self.save_path(slot))
            .and_then(|mut f| {
                let t = f.metadata()?.modified()?;
                f.write_all(&on.to_le_bytes())?;
                f.set_modified(t)
            });
        if let Err(e) = written {
            eprintln!("cannot lock save {slot}: {e}")
        }
    }

    pub(super) fn delete_save(&mut self, slot: i32) -> bool {
        if self.system.config[NEWEST] == slot {
            self.system.config[NEWEST] = -1
        }
        std::fs::remove_file(self.save_path(slot)).is_ok()
    }

    /// Exchanges two slots; a missing one simply moves.
    pub(super) fn swap_saves(&mut self, a: i32, b: i32) -> bool {
        let (pa, pb, tmp) = (
            self.save_path(a),
            self.save_path(b),
            self.save_dir.join("save_tmp.dat"),
        );
        let newest = &mut self.system.config[NEWEST];
        if *newest == a {
            *newest = b
        } else if *newest == b {
            *newest = a
        }
        let had = pb.exists();
        if had && std::fs::rename(&pb, &tmp).is_err() {
            return false;
        }
        let ok = !pa.exists() || std::fs::rename(&pa, &pb).is_ok();
        ok && (!had || std::fs::rename(&tmp, &pa).is_ok())
    }

    pub(super) fn copy_save(&mut self, from: i32, to: i32) -> bool {
        let (a, b) = (self.save_path(from), self.save_path(to));
        let time = std::fs::metadata(&a)
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::now());
        let ok = std::fs::read(&a).is_ok_and(|d| self.write(&b, &d));
        if ok && let Ok(f) = std::fs::OpenOptions::new().write(true).open(&b) {
            let _ = f.set_modified(time);
        }
        ok
    }

    // ---- state to file --------------------------------------------------------------------
    /// Remembers the state so that loading re-executes the current instruction.
    pub(super) fn checkpoint(&mut self) {
        if self.state.no_save || self.fast() || self.state.vm.frames.iter().any(|f| f.kind != FrameKind::Call)
        {
            return;
        }
        self.snapshot = Some(self.capture(3));
    }

    // ---- file to state --------------------------------------------------------------------
    pub fn load(&mut self, slot: i32) -> bool {
        let save = if slot == PREVIOUS {
            self.previous.take()
        } else {
            self.read_save(slot)
        };
        let Some(f) = save else { return false };
        self.restore(&f);
        self.previous = None;
        self.checkpoint_at(0);
        self.resume();
        true
    }

    /// A jump to the next choice is over. The original saves this place and loads it again, so that the
    /// script sets up its window and shortcuts. False where nothing can be saved.
    pub(super) fn end_scene_skip(&mut self, back: usize) -> bool {
        if self.state.scene_skip.take().is_none()
            || self.state.no_save
            || self
                .state
                .vm
                .frames
                .iter()
                .any(|frame| frame.kind != FrameKind::Call)
        {
            return false;
        }
        let f = self.capture(back);
        self.restore(&f);
        self.snapshot = Some(f);
        self.resume();
        true
    }

    fn resume(&mut self) {
        if let Some(pc) = self.state.after.and_then(|l| self.tables.label(l)) {
            // It runs before anything is drawn, to cover the scene first.
            self.state.vm.call(pc as usize / 4, FrameKind::Call, Block::None);
        } else {
            self.yielded = true
        }
        (self.skip, self.auto) = (false, false);
        // The picture changes at once, but buttons react a moment later.
        self.state.locked = self.state.now + 100;
    }

    pub(super) fn checkpoint_at(&mut self, back: usize) {
        if !self.state.no_save {
            self.snapshot = Some(self.capture(back))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{capture::table_index, restore::table_id, *};
    #[test]
    fn sprite_numbers() {
        for id in [0, 5, 127, 0x100_0000, 0x100_0004, 0x200_0000, 0x230_007f] {
            assert_eq!(table_id(table_index(id)), id)
        }
    }
    #[test]
    fn actions_survive() {
        let mut a = Action {
            mode: 3,
            loops: 4,
            ..Default::default()
        };
        a.lines.insert(
            31,
            (0..32)
                .map(|i| Section {
                    kind: 14,
                    target: i,
                    params: [1, -2, 3, -4, i, 0, 0, 0, 0, i],
                    dur: 9,
                })
                .collect(),
        );
        let b = Engine::restore_action(&Engine::capture_action(&a, 77), 5);
        assert_eq!((b.mode, b.loops, b.start, b.lines.len()), (3, 4, 5, 1));
        let s = &b.lines[&31][31];
        assert_eq!(
            (s.kind, s.target, s.params, s.dur),
            (14, 31, [1, -2, 3, -4, 31, 0, 0, 0, 0, 31], 9)
        );
    }
    #[test]
    fn text_is_cut_between_characters() {
        assert_eq!(fit(b"\x82\xa0\x82\xa2", 3), b"\x82\xa0");
        assert_eq!(fit(b"ab", 3), b"ab");
    }
}
