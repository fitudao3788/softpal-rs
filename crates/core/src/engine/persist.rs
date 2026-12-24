//! Conversion between the running game and the original's save structures.
use super::*;
use crate::save::{self, Image, SaveFile, get_str, put_str};
use std::time::SystemTime;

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
fn fit(b: &[u8], max: usize) -> &[u8] {
    if b.len() <= max {
        return b;
    }
    let mut n = 0;
    while n < b.len() {
        let w = if matches!(b[n], 0x81..=0x9f | 0xe0..=0xfc) {
            2
        } else {
            1
        };
        if n + w > max {
            break;
        }
        n += w;
    }
    &b[..n]
}
fn sjis_bytes(s: &str) -> Vec<u8> {
    encoding_rs::SHIFT_JIS.encode(s).0.into_owned()
}

/// Page of the novel mode inside the window structure: x, y, w, h, has speaker, bottom, text.
const PAGE_TEXT: usize = 36;
fn capture_page(t: &TextBox, w: &mut save::Window) {
    w.mode = 1;
    for (i, v) in t
        .page_at
        .into_iter()
        .chain([t.named as i32, t.page_at[0], t.used])
        .enumerate()
    {
        put_word(&mut w.body, i * 4, v)
    }
    put_str(&mut w.body[PAGE_TEXT..], fit(&t.page, 2047));
}
fn restore_page(t: &mut TextBox, w: &save::Window) {
    t.novel = true;
    t.page_at = std::array::from_fn(|i| word(&w.body, i * 4));
    (t.named, t.used, t.page) = (
        word(&w.body, 16) != 0,
        word(&w.body, 24),
        get_str(&w.body[PAGE_TEXT..]).to_vec(),
    );
    (t.above, t.body, t.name) = (t.page.len(), vec![], vec![]);
}

/// Sprite numbers of the script to indices of the original's sprite table, and back.
fn table_index(id: i32) -> i32 {
    match id >> 24 & 15 {
        0 => (id & 0xffff) + 16,
        1 => id & 0xffff,
        _ => (id & 0xffff) + 144 + (id >> 20 & 15) * 128,
    }
}
fn table_id(i: i32) -> i32 {
    match i {
        ..16 => 0x100_0000 | i & 0xffff,
        16..144 => i - 16,
        _ => 0x200_0000 | (((i - 144) / 128) << 20) | ((i - 144) % 128),
    }
}

impl Engine {
    fn raw_label(&self, id: i32) -> u32 {
        self.tables.label(id).map_or(0, |l| l - 12)
    }

    pub(super) fn save_path(&self, n: i32) -> PathBuf {
        self.save_dir.join(if n == CONTINUE {
            "continue.dat".into()
        } else {
            format!("save{n:03}.dat")
        })
    }
    fn write(&self, p: &Path, b: &[u8]) -> bool {
        let t = p.with_extension("tmp");
        let r = std::fs::create_dir_all(&self.save_dir)
            .and_then(|()| std::fs::write(&t, b))
            .and_then(|()| std::fs::rename(&t, p));
        if let Err(e) = &r {
            eprintln!("cannot write {}: {e}", p.display())
        }
        r.is_ok()
    }
    pub fn save_system(&mut self) {
        self.system.work.copy_from_slice(self.state.vm.work_mem());
        self.write(&self.save_dir.join("system.dat"), &self.system.to_bytes());
        if !self.extra_access.is_empty() {
            let b = save::write_access(self.extra_access.iter().map(|(n, f)| (&n[..], *f)));
            self.write(&self.save_dir.join("access.dat"), &b);
        }
    }

