//! Save files of the original runtime: `saveNNN.dat`, `system.dat` and `access.dat`.
//!
//! Every file is a plain little-endian sequence of the runtime's own structures. One `walk` per
//! structure drives both directions, so reading and writing cannot drift apart.
use std::collections::BTreeMap;

/// Either copies values out of a buffer or appends them to one.
pub enum Io<'a> {
    Read { data: &'a [u8], pos: usize, ok: bool },
    Write(Vec<u8>),
}
impl Io<'_> {
    fn bytes(&mut self, b: &mut [u8]) {
        match self {
            Io::Read { data, pos, ok } => match data.get(*pos..*pos + b.len()) {
                Some(s) => {
                    b.copy_from_slice(s);
                    *pos += b.len()
                }
                None => *ok = false,
            },
            Io::Write(v) => v.extend_from_slice(b),
        }
    }
    fn word<T: Word>(&mut self, v: &mut T) {
        let mut b = v.pack();
        self.bytes(&mut b);
        *v = T::unpack(b);
    }
    fn words<T: Word>(&mut self, v: &mut [T]) {
        v.iter_mut().for_each(|v| self.word(v))
    }
    /// A word that announces whether (and with which value) an optional block follows.
    fn tag(&mut self, present: u32) -> u32 {
        let mut v = present;
        self.word(&mut v);
        if self.failed() { 0 } else { v }
    }
    fn failed(&self) -> bool {
        matches!(self, Io::Read { ok: false, .. })
    }
}
pub trait Word: Copy {
    fn pack(self) -> [u8; 4];
    fn unpack(b: [u8; 4]) -> Self;
}
impl Word for u32 {
    fn pack(self) -> [u8; 4] {
        self.to_le_bytes()
    }
    fn unpack(b: [u8; 4]) -> Self {
        Self::from_le_bytes(b)
    }
}
impl Word for i32 {
    fn pack(self) -> [u8; 4] {
        self.to_le_bytes()
    }
    fn unpack(b: [u8; 4]) -> Self {
        Self::from_le_bytes(b)
    }
}

/// NUL terminated copy into a fixed field.
pub fn put_str(d: &mut [u8], s: &[u8]) {
    d.fill(0);
    let n = s.len().min(d.len() - 1);
    d[..n].copy_from_slice(&s[..n]);
}
pub fn get_str(b: &[u8]) -> &[u8] {
    &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]
}

/// Name table ids with this bit refer to a string buffer; the name itself is stored alongside.
const BY_NAME: u32 = 0x1000_0000;