    pub fn save(&mut self, n: i32) -> bool {
        let Some(mut f) = self.snapshot.clone().filter(|_| (CONTINUE..1000).contains(&n)) else {
            return false;
        };
        put_str(&mut f.text, fit(&self.state.save_text, 511));
        f.thumb = self.thumb.clone().unwrap_or_else(|| self.thumbnail());
        f.size = [self.state.thumb.0, self.state.thumb.1];
        self.write(&self.save_path(n), &f.to_bytes())
    }
    pub(super) fn read_save(&self, n: i32) -> Option<SaveFile> {
        SaveFile::parse(&std::fs::read(self.save_path(n)).ok()?)
    }
    pub(super) fn save_time(&self, n: i32) -> Option<chrono::DateTime<chrono::Local>> {
        Some(std::fs::metadata(self.save_path(n)).ok()?.modified().ok()?.into())
    }
    pub(super) fn is_locked(&self, n: i32) -> bool {
        use std::io::Read;
        let mut b = [0; 4];
        std::fs::File::open(self.save_path(n))
            .and_then(|mut f| f.read_exact(&mut b))
            .is_ok()
            && b != [0; 4]
    }
    /// The lock is the first word of the file; the date shown in the list must not change.
    pub(super) fn set_locked(&self, n: i32, on: i32) {
        use std::io::Write;
        let r = std::fs::OpenOptions::new()
            .write(true)
            .open(self.save_path(n))
            .and_then(|mut f| {
                let t = f.metadata()?.modified()?;
                f.write_all(&on.to_le_bytes())?;
                f.set_modified(t)
            });
        if let Err(e) = r {
            eprintln!("cannot lock save {n}: {e}")
        }
    }
    pub(super) fn delete_save(&mut self, n: i32) -> bool {
        if self.system.config[NEWEST] == n {
            self.system.config[NEWEST] = -1
        }
        std::fs::remove_file(self.save_path(n)).is_ok()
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

    fn image(&mut self, s: &Sprite, merge: bool) -> Image {
        let (w, h, cw, ch) = self.cache.get(&self.assets, &s.src).map_or((0, 0, 0, 0), |f| {
            (f.img.width, f.img.height, f.cell().0, f.cell().1)
        });
        let offset = s.act.alpha + s.anim_off.alpha;
        let alpha =
            |on: bool| ((s.color >> 24) as f32 + if on { offset } else { 0.0 }).clamp(0.0, 255.0) as u32;
        let color = |a: u32| s.color & 0xff_ffff | a << 24;
        let r = s.rect.unwrap_or([
            s.cell.0 * cw,
            s.cell.1 * ch,
            (s.cell.0 + 1) * cw,
            (s.cell.1 + 1) * ch,
        ]);
        let cut = s.rect.is_some() || s.cell != (0, 0);
        let mut i = Image {
            file: s.file as u32,
            ..Default::default()
        };
        i.info = [
            s.visible as u32,
            color(alpha(true)),
            ((s.x + s.ox) as f32).to_bits(),
            ((s.y + s.oy) as f32).to_bits(),
            (s.depth as f32).to_bits(),
            0,
            0,
            w,
            h,
            (r[2] - r[0]) as u32,
            (r[3] - r[1]) as u32,
            r[0] as u32,
            r[1] as u32,
            s.z as u32,
            s.scale.to_bits(),
            (s.rot[0] as f32).to_bits(),
            (s.rot[1] as f32).to_bits(),
            (s.rot[2] as f32).to_bits(),
            s.blend.max(1) as u32,
        ];
        let a = &mut i.attr;
        for (d, v) in a
            .iter_mut()
            .zip([s.x, s.y, s.depth, s.ox, s.oy, 0, s.rot[0], s.rot[1], s.rot[2]])
        {
            *d = v as u32
        }
        if cut {
            a[12] = 1;
            for (d, v) in a[13..17].iter_mut().zip(r) {
                *d = v as u32
            }
        }
        a[17] = s.scale.to_bits();
        a[19] = color(alpha(merge));
        if let Some(r) = &s.rel {
            for (d, v) in a[9..12].iter_mut().zip(r.rot) {
                *d = v as u32
            }
            a[18] = r.scale.to_bits();
            let c = |i: usize| r.color[i] as i16 as u16 as u32;
            (a[20], a[21]) = (c(0) | c(1) << 16, c(2) | c(3) << 16);
        }
        if s.file & STR != 0 {
            put_str(&mut i.name, &sjis_bytes(&s.name))
        }
        i
    }

    /// `back` is the length of the system call to repeat after loading, in words.
    pub(super) fn capture(&mut self, back: usize) -> SaveFile {
        let mut f = SaveFile::default();
        let now = self.state.now;
        f.title = self.state.title;
        put_str(&mut f.text, fit(&self.state.save_text, 511));
        f.reserved = self.state.mosaic as u32;
        f.after = self.state.after.map_or(u32::MAX, |l| self.raw_label(l));
        let vm = &self.state.vm;
        f.pc = (vm.pc - back) as u32 * 4;
        f.globals.copy_from_slice(vm.globals());
        f.pushed = vm.saved.len() as u32;
        for (d, s) in f.arrays.as_chunks_mut::<4096>().0.iter_mut().zip(&vm.saved) {
            d.copy_from_slice(s)
        }
        f.next_string = self.state.next_string as u32;
        for (d, s) in f.strings.chunks_exact_mut(255).zip(&self.state.strings) {
            put_str(d, s)
        }
        f.base_priority = self.state.priority;
        f.sp = vm.sp as u32;
        f.stack.copy_from_slice(vm.stack());
        (f.base, f.arg_top) = (vm.base(), vm.arg_top());
        f.args.copy_from_slice(vm.args());
        f.calls = vm.frames.iter().map(|c| c.pc as u32 * 4).collect();

        for g in 0..4 {
            let src = self.state.groups[g].clone();
            if !src.active {
                continue;
            }
            let d = &mut f.groups[g];
            (d.active, d.se) = (1, src.se.map(|s| if s == NONE { 0 } else { s }));
            for (d, k) in d.linked.iter_mut().zip([0, 2, 1, 3]) {
                *d = self.state.linked[k].filter(|l| l.0 == g).map_or(-1, |l| l.1)
            }
            for (i, b) in &src.buttons {
                let Some(mut s) = self.state.sprites.get(&(BTN_SLOT + g as i32 * 128 + i)).cloned() else {
                    continue;
                };
                // The state shown is set again after loading.
                s.cell = (0, 0);
                let link = [
                    0,
                    self.raw_label(b.click),
                    self.raw_label(b.over),
                    self.raw_label(b.leave),
                ];
                d.buttons.insert(
                    *i as usize,
                    save::Button {
                        link,
                        image: self.image(&s, true),
                    },
                );
            }
        }
        f.select[..4].copy_from_slice(&self.state.select);
        f.select[1..4]
            .iter_mut()
            .for_each(|c| *c |= 0xff00_0000u32 as i32);
        for (d, l) in f.select[4..].iter_mut().zip(self.state.select_proc) {
            *d = if l == 0 { 0 } else { self.raw_label(l) as i32 }
        }
        if let Some((l, on)) = self.state.thread {
            f.thread = [1, on as u32, 0, self.raw_label(l)]
        }
        if let Some(s) = self.state.shake.as_ref().filter(|s| s.dur == -1) {
            f.effects[0] = Some([s.kind, s.amp, s.dur, 0])
        }
        for i in 0..2 {
            f.effects[1 + i] = self.state.weather[i]
                .as_ref()
                .filter(|w| !w.ending())
                .map(Weather::words)
        }
        f.effects[3] = self
            .state
            .raster
            .as_ref()
            .filter(|r| r.1.end.is_none())
            .map(|r| r.0);
        self.capture_player(&mut f.player);

        f.faces = self.state.faces;
        for i in 0..64 {
            let Some(s) = self
                .state
                .sprites
                .get(&i)
                .filter(|s| s.file != 0 && !s.closing)
                .cloned()
            else {
                continue;
            };
            let mut d = save::Sprite {
                image: self.image(&s, s.anim.is_none()),
                user: s.user,
                looped: self.movies.contains_key(&i) as u32 & s.looped as u32,
                ..Default::default()
            };
            // A sprite waiting for the next screen update counts as shown, as in the original.
            if let Some(q) = self.state.queue.iter().rfind(|q| q.0 == i) {
                d.image.info[0] = q.1 as u32
            }
            if s.locked {
                d.flags |= FLAG_LOCKED
            }
            for k in &s.filters {
                d.flags |= 1 << k
            }
            if self.movies.contains_key(&i) {
                d.flags |= FLAG_MOVIE
            }
            if let Some(k) = &s.shake {
                d.flags |= FLAG_SHAKE;
                d.shake = [k.kind, k.amp, k.dur, k.start as i32];
            }
            if let Some(a) = &s.anim {
                d.anim = 1;
                d.graphic[8] = FLAG_ANIM;
                let mut n = [0; 32];
                put_str(&mut n, &sjis_bytes(&a.name));
                for (d, s) in d.graphic[17..25].iter_mut().zip(n.as_chunks::<4>().0) {
                    *d = u32::from_le_bytes(*s)
                }
            }
            d.ops = s.ops;
            if s.ops.iter().any(|o| o[0] != 0) {
                d.flags |= FLAG_MIX
            }
            f.sprites[i as usize] = Some(d);
        }
        self.capture_sound(&mut f);

        f.history_count = self.history.len() as u32;
        for (d, h) in f
            .history
            .chunks_exact_mut(save::HISTORY_ENTRY)
            .zip(self.history.iter().rev())
        {
            put_str(&mut d[..255], fit(&h.name, 254));
            put_str(&mut d[255..510], fit(&h.text, 254));
            put_str(&mut d[510..], h.voice.as_bytes());
        }

        let t = self.state.text.clone();
        if t.ready {
            let w = &mut f.window;
            (w.on, w.visible) = (1, self.state.icon_mode as u32);
            w.rect = [
                t.size,
                t.spacing,
                t.x,
                t.y,
                t.w,
                t.h,
                t.nx,
                t.ny,
                t.btn_group.unwrap_or(-1),
            ];
            for (a, x, y) in [(&mut w.text, t.x, t.y), (&mut w.name, t.nx, t.ny)] {
                (a[0], a[1], a[17], a[19]) = (x as u32, y as u32, 1f32.to_bits(), u32::MAX);
            }
            if t.novel {
                capture_page(&t, w)
            }
            if let Some(s) = self.state.sprites.get(&BASE_SLOT).cloned() {
                f.window.base = Some(self.image(&s, false))
            }
            for i in 0..3 {
                let Some(mut s) = self.state.sprites.get(&(BASE_SLOT + 1 + i as i32)).cloned() else {
                    continue;
                };
                (s.visible, s.cell) = (false, (0, 0));
                f.window.icons[i] = Some((self.image(&s, false), self.state.icon_ms[i] as u32));
            }
        }
        f.action = self.state.action_cur as u32;
        for (d, a) in f.actions.iter_mut().zip(&self.state.actions) {
            if a.mode != 0 {
                *d = Some(Self::capture_action(a, now))
            }
        }
        f
    }

    fn capture_action(a: &Action, now: u64) -> Vec<u8> {
        let mut b = vec![0; save::ACTION_BYTES];
        let lines = a.lines.keys().next_back().map_or(0, |l| l + 1);
        for (at, v) in [
            (0, 1),
            (8, lines),
            (16, now as i32),
            (20, a.loops),
            (24, a.mode as i32),
        ] {
            put_word(&mut b, at, v)
        }
        for (&l, secs) in &a.lines {
            let line = &mut b[FIRST_LINE + l as usize * LINE..][..LINE];
            put_word(line, 0, secs.len().min(32) as i32);
            for (s, d) in secs.iter().take(32).zip((0..32).map(|i| i * SECTION)) {
                if s.kind != 3 {
                    put_word(
                        line,
                        d + 8,
                        if s.kind == 9 {
                            s.target
                        } else {
                            table_index(s.target)
                        },
                    )
                }
                for (i, v) in s.p.iter().enumerate() {
                    put_word(line, d + 12 + i * 4, *v)
                }
                put_word(line, d + 72, s.kind as i32);
                put_word(line, d + 76, s.dur as i32);
            }
        }
        b
    }
    fn restore_action(b: &[u8], now: u64) -> Action {
        let mut a = Action {
            mode: word(b, 24).clamp(1, 3) as u8,
            start: now,
            loops: word(b, 20),
            ..Default::default()
        };
        for l in 0..32 {
            let line = &b[FIRST_LINE + l * LINE..][..LINE];
            let secs: Vec<Section> = (0..word(line, 0).clamp(0, 32) as usize)
                .map(|i| i * SECTION)
                .map(|d| Section {
                    kind: word(line, d + 72) as u8,
                    target: if word(line, d + 72) == 9 {
                        word(line, d + 8)
                    } else {
                        table_id(word(line, d + 8))
                    },
                    p: std::array::from_fn(|i| word(line, d + 12 + i * 4)),
                    dur: word(line, d + 76).max(1) as u32,
                })
                .collect();
            if !secs.is_empty() {
                a.lines.insert(l as i32, secs);
            }
        }
        a
    }

    fn capture_sound(&self, f: &mut SaveFile) {
        let get = |b, c| self.state.sounds.get(&(b, c));
        let name = |id: i32, n: &str, d: &mut [u32]| {
            if id & STR != 0 {
                let mut b = [0; 32];
                put_str(&mut b, &sjis_bytes(n.trim_end_matches(".OGG")));
                for (d, s) in d.iter_mut().zip(b.as_chunks::<4>().0) {
                    *d = u32::from_le_bytes(*s)
                }
            }
        };
        for (i, d) in f.bgm.iter_mut().enumerate() {
            let Some(p) = get(Bus::Bgm, i as i32) else {
                continue;
            };
            (d[0], d[1], d[2], d[3]) = (
                HANDLE,
                p.file as u32,
                (p.flags & !PAUSED | if p.paused { PAUSED } else { 0 }) as u32,
                p.volume as u32,
            );
            name(p.file, &p.name, &mut d[8..16]);
            d[16] = p.flags as u32 & 16;
            for (d, v) in d[17..20].iter_mut().zip(p.args) {
                *d = v as u32
            }
        }
        f.se_wait = self.state.se_pan as u32;
        for (i, d) in f.se.iter_mut().enumerate() {
            let i = i as i32;
            if let Some((file, n, kind)) = self.state.loaded.get(&i) {
                (d[0], d[1], d[3]) = (SE_HANDLE, *file as u32, *kind as u32);
                name(*file, n, &mut d[8..16]);
            }
            if let Some(p) = get(Bus::Se, i) {
                (d[0], d[1], d[2], d[3], d[7]) = (
                    SE_HANDLE,
                    p.file as u32,
                    p.flags as u32,
                    p.args[0] as u32,
                    p.pan as u32,
                );
                name(p.file, &p.name, &mut d[8..16]);
            }
        }
        for (d, (i, column, n)) in f.pan.iter_mut().zip(&self.state.pan) {
            (d.0, d.1) = (
                if *column || n.is_empty() {
                    *i
                } else {
                    table_index(*i)
                },
                *column as i32,
            );
            put_str(&mut d.2, n.as_bytes());
        }
        for (i, d) in f.bgv.iter_mut().enumerate() {
            d[12] = 1;
            let i = i as i32;
            if let Some(p) = get(Bus::Bgv, i) {
                (d[0], d[1], d[2], d[13]) = (HANDLE, p.file as u32, p.flags as u32, p.paused as u32)
            }
            if let Some(n) = self.state.bgv_auto.get(&i) {
                d[14] = 1;
                let mut b = [0; 16];
                put_str(&mut b, n.as_bytes());
                for (d, s) in d[15..19].iter_mut().zip(b.as_chunks::<4>().0) {
                    *d = u32::from_le_bytes(*s)
                }
            }
        }
    }

    // ---- file to state --------------------------------------------------------------------
    pub fn load(&mut self, n: i32) -> bool {
        let f = if n == PREVIOUS {
            self.previous.take()
        } else {
            self.read_save(n)
        };
        let Some(f) = f else { return false };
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
            || self.state.vm.frames.iter().any(|f| f.kind != FrameKind::Call)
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

    fn restore_image(&mut self, i: &Image) -> Option<Sprite> {
        let file = i.file as i32;
        let name = if file & STR != 0 {
            sjis(&i.name).to_uppercase()
        } else {
            self.name(file)
        };
        let src = match self.graphics.get(&name) {
            Some(g) => Self::source_of(&g.image),
            None => Self::source_of(&name),
        }?;
        let src = match src {
            Source::Solid(.., c) if i.info[7] != 0 && i.info[8] != 0 => {
                Source::Solid(i.info[7].min(2048), i.info[8].min(2048), c)
            }
            s => s,
        };
        self.info(&src)?;
        let a = &i.attr;
        let v = |n: usize| a[n] as i32;
        let mut s = Sprite::new(src, file, i.info[13] as i32);
        s.name = name;
        (s.visible, s.x, s.y, s.depth, s.ox, s.oy) = (i.info[0] != 0, v(0), v(1), v(2), v(3), v(4));
        s.rot = [v(6), v(7), v(8)];
        if a[12] != 0 {
            s.rect = Some([v(13), v(14), v(15), v(16)])
        }
        s.scale = f32::from_bits(a[17]);
        if !s.scale.is_finite() {
            s.scale = 1.0
        }
        s.color = a[19];
        s.blend = i.info[18] as i32;
        Some(s)
    }

    /// Takes down everything on the screen and all sounds. Settings, tables and the layout of lists stay.
    pub(super) fn reset(&mut self) {
        for bus in [Bus::Bgm, Bus::Se, Bus::Voice, Bus::Bgv] {
            self.stop(bus, -1, 0)
        }
        let playing: Vec<i32> = self.movies.keys().copied().collect();
        playing.into_iter().for_each(|k| self.close_movie(k));
        self.hist_view = None;
        self.history.clear();
        if self.ext.entry.take().is_some() {
            self.events.push(Event::TextInput(None))
        }
        (self.notice_proc, self.notices, self.notice_new, self.notified) = (0, [0; 8], 0, false);
        let old = std::mem::replace(&mut self.state, Self::blank(Vm::new(&self.tables)));
        let s = &mut self.state;
        s.vm = old.vm;
        s.vm.clear();
        (s.now, s.files, s.sys_btn, s.shots, s.strings, s.next_string) = (
            old.now,
            old.files,
            old.sys_btn,
            old.shots,
            old.strings,
            old.next_string,
        );
        (
            s.font_size,
            s.font_type,
            s.font_effect,
            s.save_type,
            s.save_effect,
        ) = (
            old.font_size,
            old.font_type,
            old.font_effect,
            old.save_type,
            old.save_effect,
        );
        (s.thumb_file, s.bgv_off, s.pan, s.copies, s.title, s.save_text) = (
            old.thumb_file,
            old.bgv_off,
            old.pan,
            old.copies,
            old.title,
            old.save_text,
        );
        (
            s.hist,
            s.hist_rect,
            s.hist_icon,
            s.save_font,
            s.thumb,
            s.save_rect,
        ) = (
            old.hist,
            old.hist_rect,
            old.hist_icon,
            old.save_font,
            old.thumb,
            old.save_rect,
        );
        (s.text.fg, s.text.edge, s.mosaic) = (old.text.fg, old.text.edge, old.mosaic);
    }

    fn restore(&mut self, f: &SaveFile) {
        for bus in [Bus::Bgm, Bus::Se, Bus::Voice, Bus::Bgv] {
            self.stop(bus, -1, 0)
        }
        let playing: Vec<i32> = self.movies.keys().copied().collect();
        playing.into_iter().for_each(|k| self.close_movie(k));
        self.hist_view = None;
        self.thumb = None;
        self.fx = None;
        let now = self.state.now;
        // What the file does not cover keeps its current value: settings, shortcuts, layout of lists.
        let old = std::mem::replace(&mut self.state, Self::blank(Vm::new(&self.tables)));
        let s = &mut self.state;
        (s.vm, s.now, s.files, s.sys_btn, s.shots, s.font_size) =
            (old.vm, now, old.files, old.sys_btn, old.shots, old.font_size);
        (s.font_type, s.font_effect, s.save_type, s.save_effect) =
            (old.font_type, old.font_effect, old.save_type, old.save_effect);
        (s.thumb_file, s.bgv_off) = (old.thumb_file, old.bgv_off);
        (
            s.hist,
            s.hist_rect,
            s.hist_icon,
            s.save_font,
            s.thumb,
            s.save_rect,
        ) = (
            old.hist,
            old.hist_rect,
            old.hist_icon,
            old.save_font,
            old.thumb,
            old.save_rect,
        );
        (s.text.fg, s.text.edge, s.no_save, s.mosaic) =
            (old.text.fg, old.text.edge, old.no_save, f.reserved as i32);
        s.title = f.title;
        s.save_text = get_str(&f.text).to_vec();
        s.after = (f.after != u32::MAX).then(|| self.tables.label_id(f.after));

        let vm = &mut s.vm;
        vm.restore(&f.globals, &f.stack, &f.args, f.base, f.arg_top);
        (vm.pc, vm.sp) = (f.pc as usize / 4, f.sp as usize);
        vm.saved = (0..f.pushed.min(32) as usize)
            .map(|i| {
                f.arrays
                    .get(i * 4096..(i + 1) * 4096)
                    .map_or_else(|| vec![0; 4096], <[i32]>::to_vec)
            })
            .collect();
        vm.frames = f
            .calls
            .iter()
            .map(|c| crate::vm::Frame {
                pc: *c as usize / 4,
                kind: FrameKind::Call,
                block: Block::None,
            })
            .collect();
        s.next_string = f.next_string as usize % 8;
        for (d, b) in s.strings.iter_mut().zip(f.strings.chunks_exact(255)) {
            *d = get_str(b).to_vec()
        }
        s.priority = f.base_priority;

        for (g, d) in f.groups.iter().enumerate().filter(|g| g.1.active != 0) {
            let mut gr = Group {
                active: true,
                se: d.se.map(|s| if s == 0 { NONE } else { s }),
                pushed: -1,
                onmouse: -1,
                offmouse: -1,
                ..Default::default()
            };
            for (l, k) in d.linked.iter().zip([0, 2, 1, 3]) {
                if *l >= 0 {
                    self.state.linked[k] = Some((g, *l))
                }
            }
            for (&i, b) in &d.buttons {
                let Some(mut s) = self.restore_image(&b.image) else {
                    continue;
                };
                // Buttons are cut by their state, a stored cell is only the last one shown.
                if s.rect.is_some_and(|r| {
                    Some((r[2] - r[0], r[3] - r[1])) == self.cache.peek(&s.src).map(|f| f.cell())
                }) {
                    s.rect = None
                }
                let l = |n: usize| self.tables.label_id(b.link[n]);
                gr.buttons.insert(
                    i as i32,
                    Button {
                        click: l(1),
                        over: l(2),
                        leave: l(3),
                        enabled: true,
                        toggle: 0,
                        flags: 1,
                        look: 0,
                    },
                );
                self.state.sprites.insert(BTN_SLOT + g as i32 * 128 + i as i32, s);
            }
            self.state.groups[g] = gr;
        }
        self.state.select.copy_from_slice(&f.select[..4]);
        self.state.select_proc = std::array::from_fn(|i| {
            if f.select[4 + i] == 0 {
                0
            } else {
                self.tables.label_id(f.select[4 + i] as u32)
            }
        });
        if f.thread[0] != 0 {
            self.state.thread = Some((self.tables.label_id(f.thread[3]), f.thread[1] != 0))
        }
        self.state.shake = f.effects[0].map(|a| Shake {
            kind: a[0],
            amp: a[1],
            start: now,
            dur: a[2],
        });
        for i in 0..2 {
            self.state.weather[i] = f.effects[1 + i].map(|a| Weather::from_words(i, a, now))
        }
        self.state.raster = f.effects[3].map(|a| {
            (
                a,
                Wave {
                    x: a[1],
                    y: a[2],
                    period: a[3].max(1) as u32,
                    start: now,
                    end: None,
                },
            )
        });
        self.restore_player(&f.player);

        self.state.faces = f.faces;
        for (i, d) in f.sprites.iter().enumerate() {
            let (Some(d), i) = (d, i as i32) else { continue };
            if d.flags & FLAG_MOVIE != 0 {
                let id = d.image.file as i32;
                let n = if id & STR != 0 {
                    sjis(&d.image.name).to_uppercase()
                } else {
                    self.name(id)
                };
                if !self.open_movie(i, &n, d.looped != 0) {
                    continue;
                }
                let mut s = Sprite::new(Source::Movie(i), id, d.image.info[13] as i32);
                (s.x, s.y, s.depth, s.color, s.visible, s.name, s.looped) = (
                    d.image.attr[0] as i32,
                    d.image.attr[1] as i32,
                    d.image.attr[2] as i32,
                    d.image.attr[19],
                    d.image.info[0] != 0,
                    n,
                    d.looped != 0,
                );
                // The pictures have their own size, so what stretches and blends them has to come back too.
                let scale = f32::from_bits(d.image.attr[17]);
                if scale.is_finite() && scale > 0.0 {
                    s.scale = scale
                }
                s.rot = std::array::from_fn(|k| d.image.attr[6 + k] as i32);
                s.blend = d.image.info[18] as i32;
                self.state.sprites.insert(i, s);
                continue;
            }
            let Some(mut s) = self.restore_image(&d.image) else {
                continue;
            };
            s.user = d.user;
            s.locked = d.flags & FLAG_LOCKED != 0;
            s.filters = (1..13).filter(|k| d.flags & 1 << k != 0).collect();
            if d.flags & FLAG_SHAKE != 0 && d.shake[2] == -1 {
                s.shake = Some(Shake {
                    kind: d.shake[0],
                    amp: d.shake[1],
                    start: now,
                    dur: -1,
                })
            }
            let named: Vec<u8> = d.graphic[17..25].iter().flat_map(|w| w.to_le_bytes()).collect();
            let anim = if d.graphic[8] & FLAG_ANIM != 0 && d.anim != 0 {
                Some(sjis(&named).to_uppercase())
            } else {
                self.graphics.get(&s.name).and_then(|g| g.anim.clone())
            };
            s.anim = anim.and_then(|n| {
                Some(Anim::new(
                    n.clone(),
                    self.assets.get(&format!("{n}.ANI"))?.to_vec(),
                    now,
                ))
            });
            self.state.sprites.insert(i, s);
        }
        for (i, d) in f.sprites.iter().enumerate() {
            let Some(d) = d.as_ref().filter(|d| d.flags & FLAG_MIX != 0) else {
                continue;
            };
            for (slot, o) in d.ops.iter().enumerate().filter(|o| o.1[0] != 0) {
                if o[0] & CHILD != 0 {
                    let Some(a) = f
                        .sprites
                        .get(o[1] as usize)
                        .and_then(Option::as_ref)
                        .map(|c| &c.image.attr)
                    else {
                        continue;
                    };
                    let half = |w: u32, hi: bool| (if hi { w >> 16 } else { w }) as u16 as i16 as i32;
                    let rel = Relation {
                        parent: i as i32,
                        scale: f32::from_bits(a[18]),
                        rot: [a[9] as i32, a[10] as i32, a[11] as i32],
                        color: [
                            half(a[20], false),
                            half(a[20], true),
                            half(a[21], false),
                            half(a[21], true),
                        ],
                    };
                    if let Some(c) = self.state.sprites.get_mut(&o[1]) {
                        c.rel = Some(rel)
                    }
                }
                if o[0] & !CHILD != 0 {
                    self.mix(i as i32, *o)
                }
                if let Some(s) = self.state.sprites.get_mut(&(i as i32)) {
                    s.ops[slot] = *o
                }
            }
        }
        self.restore_sound(f);

        self.history = f
            .history
            .chunks_exact(save::HISTORY_ENTRY)
            .take(f.history_count.min(save::HISTORY_LEN as u32) as usize)
            .map(|e| History {
                name: get_str(&e[..255]).to_vec(),
                text: get_str(&e[255..510]).to_vec(),
                voice: sjis(&e[510..]),
            })
            .rev()
            .collect();

        let w = &f.window;
        if w.on != 0 {
            let r = &w.rect;
            let t = &mut self.state.text;
            (t.ready, t.size, t.spacing, t.x, t.y, t.w, t.h, t.nx, t.ny) =
                (true, r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7]);
            t.btn_group = (0..16).contains(&r[8]).then_some(r[8]);
            self.state.icon_mode = w.visible as i32;
            // The newest history entry is what the window was showing.
            if let Some(h) = self.history.back() {
                (t.name, t.body, t.voice) = (h.name.clone(), h.text.clone(), h.voice.clone());
                self.state.text.length = self.text_length(&self.state.text.body);
            }
            if w.mode == 1 {
                restore_page(&mut self.state.text, w)
            }
            if let Some(b) = &w.base {
                let mut b = b.clone();
                let [file, alpha] = [self.system.config[WINDOW_FILE], self.system.config[WINDOW_ALPHA]];
                if file != -1 {
                    b.file = file as u32
                }
                if let Some(mut s) = self.restore_image(&b) {
                    if alpha != -1 {
                        s.color = s.color & 0xff_ffff | (alpha.clamp(0, 255) as u32) << 24
                    }
                    s.visible = false;
                    self.state.sprites.insert(BASE_SLOT, s);
                }
            }
            for (i, d) in w.icons.iter().enumerate() {
                let Some((d, ms)) = d else { continue };
                self.state.icon_ms[i] = *ms as i32;
                if let Some(mut s) = self.restore_image(d) {
                    (s.visible, s.rect) = (false, None);
                    self.state.sprites.insert(BASE_SLOT + 1 + i as i32, s);
                }
            }
            if let Some(g) = self.state.text.btn_group {
                for (_, s) in self
                    .state
                    .sprites
                    .range_mut(BTN_SLOT + g * 128..BTN_SLOT + (g + 1) * 128)
                {
                    s.visible = false
                }
            }
        }
        self.state.action_cur = f.action as usize % 8;
        for (d, a) in self.state.actions.iter_mut().zip(&f.actions) {
            if let Some(b) = a {
                *d = Self::restore_action(b, now)
            }
        }
    }

    fn restore_sound(&mut self, f: &SaveFile) {
        let name = |e: &Self, id: u32, w: &[u32]| {
            if id as i32 & STR != 0 {
                sjis(&w.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>()).to_uppercase()
            } else {
                e.name(id as i32)
            }
        };
        for (i, d) in f.bgm.iter().enumerate().filter(|d| d.1[1] != 0) {
            let n = name(self, d[1], &d[8..16]);
            let flags = d[2] as i32 & !PAUSED;
            self.play(
                Bus::Bgm,
                i as i32,
                &n,
                Playing {
                    file: d[1] as i32,
                    flags,
                    volume: d[3] as i32,
                    args: [d[17] as i32, d[18] as i32, d[19] as i32],
                    ..Default::default()
                },
                2000,
            );
            if d[2] as i32 & PAUSED != 0 {
                self.pause(Bus::Bgm, i as i32, true, 0)
            }
        }
        self.state.se_pan = f.se_wait as i32;
        for (i, d) in f.se.iter().enumerate().filter(|d| d.1[1] != 0) {
            let n = name(self, d[1], &d[8..16]);
            if d[2] & 1 != 0 {
                self.play(
                    Bus::Se,
                    i as i32,
                    &n,
                    Playing {
                        file: d[1] as i32,
                        flags: d[2] as i32,
                        args: [d[3] as i32, 0, 0],
                        pan: if d[2] & 32 != 0 { d[7] as i32 } else { 0 },
                        ..Default::default()
                    },
                    2000,
                );
            }
            self.state.loaded.insert(i as i32, (d[1] as i32, n, d[3] as i32));
        }
        self.state.pan = f
            .pan
            .iter()
            .map(|p| {
                (
                    if p.1 != 0 || p.2[0] == 0 {
                        p.0
                    } else {
                        table_id(p.0)
                    },
                    p.1 != 0,
                    sjis(&p.2).to_uppercase(),
                )
            })
            .collect();
        for (i, d) in f.bgv.iter().enumerate() {
            let i = i as i32;
            if d[14] != 0 {
                let b: Vec<u8> = d[15..19].iter().flat_map(|w| w.to_le_bytes()).collect();
                self.state.bgv_auto.insert(i, sjis(&b).to_uppercase());
            }
            if d[1] != 0 && d[2] & 1 != 0 {
                let n = self.name(d[1] as i32);
                self.play(
                    Bus::Bgv,
                    i,
                    &n,
                    Playing {
                        file: d[1] as i32,
                        flags: d[2] as i32,
                        ..Default::default()
                    },
                    2000,
                );
                if d[13] != 0 {
                    self.pause(Bus::Bgv, i, true, 0)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
                    p: [1, -2, 3, -4, i, 0, 0, 0, 0, i],
                    dur: 9,
                })
                .collect(),
        );
        let b = Engine::restore_action(&Engine::capture_action(&a, 77), 5);
        assert_eq!((b.mode, b.loops, b.start, b.lines.len()), (3, 4, 5, 1));
        let s = &b.lines[&31][31];
        assert_eq!(
            (s.kind, s.target, s.p, s.dur),
            (14, 31, [1, -2, 3, -4, 31, 0, 0, 0, 0, 31], 9)
        );
    }
    #[test]
    fn text_is_cut_between_characters() {
        assert_eq!(fit(b"\x82\xa0\x82\xa2", 3), b"\x82\xa0");
        assert_eq!(fit(b"ab", 3), b"ab");
    }
}