/// Renderer attributes followed by the runtime's own sprite attributes.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub file: u32,
    /// visible, colour, x, y, z (floats), centre x/y, width, height, cell width/height, cell x/y,
    /// priority, scale (float), rotation (3 floats), render mode.
    pub info: [u32; 19],
    /// x, y, z, offset (3), rotation (3), extra rotation (3), has rect, rect (4), scale (float),
    /// extra scale (float), colour, alpha offset (i16 pair), 2 reserved.
    pub attr: [u32; 23],
    pub name: [u8; 32],
}
impl Default for Image {
    fn default() -> Self {
        Self {
            file: 0,
            info: [0; 19],
            attr: [0; 23],
            name: [0; 32],
        }
    }
}
impl Image {
    fn body(&mut self, io: &mut Io) {
        io.words(&mut self.info);
        io.words(&mut self.attr)
    }
    fn name(&mut self, io: &mut Io) {
        if self.file & BY_NAME != 0 {
            io.bytes(&mut self.name)
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Button {
    /// Runtime pointer (meaningless in a file), then the click, enter and leave handlers.
    pub link: [u32; 4],
    pub image: Image,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub active: u32,
    pub se: [i32; 2],
    /// Buttons that mirror skip, auto, voice replay and voice present.
    pub linked: [i32; 4],
    pub buttons: BTreeMap<usize, Button>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Sprite {
    pub image: Image,
    /// GRAPHIC.DAT record: words 8 = flags, 17..=24 = animation name.
    pub graphic: [u32; 33],
    pub anim: u32,
    pub flags: u32,
    pub user: i32,
    /// kind, amplitude, duration, start
    pub shake: [i32; 4],
    pub looped: u32,
    /// operation, source, dx, dy, sx, sy, w, h
    pub ops: [[i32; 8]; 8],
}
impl Default for Sprite {
    fn default() -> Self {
        Self {
            image: Image::default(),
            graphic: [0; 33],
            anim: 0,
            flags: 0,
            user: 0,
            shake: [0; 4],
            looped: 0,
            ops: [[0; 8]; 8],
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub on: u32,
    pub mode: u32,
    pub visible: u32,
    /// font size, spacing, x, y, width, height, name x, name y, button group
    pub rect: [i32; 9],
    pub body: Vec<u8>,
    pub text: [u32; 23],
    pub name: [u32; 23],
    pub page: [u32; 23],
    pub base: Option<Image>,
    pub icons: [Option<(Image, u32)>; 3],
}
impl Default for Window {
    fn default() -> Self {
        Self {
            on: 0,
            mode: 0,
            visible: 0,
            rect: [0; 9],
            body: vec![0; 2084],
            text: [0; 23],
            name: [0; 23],
            page: [0; 23],
            base: None,
            icons: [None, None, None],
        }
    }
}

pub const HISTORY_ENTRY: usize = 542;
pub const HISTORY_LEN: usize = 128;
/// Bytes of one action table: 7 header words, 32 line cursors, 32 lines of 32 sections.
pub const ACTION_BYTES: usize = 74396;

/// `saveNNN.dat`
#[derive(Clone, PartialEq)]
pub struct SaveFile {
    pub locked: u32,
    pub title: i32,
    pub text: [u8; 512],
    pub reserved: u32,
    /// Byte position in SCRIPT.SRC that is executed next.
    pub pc: u32,
    /// Label (relative to the first instruction) called after loading, or `u32::MAX`.
    pub after: u32,
    pub size: [u32; 2],
    pub has_thumb: u32,
    pub thumb: Vec<u8>,
    pub globals: Vec<i32>,
    pub pushed: u32,
    /// The runtime only keeps the first two of its 32 array backups.
    pub arrays: Vec<i32>,
    pub next_string: u32,
    /// 8 buffers of 255 bytes.
    pub strings: Vec<u8>,
    pub priority: i32,
    pub base_priority: i32,
    pub sp: u32,
    pub stack: [i32; 64],
    pub base: i32,
    pub arg_top: i32,
    pub args: Vec<i32>,
    pub player: [u8; 40],
    pub groups: [Group; 4],
    /// image, 3 colours, then the enter, leave and window-less handlers of choices
    pub select: [i32; 7],
    /// exists, running, reserved, label
    pub thread: [u32; 4],
    /// Screen effects 0x10:1, :3, :4 and :5 with their arguments.
    pub effects: [Option<[i32; 4]>; 4],
    pub procs: Vec<(u32, [u32; 2], [i32; 3])>,
    pub faces: [[i32; 4]; 8],
    pub sprites: Vec<Option<Sprite>>,
    pub bgm: [[u32; 23]; 2],
    pub se_wait: u32,
    pub se_groups: [u8; 112],
    pub se: [[u32; 16]; 16],
    /// sprite table index or column, by column, name prefix
    pub pan: [(i32, i32, [u8; 16]); 16],
    pub bgv: [[u32; 19]; 8],
    pub history_count: u32,
    /// Newest first: name (255), text (255), voice (32).
    pub history: Vec<u8>,
    pub window: Window,
    pub action: u32,
    pub action_flags: [u32; 8],
    pub actions: [Option<Vec<u8>>; 8],
    /// Return addresses, oldest first.
    pub calls: Vec<u32>,
}
impl Default for SaveFile {
    fn default() -> Self {
        Self {
            locked: 0,
            title: 0,
            text: [0; 512],
            reserved: 0,
            pc: 0,
            after: u32::MAX,
            size: [0; 2],
            has_thumb: 1,
            thumb: vec![],
            globals: vec![0; 1024],
            pushed: 0,
            arrays: vec![0; 8192],
            next_string: 0,
            strings: vec![0; 2040],
            priority: 0,
            base_priority: 0,
            sp: 0,
            stack: [0; 64],
            base: 0,
            arg_top: 0,
            args: vec![0; 512],
            player: [0; 40],
            groups: Default::default(),
            select: [0; 7],
            thread: [0; 4],
            effects: [None; 4],
            procs: vec![],
            faces: [[-1; 4]; 8],
            sprites: vec![None; 64],
            bgm: [[0; 23]; 2],
            se_wait: 0,
            se_groups: [0; 112],
            se: [[0; 16]; 16],
            pan: [(0, 0, [0; 16]); 16],
            bgv: [[0; 19]; 8],
            history_count: 0,
            history: vec![0; HISTORY_ENTRY * HISTORY_LEN],
            window: Window::default(),
            action: 0,
            action_flags: [0; 8],
            actions: Default::default(),
            calls: vec![],
        }
    }
}

const EFFECT_BITS: [u32; 4] = [1, 4, 8, 16];

impl SaveFile {
    /// Offset of the text shown in the save list.
    pub const TEXT_AT: usize = 8;

    fn walk(&mut self, io: &mut Io) {
        io.word(&mut self.locked);
        io.word(&mut self.title);
        io.bytes(&mut self.text);
        io.word(&mut self.reserved);
        io.word(&mut self.pc);
        io.word(&mut self.after);
        io.words(&mut self.size);
        let n = io.tag(self.thumb.len() as u32) as usize;
        io.word(&mut self.has_thumb);
        if n > 1 << 26 {
            if let Io::Read { ok, .. } = io {
                *ok = false
            }
            return;
        }
        self.thumb.resize(n, 0);
        io.bytes(&mut self.thumb);
        io.words(&mut self.globals);
        io.word(&mut self.pushed);
        io.words(&mut self.arrays);
        io.word(&mut self.next_string);
        io.bytes(&mut self.strings);
        io.word(&mut self.priority);
        io.word(&mut self.base_priority);
        io.word(&mut self.sp);
        io.words(&mut self.stack);
        io.word(&mut self.base);
        io.word(&mut self.arg_top);
        io.words(&mut self.args);
        io.bytes(&mut self.player);
        for g in &mut self.groups {
            g.walk(io)
        }
        io.words(&mut self.select);
        io.words(&mut self.thread);
        let mask = io.tag(
            self.effects
                .iter()
                .zip(EFFECT_BITS)
                .filter(|e| e.0.is_some())
                .fold(0, |m, e| m | e.1),
        );
        for (e, bit) in self.effects.iter_mut().zip(EFFECT_BITS) {
            if mask & bit != 0 {
                io.words(e.get_or_insert_default())
            }
        }
        self.walk_procs(io);
        self.faces.iter_mut().for_each(|f| io.words(f));
        for s in &mut self.sprites {
            walk_sprite(s, io)
        }
        self.bgm.iter_mut().for_each(|b| io.words(b));
        io.word(&mut self.se_wait);
        io.bytes(&mut self.se_groups);
        self.se.iter_mut().for_each(|b| io.words(b));
        for (n, by_column, name) in &mut self.pan {
            io.word(n);
            io.word(by_column);
            io.bytes(name)
        }
        self.bgv.iter_mut().for_each(|b| io.words(b));
        io.word(&mut self.history_count);
        io.bytes(&mut self.history);
        self.window.walk(io);
        io.word(&mut self.action);
        io.words(&mut self.action_flags);
        for a in &mut self.actions {
            if io.tag(a.is_some() as u32) != 0 {
                io.bytes(a.get_or_insert_with(|| vec![0; ACTION_BYTES]))
            }
        }
        let n = io.tag(self.calls.len() as u32) as usize;
        if n > 0x10000 {
            if let Io::Read { ok, .. } = io {
                *ok = false
            }
            return;
        }
        self.calls.resize(n, 0);
        io.words(&mut self.calls);
    }
    fn walk_procs(&mut self, io: &mut Io) {
        let mut i = 0;
        loop {
            if self.procs.len() == i {
                self.procs.push((u32::MAX, [0; 2], [0; 3]))
            }
            let p = &mut self.procs[i];
            p.0 = io.tag(p.0);
            if p.0 == 1 {
                io.words(&mut p.1);
                if p.1[1] == 0 {
                    io.words(&mut p.2)
                }
            }
            let end = p.0 == u32::MAX || io.failed();
            if end {
                self.procs.truncate(i);
                return;
            }
            i += 1;
        }
    }
    pub fn parse(data: &[u8]) -> Option<Self> {
        let mut io = Io::Read {
            data,
            pos: 0,
            ok: true,
        };
        let mut s = Self::default();
        s.walk(&mut io);
        matches!(io, Io::Read { ok: true, pos, .. } if pos == data.len() && s.sp <= 64).then_some(s)
    }
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut io = Io::Write(Vec::with_capacity(170_000));
        self.clone().walk(&mut io);
        let Io::Write(v) = io else { unreachable!() };
        v
    }
}
impl Group {
    fn walk(&mut self, io: &mut Io) {
        self.active = io.tag(self.active);
        if self.active == 0 {
            return;
        }
        io.words(&mut self.se);
        io.words(&mut self.linked);
        for i in 0..128 {
            let f = io.tag(self.buttons.get(&i).map_or(0, |b| b.image.file));
            if f == 0 {
                continue;
            }
            let button = self.buttons.entry(i).or_default();
            button.image.file = f;
            io.words(&mut button.link);
            button.image.body(io);
            button.image.name(io);
        }
    }
}
fn walk_sprite(s: &mut Option<Sprite>, io: &mut Io) {
    let f = io.tag(s.as_ref().map_or(0, |s| s.image.file));
    if f == 0 {
        return;
    }
    let sprite = s.get_or_insert_default();
    sprite.image.file = f;
    sprite.image.body(io);
    io.words(&mut sprite.graphic);
    io.word(&mut sprite.anim);
    io.word(&mut sprite.flags);
    io.word(&mut sprite.user);
    io.words(&mut sprite.shake);
    io.word(&mut sprite.looped);
    sprite.ops.iter_mut().for_each(|o| io.words(o));
    sprite.image.name(io);
}
impl Window {
    fn walk(&mut self, io: &mut Io) {
        self.on = io.tag(self.on);
        if self.on == 0 {
            return;
        }
        io.word(&mut self.mode);
        io.word(&mut self.visible);
        io.words(&mut self.rect);
        io.bytes(&mut self.body);
        io.words(&mut self.text);
        io.words(&mut self.name);
        if self.mode == 1 {
            io.words(&mut self.page)
        }
        let f = io.tag(self.base.as_ref().map_or(0, |b| b.file));
        if f != 0 {
            let b = self.base.get_or_insert_default();
            b.file = f;
            b.body(io);
        }
        for i in &mut self.icons {
            let f = io.tag(i.as_ref().map_or(0, |i| i.0.file));
            if f == 0 {
                continue;
            }
            let i = i.get_or_insert_default();
            i.0.file = f;
            i.0.body(io);
            io.word(&mut i.1);
        }
    }
}

/// `system.dat`: settings, volumes and progress shared by all slots.
#[derive(Clone, PartialEq)]
pub struct SystemFile {
    /// Script id, -, full screen, skip unread, effects, -, newest save, auto speed, text speed,
    /// pointer hide time (ms), window image and window opacity chosen by the player.
    pub config: [i32; 204],
    /// Master, BGM, BGV, voice, 3 x SE volumes (1/100 %), the same 7 as "not muted" switches.
    pub volumes: [i32; 7],
    pub audible: [i32; 7],
    /// BGM level while a voice plays: enabled, percent, audible.
    pub duck: [i32; 3],
    pub voice_cut: i32,
    pub voice_keep: i32,
    /// Per character: registered, enabled, volume, file name prefix. The last one is the default.
    pub voices: [(i32, i32, i32, [u8; 16]); 33],
    pub autopan: i32,
    /// Largest pan in 1/100 dB.
    pub pan_range: i32,
    /// Memory region 2 of the script.
    pub work: Vec<i32>,
    /// One bit per text.
    pub read: Vec<u8>,
    /// Two bits per file: seen, new.
    pub access: Vec<u8>,
}
impl SystemFile {
    const MAGIC: u16 = 0x000f;
    pub fn new(script: i32, texts: usize, files: usize) -> Self {
        let mut config = [0; 204];
        config[..12].copy_from_slice(&[script, 0, 0, 0, 1, 1, -1, 50, 50, 0, -1, -1]);
        Self {
            config,
            volumes: [10000; 7],
            audible: [1; 7],
            duck: [0, 100, 1],
            voice_cut: 0,
            voice_keep: 0,
            voices: [(0, 0, 0, [0; 16]); 33],
            autopan: 0,
            pan_range: 0,
            work: vec![0; 512],
            read: vec![0; texts / 8 + 1],
            access: vec![0; files / 4 + 1],
        }
    }
    fn walk(&mut self, io: &mut Io) {
        let mut m = Self::MAGIC.to_le_bytes();
        io.bytes(&mut m);
        if m != Self::MAGIC.to_le_bytes()
            && let Io::Read { ok, .. } = io
        {
            *ok = false
        }
        io.words(&mut self.config);
        io.words(&mut self.volumes);
        io.words(&mut self.audible);
        io.words(&mut self.duck);
        io.word(&mut self.voice_cut);
        io.word(&mut self.voice_keep);
        for (a, b, c, n) in &mut self.voices {
            io.word(a);
            io.word(b);
            io.word(c);
            io.bytes(n)
        }
        io.word(&mut self.autopan);
        io.word(&mut self.pan_range);
        io.words(&mut self.work);
        for v in [&mut self.read, &mut self.access] {
            let n = io.tag(v.len() as u32) as usize;
            if n != v.len() {
                if let Io::Read { ok, .. } = io {
                    *ok = false
                }
                return;
            }
            io.bytes(v);
        }
    }
    /// Fails if the file belongs to another script or table size.
    pub fn parse(data: &[u8], script: i32, texts: usize, files: usize) -> Option<Self> {
        let mut io = Io::Read {
            data,
            pos: 0,
            ok: true,
        };
        let mut s = Self::new(script, texts, files);
        s.walk(&mut io);
        matches!(io, Io::Read { ok: true, .. } if s.config[0] == script).then_some(s)
    }
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut io = Io::Write(Vec::with_capacity(16_000));
        self.clone().walk(&mut io);
        let Io::Write(v) = io else { unreachable!() };
        v
    }
}

/// `access.dat`: flags of files that are missing from FILE.DAT, scrambled like the script tables.
pub fn parse_access(data: &[u8]) -> Vec<(String, u8)> {
    let mut v = data.to_vec();
    crate::crypt::unscramble(&mut v);
    v.chunks_exact(33)
        .map(|e| (crate::tables::sjis(&e[..32]), e[32]))
        .collect()
}
pub fn write_access<'a>(entries: impl Iterator<Item = (&'a str, u8)>) -> Vec<u8> {
    let mut bytes = vec![];
    for (n, f) in entries {
        let mut e = [0; 33];
        put_str(&mut e[..32], &encoding_rs::SHIFT_JIS.encode(n).0);
        e[32] = f;
        bytes.extend(e);
    }
    crate::crypt::scramble(&mut bytes);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> SaveFile {
        let mut s = SaveFile {
            pc: 453600,
            after: 195008,
            size: [2, 1],
            thumb: vec![1, 2, 3, 255, 5, 6, 7, 255],
            calls: vec![760, 9],
            ..Default::default()
        };
        let named = Image {
            file: BY_NAME | 3,
            name: *b"ABC\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
            ..Default::default()
        };
        s.groups[1] = Group {
            active: 1,
            buttons: [(
                5,
                Button {
                    link: [0, 1, 2, 3],
                    image: named.clone(),
                },
            )]
            .into(),
            ..Default::default()
        };
        s.sprites[63] = Some(Sprite {
            image: named,
            flags: 0x100,
            ..Default::default()
        });
        s.sprites[0] = Some(Sprite {
            image: Image {
                file: 9,
                ..Default::default()
            },
            ..Default::default()
        });
        s.effects[2] = Some([1, 2, 3, 4]);
        s.procs = vec![(1, [2, 0], [7, 8, 9]), (1, [3, 1], [0; 3]), (0, [0; 2], [0; 3])];
        s.window = Window {
            on: 1,
            mode: 1,
            icons: [
                None,
                Some((
                    Image {
                        file: 4,
                        ..Default::default()
                    },
                    100,
                )),
                None,
            ],
            ..Default::default()
        };
        s.actions[7] = Some(vec![3; ACTION_BYTES]);
        s
    }
    #[test]
    fn round_trip() {
        let s = sample();
        let b = s.to_bytes();
        assert!(SaveFile::parse(&b).is_some_and(|p| p == s));
    }
    #[test]
    fn damaged_files_are_rejected() {
        let b = sample().to_bytes();
        for n in [0, 3, 519, 540, 9000, b.len() - 1] {
            assert!(SaveFile::parse(&b[..n]).is_none())
        }
        assert!(SaveFile::parse(&[0xff; 200_000]).is_none());
        assert!(SaveFile::parse(&[&b[..], &[0]].concat()).is_none());
    }
    #[test]
    fn system_round_trip() {
        let mut s = SystemFile::new(77, 54841, 16994);
        assert_eq!((s.read.len(), s.access.len()), (6856, 4249)); // sizes the original writes for this title
        s.work[3] = 4;
        let b = s.to_bytes();
        assert_eq!(b.len(), 14987);
        assert!(SystemFile::parse(&b, 77, 54841, 16994).is_some_and(|p| p == s));
        assert!(SystemFile::parse(&b, 78, 54841, 16994).is_none());
    }
    #[test]
    fn access_round_trip() {
        let b = write_access([("VO98", 3u8), ("FONT_EX", 1)].into_iter());
        assert_eq!(
            parse_access(&b),
            [("VO98".to_string(), 3), ("FONT_EX".to_string(), 1)]
        );
    }
    /// Files written by the original executable must survive byte for byte.
    #[test]
    #[ignore = "needs SOFTPAL_SAVES, a directory of original files"]
    fn original_files() {
        let dir = std::env::var("SOFTPAL_SAVES").unwrap();
        let mut n = 0;
        for f in std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()) {
            let b = std::fs::read(&f).unwrap();
            let name = f.file_name().unwrap().to_string_lossy().into_owned();
            let out = if name.starts_with("save") && name.ends_with(".dat") {
                SaveFile::parse(&b).unwrap_or_else(|| panic!("{name}")).to_bytes()
            } else if name == "system.dat" {
                SystemFile::parse(&b, i32::from_le_bytes(b[2..6].try_into().unwrap()), 54841, 16994)
                    .unwrap()
                    .to_bytes()
            } else if name == "access.dat" {
                let v = parse_access(&b);
                write_access(v.iter().map(|e| (&e.0[..], e.1)))
            } else {
                continue;
            };
            assert!(out == b, "{name} differs");
            n += 1;
        }
        println!("{n} files identical");
        assert!(n > 0);
    }
}
