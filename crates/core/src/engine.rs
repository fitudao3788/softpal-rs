//! Game runtime: executes the script, owns the scene and emits audio/system events.
use crate::save::{SaveFile, SystemFile};
use crate::{
    anim::{Anim, Offset, ease},
    font::{Flow, layout},
    movie::{Movie, MovieInput},
    pac::{Assets, u32_at},
    render::{self, Cache, Frame, Ink, Layer, Pixels, Reveal, Shared},
    scene::*,
    syscalls::SYSCALLS,
    tables::{Tables, sjis},
    vm::{FrameKind, Step, Vm},
};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{Arc, OnceLock},
};

mod extra;
mod inspect;
mod persist;
mod weather;

use extra::Extra;
pub use inspect::PAGES;
use weather::Weather;

use std::path::{Path, PathBuf};

pub const NONE: i32 = 0x0fff_ffff;
const STR: i32 = 0x1000_0000;
const BASE_SLOT: i32 = 1000;
const BTN_SLOT: i32 = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Bus {
    Bgm,
    Se,
    Voice,
    Bgv,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// `region`: first and last sample of the loop. `pan`: 1/100 dB, negative is left.
    Play {
        bus: Bus,
        ch: i32,
        name: String,
        looped: bool,
        fade: u32,
        volume: f32,
        pan: i32,
        region: Option<(u32, u32)>,
    },
    Stop {
        bus: Bus,
        ch: i32,
        fade: u32,
    },
    Pause {
        bus: Bus,
        ch: i32,
        paused: bool,
        fade: u32,
    },
    Pan {
        bus: Bus,
        ch: i32,
        pan: i32,
    },
    /// Linear gain of one channel.
    Gain {
        bus: Bus,
        ch: i32,
        gain: f32,
    },
    /// Linear gain 0..=1 for a whole bus.
    Volume {
        bus: Bus,
        gain: f32,
    },
    /// Sound track of a movie that just started.
    MovieAudio(MovieInput, bool),
    MovieStop,
    MoviePause(bool),
    Fullscreen(bool),
    /// Shows a web page.
    Open(String),
    /// Inner size of the window.
    Resize(u32, u32),
    /// Addition to the window title.
    Title(String),
    Message(String),
    /// Pointer image from the archives and its hot spot.
    Cursor(Option<String>, i32, i32),
    /// Moves the pointer.
    Pointer(i32, i32),
    /// Text can be typed in this rectangle (x, y, w, h).
    TextInput(Option<[i32; 4]>),
    Quit,
}

/// Edge-triggered input for one tick, mouse in screen coordinates.
#[derive(Clone, Debug, Default)]
pub struct Input {
    pub mouse: (i32, i32),
    pub click: bool,
    pub mouse_down: bool,
    pub released: bool,
    pub right: bool,
    pub wheel: i32,
    pub ctrl: bool,
    /// Key bits as used by the original (see `keys`).
    pub keys: u32,
    /// The same bits for keys that are down.
    pub held: u32,
    /// Characters entered, `\u{8}` for backspace.
    pub typed: String,
}
pub mod keys {
    pub const ESC: u32 = 1;
    pub const SPACE: u32 = 1 << 1;
    pub const ENTER: u32 = 1 << 2;
    pub const CTRL: u32 = 1 << 3;
    pub const SHIFT: u32 = 1 << 4;
    pub const ALT: u32 = 1 << 5;
    pub const TAB: u32 = 1 << 6;
    pub const UP: u32 = 1 << 7;
    pub const DOWN: u32 = 1 << 8;
    pub const LEFT: u32 = 1 << 9;
    pub const RIGHT: u32 = 1 << 10;
    /// F1; F2..=F12 follow.
    pub const F1: u32 = 1 << 11;
    pub const LEFT_BUTTON: u32 = 1 << 23;
    pub const RIGHT_BUTTON: u32 = 1 << 24;
    pub const MIDDLE_BUTTON: u32 = 1 << 25;
    pub const Y: u32 = 1 << 26;
    pub const N: u32 = 1 << 27;
}

#[derive(Clone, Default, Debug, PartialEq)]
pub enum Block {
    #[default]
    None,
    Time {
        until: u64,
        skip: bool,
    },
    /// Text is being revealed / waiting for the reader.
    Text {
        stop: bool,
    },
    Click,
    Select,
    Effect,
    Action(usize),
    /// Every action that is not endless.
    Actions,
    Sound(Bus, i32),
    /// A movie sprite.
    Sprite(i32),
    Movie,
}

#[derive(Clone, Default)]
struct TextBox {
    /// The script has defined the window.
    ready: bool,
    size: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    nx: i32,
    ny: i32,
    spacing: i32,
    fg: u32,
    edge: u32,
    name: Vec<u8>,
    body: Vec<u8>,
    voice: String,
    visible: bool,
    start: u64,
    done_at: Option<u64>,
    /// The text is complete and waits for the reader, and whether the waiting icon is shown.
    waiting: bool,
    icon: bool,
    /// Display time in ms, and the length of the text in pixels plus the soft edge.
    dur: u32,
    length: i32,
    btn_group: Option<i32>,
    /// This text had been read before.
    seen: bool,
    /// Colours of this speaker.
    tint: Option<(u32, u32)>,
    /// Novel mode: paragraphs share the page x, y, w, h.
    novel: bool,
    page_at: [i32; 4],
    page: Vec<u8>,
    /// Bytes of `page` above the current paragraph, whether that had a speaker, and its bottom.
    above: usize,
    named: bool,
    used: i32,
}

impl TextBox {
    /// Length in characters.
    fn units(&self) -> u64 {
        (self.length / self.size.max(1)).max(0) as u64
    }
}

#[derive(Clone)]
struct Button {
    click: i32,
    over: i32,
    leave: i32,
    enabled: bool,
    toggle: i32,
    /// 1: reacts to a press, 2: also while the mouse button stays down.
    flags: i32,
    /// 0: idle, 1: pointed at, 2: pressed.
    look: i32,
}

#[derive(Clone, Default)]
struct Group {
    active: bool,
    se: [i32; 2],
    buttons: BTreeMap<i32, Button>,
    hover: Option<i32>,
    entered: Option<i32>,
    pushed: i32,
    onmouse: i32,
    offmouse: i32,
    lock_until: Option<u64>,
    /// The mouse button is up, which ends dragging.
    released: bool,
    /// Pressed button and the end of its sound, once that has started.
    down: Option<(i32, Option<u64>)>,
}

#[derive(Clone)]
struct Choice {
    text: i32,
    label: i32,
    x: i32,
    y: i32,
    flags: i32,
    cell: i32,
}

#[derive(Clone)]
struct Section {
    kind: u8,
    target: i32,
    p: [i32; 10],
    dur: u32,
}
#[derive(Clone, Default)]
struct Action {
    mode: u8,
    start: u64,
    lines: BTreeMap<i32, Vec<Section>>,
    done: Vec<(i32, usize)>,
    loops: i32,
}

/// A sound with its original arguments; `args` are loop points (music) or the category (effects).
#[derive(Clone)]
struct Playing {
    name: String,
    file: i32,
    looped: bool,
    volume: i32,
    until: u64,
    flags: i32,
    args: [i32; 3],
    pan: i32,
    paused: bool,
}
impl Default for Playing {
    fn default() -> Self {
        Self {
            name: String::new(),
            file: 0,
            looped: false,
            volume: 100,
            until: 0,
            flags: 0,
            args: [0; 3],
            pan: 0,
            paused: false,
        }
    }
}

#[derive(Clone)]
pub struct State {
    pub vm: Vm<Block>,
    pub block: Block,
    pub now: u64,
    strings: Vec<Vec<u8>>,
    next_string: usize,
    sprites: BTreeMap<i32, Sprite>,
    queue: Vec<(i32, bool)>,
    priority: i32,
    text: TextBox,
    groups: Vec<Group>,
    choices: Vec<Choice>,
    select: [i32; 4],
    select_proc: [i32; 3],
    select_hover: Option<usize>,
    /// Choice the arrow keys moved to, and whether the choices are hidden together with the text.
    select_key: i32,
    choices_off: bool,
    /// Depth of the choices.
    select_z: i32,
    actions: Vec<Action>,
    action_cur: usize,
    sounds: HashMap<(Bus, i32), Playing>,
    /// Effects prepared for playing: file, name, category.
    loaded: HashMap<i32, (i32, String, i32)>,
    /// Pan of the next effect that asks for one.
    se_pan: i32,
    /// Voice panning by speaker: sprite or screen column, is a column, file name prefix.
    pan: Vec<(i32, bool, String)>,
    /// Background voices that pause while a voice with this prefix is heard.
    bgv_auto: HashMap<i32, String>,
    bgv_held: Vec<i32>,
    timers: [u64; 2],
    shake: Option<Shake>,
    flash: Option<(u32, u64, u32)>,
    thread: Option<(i32, bool)>,
    sys_btn: BTreeMap<i32, (i32, bool)>,
    scene_skip: Option<i32>,
    /// Buttons and shortcuts are dead until then.
    locked: u64,
    files: Vec<Option<CsvFile>>,
    title: i32,
    font_type: i32,
    font_effect: i32,
    /// Label called after a save was loaded.
    after: Option<i32>,
    /// The script forbids taking new save points.
    no_save: bool,
    /// Thumbnails are pixelated.
    mosaic: i32,
    icon_mode: i32,
    /// Milliseconds per picture of the waiting icons.
    icon_ms: [i32; 3],
    /// Start of the waiting icons' animation.
    icon_at: u64,
    clear_action: [bool; 8],
    font_size: i32,
    /// Portrait windows: sprite, z offset, centre x, bottom y.
    faces: [[i32; 4]; 8],
    copies: HashMap<i32, Source>,
    shots: u64,
    /// Buttons that mirror engine state: skip, voice replay, auto, voice present.
    linked: [Option<(usize, i32)>; 4],
    /// Sample text of the settings screen.
    preview: Option<Preview>,
    /// name dx,dy / text dx,dy / icon dx,dy / gap / colour / hover colour
    hist: [i32; 9],
    hist_rect: [i32; 4],
    hist_icon: i32,
    save_text: Vec<u8>,
    /// Size, colour and outline colour.
    save_font: (i32, u32, u32),
    save_type: i32,
    save_effect: i32,
    thumb: (u32, u32),
    save_rect: (u32, u32),
    /// Snow and petals.
    weather: [Option<Weather>; 2],
    /// Ripple of everything behind a layer: arguments and state.
    raster: Option<([i32; 4], Wave)>,
    select_lock: bool,
    /// Volume changes under way: from, to, start, duration.
    fades: HashMap<(Bus, i32), (i32, i32, u64, u32)>,
    /// Music prepared for playing: file, name, loop points.
    loaded_bgm: HashMap<i32, (i32, String, [i32; 3])>,
    bgv_off: Vec<i32>,
    set_aside: Option<(usize, Action)>,
    /// Picture used instead of the screen for the next saves.
    thumb_file: Option<String>,
}

/// Screen change under way. Its second half has begun once the new picture was captured.
#[derive(Clone, Copy)]
struct Fx {
    start: u64,
    dur: u32,
    kind: i32,
    click: bool,
    half: bool,
}

/// Open backlog screen.
#[derive(Clone, Default)]
struct HistoryView {
    pos: usize,
    top: usize,
    shown: usize,
    height: i32,
    hover: Option<usize>,
    z: i32,
}
/// Sample text of the settings screen, shown over and over at the current speed.
#[derive(Clone)]
struct Preview {
    text: Vec<u8>,
    x: i32,
    y: i32,
    w: i32,
    z: i32,
    start: u64,
    until: Option<u64>,
}

#[derive(Clone)]
struct CsvFile {
    cells: Vec<i32>,
    strings: Vec<Vec<u8>>,
    pos: usize,
}

/// Positions in `SystemFile::config`.
const FULLSCREEN: usize = 2;
const SKIP_UNREAD: usize = 3;
// Notices to the script: skipping has to stop, a choice begins (0) or was made (1).
const NOTICE_SCREEN: usize = 0;
const NOTICE_SKIP: usize = 1;
const NOTICE_CHOICE: usize = 2;
const EFFECT: usize = 4;
const NEWEST: usize = 6;
const AUTO_SPEED: usize = 7;
const TEXT_SPEED: usize = 8;
const CURSOR_TIME: usize = 9;
const WINDOW_FILE: usize = 10;
const WINDOW_ALPHA: usize = 11;
/// Positions in `SystemFile::volumes` and `audible`.
const MASTER: usize = 0;
const BGM: usize = 1;
const BGV: usize = 2;
const VOICE: usize = 3;
const SE: usize = 4;
/// Settings of voices without a registered speaker.
const ANY_VOICE: usize = 32;

#[derive(Clone, Default)]
struct History {
    name: Vec<u8>,
    text: Vec<u8>,
    voice: String,
}

pub struct Engine {
    pub assets: Assets,
    pub tables: Tables,
    pub state: State,
    system: SystemFile,
    /// Seen flags of files that FILE.DAT does not list.
    extra_access: Vec<(String, u8)>,
    snapshot: Option<SaveFile>,
    /// State at the previous choice.
    previous: Option<SaveFile>,
    /// Handler for the engine's notices to the script, and the values it has not collected yet.
    notice_proc: i32,
    notices: [i32; 8],
    notice_new: u8,
    notified: bool,
    history: VecDeque<History>,
    hist_view: Option<HistoryView>,
    ducked: bool,
    /// Picture stored with the next save, taken before a menu covers the scene.
    thumb: Option<Vec<u8>>,
    cache: Cache,
    pub events: Vec<Event>,
    input: Input,
    save_dir: PathBuf,
    ini: HashMap<(String, String), String>,
    names: HashMap<(u8, u8), (usize, &'static str)>,
    pub skip: bool,
    pub auto: bool,
    /// The picture on the screen, and its pixels once something asked for them.
    last: (Arc<Frame>, OnceLock<Pixels>),
    /// The old picture of a screen change.
    from: Option<Pixels>,
    fx: Option<Fx>,
    pub unimplemented: BTreeMap<(u8, u8), u32>,
    pub trace: bool,
    pub fault: Option<String>,
    rng: u64,
    graphics: HashMap<String, Graphic>,
    quit: bool,
    yielded: bool,
    dir: PathBuf,
    /// Movies keyed by sprite number; -1 is the full-screen one.
    movies: HashMap<i32, Movie>,
    ext: Extra,
    /// The debug functions of the script and the engine are active.
    pub debug: bool,
    pub log: VecDeque<String>,
}

/// Screen size chosen by the user, which wins over the game's own settings.
fn forced_size() -> Option<(u32, u32)> {
    *FORCED.get()?
}
static FORCED: std::sync::OnceLock<Option<(u32, u32)>> = std::sync::OnceLock::new();
/// Has to be called before the first engine is created.
pub fn force_size(w: u32, h: u32) {
    let _ = FORCED.set(Some((w, h)));
}

fn parse_ini(b: &[u8]) -> HashMap<(String, String), String> {
    let text = encoding_rs::SHIFT_JIS.decode_without_bom_handling(b).0;
    let (mut m, mut sec) = (HashMap::new(), String::new());
    for l in text.lines().map(str::trim) {
        if let Some(s) = l.strip_prefix('[').and_then(|l| l.split(']').next()) {
            sec = s.to_ascii_lowercase();
        } else if !l.starts_with(';')
            && let Some((k, v)) = l.split_once('=')
        {
            m.insert(
                (sec.clone(), k.trim().to_ascii_lowercase()),
                v.trim().trim_matches('"').to_string(),
            );
        }
    }
    m
}

/// Default attributes of an image name (GRAPHIC.DAT): alias, animation, layer, blend, colour...
#[derive(Clone, Debug)]
struct Graphic {
    image: String,
    anim: Option<String>,
    layer: i32,
    blend: Option<i32>,
    offset: (i32, i32),
    scale: Option<i32>,
    color: Option<u32>,
}

fn parse_graphics(b: &[u8]) -> HashMap<String, Graphic> {
    let mut m = HashMap::new();
    // 16 byte signature, 255 (count, offset) pairs by first letter, 132 byte records.
    for e in b.get(16 + 255 * 8..).unwrap_or(&[]).chunks_exact(132) {
        let w = |o: usize| u32_at(e, o).unwrap_or(0) as i32;
        let name = |o: usize| sjis(&e[o..o + 32]).to_uppercase();
        let on = |bit: i32| w(32) & bit != 0;
        m.insert(
            name(0),
            Graphic {
                image: if on(0x1000) { name(36) } else { name(0) },
                anim: on(0x4000).then(|| name(68)),
                layer: if on(1) { w(100) } else { 0 },
                blend: on(0x2000).then(|| w(104)),
                offset: (w(108), w(112)),
                scale: (on(0x100000) && w(116) > 0).then(|| w(116)),
                color: on(0x80000).then(|| w(120) as u32),
            },
        );
    }
    m
}

fn parse_csv(b: &[u8]) -> CsvFile {
    let mut f = CsvFile {
        cells: vec![],
        strings: vec![],
        pos: 0,
    };
    for l in b.split(|&c| c == b'\n') {
        let l = l.strip_suffix(b"\r").unwrap_or(l);
        let l = l.windows(2).position(|w| w == b"//").map_or(l, |i| &l[..i]);
        if l.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        for c in l.split(|&c| c == b',') {
            let c = c.trim_ascii();
            if c.first() == Some(&b'"') {
                f.cells.push(i32::MIN | f.strings.len() as i32);
                f.strings
                    .push(c[1..].split(|&c| c == b'"').next().unwrap_or(b"").to_vec());
            } else if !c.is_empty() {
                f.cells.push(number(c));
            }
        }
    }
    f
}

fn number(b: &[u8]) -> i32 {
    let s = String::from_utf8_lossy(b);
    let s = s.trim();
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return u32::from_str_radix(h, 16).unwrap_or(0) as i32;
    }
    let e = s
        .char_indices()
        .position(|(i, c)| !(c.is_ascii_digit() || i == 0 && (c == '-' || c == '+')))
        .unwrap_or(s.len());
    s[..e].parse().unwrap_or(0)
}

/// Duration of an Ogg Vorbis stream from its last page.
pub fn ogg_ms(b: &[u8]) -> Option<u64> {
    let rate = u32_at(b, 28 + 12)? as u64;
    let p = b.windows(4).rposition(|w| w == b"OggS")?;
    let g = u64::from_le_bytes(b.get(p + 6..p + 14)?.try_into().ok()?);
    (rate > 0 && g < 1 << 40).then(|| g * 1000 / rate)
}

fn cstr(b: &[u8]) -> &[u8] {
    &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]
}
fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    if n.is_empty() {
        Some(0)
    } else {
        h.windows(n.len()).position(|w| w == n)
    }
}
/// The script engine only needs a handful of printf conversions.
fn format_with(f: &[u8], mut next: impl FnMut(u8) -> (i32, Vec<u8>)) -> Vec<u8> {
    let (mut out, mut i) = (Vec::new(), 0);
    while i < f.len() {
        if f[i] != b'%' {
            out.push(f[i]);
            i += 1;
            continue;
        }
        let s = i + 1;
        let mut e = s;
        while e < f.len() && (f[e].is_ascii_digit() || f[e] == b'-') {
            e += 1
        }
        let Some(&c) = f.get(e) else { break };
        let spec = std::str::from_utf8(&f[s..e]).unwrap_or("");
        let zero = spec.starts_with('0');
        let w: usize = spec.trim_start_matches('0').parse().unwrap_or(0);
        i = e + 1;
        if c == b'%' {
            out.push(b'%');
            continue;
        }
        let (v, st) = next(c);
        let t = match c {
            b'd' | b'D' => if zero {
                format!("{v:0w$}")
            } else {
                format!("{v:w$}")
            }
            .into_bytes(),
            b'x' | b'X' | b'u' => {
                let h = if c == b'X' {
                    format!("{v:X}")
                } else {
                    format!("{v:x}")
                };
                format!(
                    "{}{h}",
                    if zero { "0" } else { " " }.repeat(w.saturating_sub(h.len()))
                )
                .into_bytes()
            }
            b'c' => vec![v as u8],
            _ => st,
        };
        out.extend(t);
    }
    out
}

impl Engine {
    pub fn new(dir: &Path, save_dir: &Path) -> Result<Self, String> {
        let mut assets = Assets::open(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let tables = Tables::load(&assets)?;
        let ini = assets.get("SYSTEM.INI").map(parse_ini).unwrap_or_default();
        let g = |s: &str, k: &str, d: i32| {
            ini.get(&(s.to_string(), k.to_string()))
                .map_or(d, |v| number(v.as_bytes()))
        };
        let size = |a: &str, b: &str| {
            Some((g("graphics", a, 0), g("graphics", b, 0))).filter(|s| s.0 > 0 && s.1 > 0)
        };
        if let Some((w, h)) =
            size("def_bk_width", "def_bk_height").or_else(|| size("def_cg_width", "def_cg_height"))
        {
            set_size(w as u32, h as u32)
        }
        if let Some((w, h)) = forced_size() {
            set_size(w, h)
        }
        // Scripts load these themselves, but text may come first.
        let named = |k: &str, d: &str| {
            ini.get(&("text".to_string(), k.to_string()))
                .filter(|v| !v.is_empty())
                .cloned()
                .unwrap_or_else(|| d.into())
        };
        assets.load_font(&named("add_fontname", "DEFAULT_FONT"));
        assets.load_symbols(&named("ex_fontname", "FONT_EX"));
        let font_type = if assets.fonts.has_packed() {
            g("initialize", "def_font_type", crate::font::BUNDLED)
        } else {
            0
        };
        if (0..4).contains(&font_type) || !assets.fonts.has_packed() {
            crate::font::warm_up()
        }
        let look = (
            g("initialize", "font_size", 28),
            font_type,
            g("initialize", "def_font_effect", 1),
        );
        let vm = Vm::new(&tables);
        let nfiles = (tables.files.len() - 16) / 32;
        let ntexts = u32_at(&tables.text, 12).unwrap_or(0) as usize;
        let script = tables.code.get(1).copied().unwrap_or(0) as i32;
        let system = std::fs::read(save_dir.join("system.dat"))
            .ok()
            .and_then(|b| SystemFile::parse(&b, script, ntexts, nfiles))
            .unwrap_or_else(|| {
                let mut s = SystemFile::new(script, ntexts, nfiles);
                for (i, k, d) in [
                    (MASTER, "master", 100),
                    (BGM, "bgm", 50),
                    (BGV, "bgv", 30),
                    (VOICE, "voice", 80),
                    (SE, "se", 80),
                    (SE + 1, "se", 80),
                    (SE + 2, "se", 80),
                ] {
                    s.volumes[i] = g("initialize", &format!("def_{k}_volume"), d) * 100;
                }
                (s.config[TEXT_SPEED], s.config[AUTO_SPEED]) = (
                    g("initialize", "def_text_speed", 50),
                    g("initialize", "def_auto_speed", 50),
                );
                s
            });
        let extra_access = std::fs::read(save_dir.join("access.dat"))
            .map(|b| crate::save::parse_access(&b))
            .unwrap_or_default();
        let mut state = Self::blank(vm);
        (state.font_size, state.font_type, state.font_effect) = look;
        state.text.size = look.0;
        state.vm.work_mem_mut().copy_from_slice(&system.work);
        let mut e = Self {
            assets,
            tables,
            state,
            system,
            extra_access,
            snapshot: None,
            previous: None,
            notice_proc: 0,
            notices: [0; 8],
            notice_new: 0,
            notified: false,
            history: VecDeque::new(),
            hist_view: None,
            ducked: false,
            thumb: None,
            cache: Cache::default(),
            events: vec![],
            input: Input::default(),
            save_dir: save_dir.to_path_buf(),
            ini,
            names: SYSCALLS
                .iter()
                .map(|&(c, f, n, s)| ((c, f), (n as usize, s)))
                .collect(),
            skip: false,
            auto: false,
            last: Default::default(),
            from: None,
            fx: None,
            unimplemented: BTreeMap::new(),
            trace: false,
            fault: None,
            graphics: HashMap::new(),
            rng: 0x9e37_79b9_7f4a_7c15,
            quit: false,
            yielded: false,
            dir: dir.to_path_buf(),
            movies: HashMap::new(),
            ext: Extra::default(),
            debug: false,
            log: VecDeque::new(),
        };
        e.graphics = e
            .assets
            .get("GRAPHIC.DAT")
            .map(|b| {
                let mut b = b.to_vec();
                crate::crypt::decrypt(&mut b);
                parse_graphics(&b)
            })
            .unwrap_or_default();
        e.push_volumes();
        Ok(e)
    }

    fn blank(vm: Vm<Block>) -> State {
        let mut s = State {
            vm,
            block: Block::None,
            now: 0,
            strings: vec![vec![]; 64],
            next_string: 0,
            sprites: BTreeMap::new(),
            queue: vec![],
            priority: 0,
            text: TextBox {
                size: 28,
                fg: 0xffff_ffff,
                edge: 0xff00_0000,
                ..Default::default()
            },
            groups: vec![Group::default(); 16],
            choices: vec![],
            select: [NONE, -1, -1, -1],
            select_proc: [0; 3],
            select_hover: None,
            actions: vec![Action::default(); 8],
            action_cur: 0,
            sounds: HashMap::new(),
            loaded: HashMap::new(),
            se_pan: 0,
            pan: vec![(0, false, String::new()); 16],
            bgv_auto: HashMap::new(),
            bgv_held: vec![],
            timers: [0; 2],
            shake: None,
            flash: None,
            thread: None,
            sys_btn: BTreeMap::new(),
            scene_skip: None,
            locked: 0,
            files: vec![],
            title: 0,
            font_type: 4,
            font_effect: 1,
            after: None,
            no_save: false,
            mosaic: 0,
            icon_mode: 0,
            icon_ms: [100; 3],
            icon_at: 0,
            clear_action: [false; 8],
            font_size: 28,
            faces: [[-1; 4]; 8],
            copies: HashMap::new(),
            shots: 0,
            linked: [None; 4],
            preview: None,
            hist: [0; 9],
            hist_rect: [0; 4],
            hist_icon: NONE,
            save_text: vec![],
            save_font: (14, 0, 0),
            save_type: 0,
            save_effect: 0,
            thumb: (128, 72),
            save_rect: (144, 32),
            weather: [None, None],
            raster: None,
            select_lock: false,
            select_key: -1,
            choices_off: false,
            select_z: TEXT_Z,
            fades: HashMap::new(),
            loaded_bgm: HashMap::new(),
            bgv_off: vec![],
            set_aside: None,
            thumb_file: None,
        };
        for i in 0..3 {
            s.sprites
                .insert(TEXT_SLOT + i, Sprite::new(Source::Solid(1, 1, 0), 0, TEXT_Z));
        }
        s
    }

    /// The player switches between window and full screen. The script does it if it wants to know.
    pub fn toggle_screen(&mut self, full: bool) {
        if self.notice_proc != 0 {
            return self.notify(NOTICE_SCREEN, !full as i32);
        }
        self.system.config[FULLSCREEN] = !full as i32;
        self.events.push(Event::Fullscreen(!full));
    }
    pub fn finished(&self) -> bool {
        self.quit || self.fault.is_some()
    }

    fn effects(&self) -> bool {
        self.system.config[EFFECT] != 0
    }

    // ---- strings, names -------------------------------------------------------------------
    fn text(&self, id: i32) -> Vec<u8> {
        if id == NONE || id < 0 {
            return vec![];
        }
        if id & STR != 0 {
            return self
                .state
                .strings
                .get((id & 0xffff) as usize)
                .cloned()
                .unwrap_or_default();
        }
        self.tables
            .text_at(id as u32)
            .map(<[u8]>::to_vec)
            .unwrap_or_default()
    }
    /// Many functions accept either a file id or a string buffer.
    fn name(&self, id: i32) -> String {
        if id == NONE || id < 0 {
            return String::new();
        }
        if id & STR != 0 {
            return sjis(&self.text(id)).to_uppercase();
        }
        self.tables.file(id as u32).unwrap_or_default()
    }
    fn name_bytes(&self, id: i32) -> Vec<u8> {
        if id & STR != 0 && id > 0 {
            self.text(id)
        } else {
            encoding_rs::SHIFT_JIS.encode(&self.name(id)).0.into_owned()
        }
    }
    fn set_string(&mut self, id: i32, mut v: Vec<u8>) {
        v.truncate(254);
        if id > 0
            && id & STR != 0
            && let Some(s) = self.state.strings.get_mut((id & 0xffff) as usize)
        {
            *s = v
        }
    }
    fn file_id(&self, id: i32) -> Option<usize> {
        if id == NONE || id < 0 {
            return None;
        }
        if id & STR == 0 {
            return Some(id as usize);
        }
        let n = self.name(id);
        // The table is sorted, but contains case variants: a linear probe on bytes is still < 0.1 ms.
        let b = n.as_bytes();
        self.tables.files[16..]
            .chunks_exact(32)
            .position(|e| cstr(e).eq_ignore_ascii_case(b))
    }
    fn mark(&mut self, id: i32) {
        // The first use sets "seen" and "new".
        self.set_access(id, |f| if f == 0 { 3 } else { f | 1 });
    }
    fn access(&self, id: i32) -> u8 {
        match self.file_id(id) {
            Some(i) => self.system.access.get(i / 4).map_or(0, |b| b >> (i % 4 * 2) & 3),
            None => {
                let n = self.name(id);
                self.extra_access.iter().find(|e| e.0 == n).map_or(0, |e| e.1)
            }
        }
    }
    fn set_access(&mut self, id: i32, f: impl Fn(u8) -> u8) {
        if id == NONE || id < 0 {
            return;
        }
        if let Some(i) = self.file_id(id) {
            if let Some(b) = self.system.access.get_mut(i / 4) {
                let s = i % 4 * 2;
                *b = *b & !(3 << s) | (f(*b >> s & 3) & 3) << s
            }
            return;
        }
        let n = self.name(id);
        if n.is_empty() || n.len() > 31 {
            return;
        }
        match self.extra_access.iter_mut().find(|e| e.0 == n) {
            Some(e) => e.1 = f(e.1) & 3,
            None => {
                let v = f(0) & 3;
                if v != 0 {
                    self.extra_access.push((n, v))
                }
            }
        }
    }
    /// Whether a jump to the next choice has to end at this message: it stops at unread text unless told otherwise.
    fn stops_at_unread(&mut self) -> bool {
        if self.state.scene_skip != Some(0) {
            return false;
        }
        let [voice, name, text] = self.args();
        for v in [text, name, voice] {
            self.state.vm.push(v)
        }
        let bit = self
            .tables
            .text_id(text as u32)
            .filter(|_| text >= 0 && text & STR == 0)
            .map(|i| i as usize);
        bit.and_then(|i| self.system.read.get(i / 8).map(|b| b >> (i % 8) & 1 == 0))
            .unwrap_or(false)
    }
    /// Notes that a text was displayed and returns whether it had been before.
    fn mark_read(&mut self, text: i32) -> bool {
        let Some(i) = self
            .tables
            .text_id(text as u32)
            .filter(|_| text >= 0 && text & STR == 0)
        else {
            return false;
        };
        let Some(b) = self.system.read.get_mut(i as usize / 8) else {
            return false;
        };
        let seen = *b >> (i % 8) & 1 != 0;
        *b |= 1 << (i % 8);
        seen
    }
    /// Expands `&[f0]`-style variables, full-width number escapes and the player's name (`/n`).
    fn expand(&self, t: &[u8]) -> Vec<u8> {
        let (mut o, mut i) = (Vec::new(), 0);
        while i < t.len() {
            let c = t[i];
            if matches!(c, 0x81..=0x9f | 0xe0..=0xfc) && i + 1 < t.len() {
                o.extend(&t[i..i + 2]);
                i += 2;
                continue;
            }
            if t[i..].starts_with(b"/n") {
                o.extend(&self.ext.player);
                i += 2;
                continue;
            }
            if c == b'&'
                && t.get(i + 1) == Some(&b'[')
                && let Some(e) = t[i..].iter().position(|&c| c == b']')
            {
                let n = number(&t[(i + 3).min(i + e)..i + e]);
                let v = match t[i + 2] {
                    b'f' => self.state.vm.work(n),
                    b'm' => self.state.vm.global(n),
                    _ => self.state.vm.array_get(n),
                };
                let s: String = v
                    .to_string()
                    .chars()
                    .map(|c| {
                        if c == '-' {
                            '－'
                        } else {
                            char::from_u32(c as u32 + 0xfee0).unwrap()
                        }
                    })
                    .collect();
                o.extend(encoding_rs::SHIFT_JIS.encode(&s).0.iter());
                i += e + 1;
                continue;
            }
            o.push(c);
            i += 1;
        }
        o
    }

    // ---- scene helpers --------------------------------------------------------------------
    fn fast(&self) -> bool {
        self.state.scene_skip.is_some()
    }
    fn skipping(&self) -> bool {
        self.fast() || self.skip || self.input.ctrl
    }
    fn source(&self, id: i32) -> Option<Source> {
        let n = self.name(id);
        match self.graphics.get(&n) {
            Some(g) => Self::source_of(&g.image),
            None => Self::source_of(&n),
        }
    }
    fn source_of(n: &str) -> Option<Source> {
        if n.is_empty() {
            return None;
        }
        if let Some(h) = n.strip_prefix('#') {
            let c = u32::from_str_radix(h, 16).unwrap_or(0);
            return Some(Source::Solid(
                width(),
                height(),
                if h.len() <= 6 && !h.is_empty() {
                    c | 0xff00_0000
                } else {
                    c
                },
            ));
        }
        Some(Source::File(n.to_string()))
    }
    fn info(&mut self, s: &Source) -> Option<(i32, i32, i32, i32)> {
        let f = self.cache.get(&self.assets, s)?;
        let (w, h) = f.cell();
        Some((f.img.x, f.img.y, w, h))
    }
    fn slot(&self, id: i32) -> i32 {
        match id >> 24 & 15 {
            0 => id & 0xffff,
            1 => BASE_SLOT + (id & 0xffff),
            _ => BTN_SLOT + (id >> 20 & 15) * 128 + (id & 0xffff),
        }
    }
    fn target(&mut self, id: i32) -> Option<&mut Sprite> {
        let s = self.slot(id);
        self.state.sprites.get_mut(&s)
    }
    /// Creates a sprite at its default position. It becomes visible with the next `run`.
    fn put(&mut self, slot: i32, file: i32, z: i32) -> Option<&mut Sprite> {
        self.mark(file);
        let g = self.graphics.get(&self.name(file)).cloned();
        let src = match &g {
            Some(g) => Self::source_of(&g.image),
            None => self.source(file),
        }?;
        let Some((x, y, ..)) = self.info(&src) else {
            if self.trace {
                eprintln!("missing image {src:?}")
            }
            return None;
        };
        let mut s = Sprite::new(src, file, z);
        s.name = self.name(file);
        (s.x, s.y) = (x, y);
        if let Some(g) = g {
            s.z += g.layer * 134;
            s.x += g.offset.0;
            s.y += g.offset.1;
            if let Some(b) = g.blend {
                s.blend = b + 1
            }
            if let Some(c) = g.color {
                s.color = c
            }
            if let Some(v) = g.scale {
                s.scale = v as f32 / 100.0
            }
            if let Some(a) = g.anim.and_then(|n| {
                Some(Anim::new(
                    n.clone(),
                    self.assets.get(&format!("{n}.ANI"))?.to_vec(),
                    self.state.now,
                ))
            }) {
                s.anim = Some(a);
                s.anim_pending = true;
            }
        }
        self.state.sprites.insert(slot, s);
        self.state.queue.retain(|q| q.0 != slot);
        self.state.queue.push((slot, true));
        self.state.sprites.get_mut(&slot)
    }
    fn remove(&mut self, slot: i32) {
        self.state.sprites.remove(&slot);
        if slot < 128 {
            self.close_movie(slot)
        }
        self.state.queue.retain(|q| q.0 != slot);
    }
    fn flush(&mut self) {
        let now = self.state.now;
        for (s, v) in std::mem::take(&mut self.state.queue) {
            if let Some(s) = self.state.sprites.get_mut(&s) {
                s.visible = v;
            }
        }
        for s in self
            .state
            .sprites
            .values_mut()
            .filter(|s| s.visible && s.anim_pending)
        {
            if let Some(a) = &mut s.anim {
                a.restart(now)
            }
            s.anim_pending = false;
        }
        for n in 0..8 {
            if std::mem::take(&mut self.state.clear_action[n]) {
                self.finish_action(n)
            }
        }
    }
    fn set_anim(&mut self, slot: i32, file: i32, defer: bool) {
        let n = self.name(file);
        let now = self.state.now;
        let code = self.assets.get(&format!("{n}.ANI")).map(<[u8]>::to_vec);
        if let (Some(s), Some(c)) = (self.state.sprites.get_mut(&slot), code) {
            // The original animates the sprite's own alpha, so the next animation starts from it.
            let a = ((s.color >> 24) as f32 + s.anim_off.alpha).clamp(0.0, 255.0) as u32;
            s.color = s.color & 0xff_ffff | a << 24;
            s.anim = Some(Anim::new(n, c, now));
            s.anim_pending = defer;
            s.anim_off = Offset::default();
        }
    }
    fn pos_x(p: i32, w: i32) -> i32 {
        if p < 0 {
            -w
        } else if p <= 20 {
            column(p) - (w >> 1)
        } else {
            width() as i32
        }
    }
    fn pos_y(p: i32, h: i32) -> i32 {
        match p {
            1 => (height() as i32 - h) / 2,
            2 => height() as i32 - h,
            _ => 0,
        }
    }

    // ---- audio ----------------------------------------------------------------------------
    fn level(&self, i: usize) -> f32 {
        if self.system.audible[i] == 0 {
            0.0
        } else {
            self.system.volumes[i].clamp(0, 10000) as f32 / 10000.0
        }
    }
    fn push_volumes(&mut self) {
        let duck = if self.ducked {
            self.system.duck[1].clamp(0, 100) as f32 / 100.0
        } else {
            1.0
        };
        let v = self.level(MASTER);
        for (bus, gain) in [
            (Bus::Bgm, self.level(BGM) * duck),
            (Bus::Se, 1.0),
            (Bus::Voice, self.level(VOICE)),
            (Bus::Bgv, self.level(BGV)),
        ] {
            self.events.push(Event::Volume { bus, gain: v * gain });
        }
        // Effects have three categories with their own level.
        let se: Vec<(i32, f32)> = self
            .state
            .sounds
            .iter()
            .filter(|(k, _)| k.0 == Bus::Se)
            .map(|(k, p)| (k.1, self.gain(Bus::Se, p)))
            .collect();
        for (ch, gain) in se {
            self.events.push(Event::Gain {
                bus: Bus::Se,
                ch,
                gain,
            })
        }
    }
    fn gain(&self, bus: Bus, p: &Playing) -> f32 {
        p.volume.clamp(0, 100) as f32 / 100.0
            * if bus == Bus::Se {
                self.level(SE + p.args[0].clamp(0, 2) as usize)
            } else {
                1.0
            }
    }
    /// Starts `file` with the arguments in `p`.
    fn play(&mut self, bus: Bus, ch: i32, file: &str, mut p: Playing, fade: i32) {
        if file.is_empty() {
            return;
        }
        let name = format!("{file}.OGG");
        let Some(d) = self.assets.get(&name) else {
            if self.trace {
                eprintln!("missing sound {name}")
            }
            return;
        };
        p.looped = p.flags & 1 != 0;
        p.until = self.state.now + ogg_ms(d).unwrap_or(0);
        p.name.clone_from(&name);
        let region = (bus == Bus::Bgm && p.flags & 16 != 0 && p.args[2] > p.args[0])
            .then_some((p.args[0].max(0) as u32, p.args[2] as u32));
        let (looped, volume, pan) = (p.looped, self.gain(bus, &p), p.pan);
        self.state.sounds.insert((bus, ch), p);
        self.events.push(Event::Play {
            bus,
            ch,
            name,
            looped,
            fade: fade.max(0) as u32,
            volume,
            pan,
            region,
        });
    }
    /// Fades are requested by a flag.
    fn fade(&self, bus: Bus, flags: i32, ms: i32) -> i32 {
        if flags & 4 == 0 {
            0
        } else if bus == Bus::Se {
            ms
        } else {
            self.hurry(bus, ms)
        }
    }
    /// Length of a fade while skipping: music hurries, voices keep it, the others drop it.
    fn hurry(&self, bus: Bus, ms: i32) -> i32 {
        match bus {
            _ if !self.skipping() => ms,
            Bus::Bgm => ms >> 4,
            Bus::Voice => ms,
            Bus::Se | Bus::Bgv => 0,
        }
    }
    fn effect(&mut self, ch: i32, file: i32, name: &str, flags: i32, fade: i32, kind: i32) {
        let pan = if flags & 32 != 0 {
            std::mem::take(&mut self.state.se_pan)
        } else {
            0
        };
        if self.skipping() && flags & 9 == 0 {
            return;
        }
        let volume = match self
            .ext
            .effects
            .values()
            .find(|e| !e.2.is_empty() && starts_with(name, e.2.as_bytes()))
        {
            Some(e) if !e.0 => return,
            Some(e) => e.1,
            None => 100,
        };
        let fade = self.fade(Bus::Se, flags, fade);
        self.play(
            Bus::Se,
            ch,
            name,
            Playing {
                file,
                flags,
                volume,
                args: [kind, 0, 0],
                pan,
                ..Default::default()
            },
            fade,
        );
        if flags & 2 != 0 {
            self.state.block = Block::Sound(Bus::Se, ch)
        }
    }
    fn stop(&mut self, bus: Bus, ch: i32, fade: i32) {
        let v: Vec<i32> = self
            .state
            .sounds
            .keys()
            .filter(|k| k.0 == bus && (ch == -1 || k.1 == ch))
            .map(|k| k.1)
            .collect();
        let fade = self.hurry(bus, fade).max(0) as u32;
        for ch in v {
            self.state.sounds.remove(&(bus, ch));
            self.events.push(Event::Stop { bus, ch, fade });
        }
    }
    fn pause(&mut self, bus: Bus, ch: i32, paused: bool, fade: i32) {
        for (k, p) in self
            .state
            .sounds
            .iter_mut()
            .filter(|(k, p)| k.0 == bus && (ch == -1 || k.1 == ch) && p.paused != paused)
        {
            p.paused = paused;
            self.events.push(Event::Pause {
                bus,
                ch: k.1,
                paused,
                fade: fade.max(0) as u32,
            });
        }
    }
    fn sounding(&self, bus: Bus, ch: i32) -> bool {
        self.state
            .sounds
            .iter()
            .any(|(k, p)| k.0 == bus && (ch == -1 || k.1 == ch) && !p.looped && p.until > self.state.now)
    }
    fn free_channel(&self, bus: Bus, n: i32) -> i32 {
        (0..n)
            .find(|c| {
                self.state
                    .sounds
                    .get(&(bus, *c))
                    .is_none_or(|p| !p.looped && p.until <= self.state.now)
            })
            .unwrap_or(0)
    }
    /// Settings of the speaker of a voice file, by the prefixes the script registered.
    fn speaker(&self, file: &str) -> Option<usize> {
        let v = &self.system.voices;
        v[..ANY_VOICE]
            .iter()
            .position(|p| p.0 != 0 && p.3[0] != 0 && starts_with(file, crate::save::get_str(&p.3)))
            .or((v[ANY_VOICE].0 != 0).then_some(ANY_VOICE))
    }
    fn voice(&mut self, ch: i32, id: i32, flags: i32, fade: i32) -> bool {
        self.mark(id);
        let n = self.name(id);
        self.voice_name(ch, &n, flags, fade)
    }
    fn voice_name(&mut self, ch: i32, n: &str, flags: i32, fade: i32) -> bool {
        let (_, on, volume, _) = self
            .speaker(n)
            .map_or((1, 1, 100, [0; 16]), |i| self.system.voices[i]);
        if n.is_empty() || self.skipping() && flags & 8 == 0 || on == 0 {
            return false;
        }
        let volume = if flags & 0x40 != 0 { 100 } else { volume };
        let fade = self.fade(Bus::Voice, flags, fade);
        // .MIX files are lists of 32-byte names played together.
        let names = match self.assets.get(&format!("{n}.MIX")) {
            Some(m) => m.chunks_exact(32).map(|e| sjis(e).to_uppercase()).collect(),
            None => vec![n.to_string()],
        };
        for (i, n) in names.iter().enumerate() {
            let pan = self.voice_pan(n, flags).unwrap_or(0);
            self.play(
                Bus::Voice,
                ch + 8 * i as i32,
                n,
                Playing {
                    flags: flags & !1,
                    volume,
                    pan,
                    ..Default::default()
                },
                fade,
            );
        }
        true
    }
    /// Pan that follows the speaker's picture, in 1/100 dB.
    fn voice_pan(&self, name: &str, flags: i32) -> Option<i32> {
        if self.system.autopan == 0 || flags & 0x80 != 0 {
            return None;
        }
        let (i, by_column, _) = self
            .state
            .pan
            .iter()
            .find(|p| !p.2.is_empty() && starts_with(name, p.2.as_bytes()))?;
        let x = if *by_column {
            match i {
                ..0 => -column(1),
                0..=20 => column(*i),
                _ => width() as i32 + column(1),
            }
        } else {
            let s = self.state.sprites.get(i)?;
            s.x + s.ox + (s.act.x + s.anim_off.x) as i32 + self.cell_size(s)?.0 / 2
        };
        Some(pan_at(x, self.system.pan_range))
    }
    /// Moves voices with their speakers and holds background voices while the same speaker talks.
    fn follow_voices(&mut self) {
        let now = self.state.now;
        let live: Vec<(i32, String, i32, i32)> = self
            .state
            .sounds
            .iter()
            .filter(|(k, p)| k.0 == Bus::Voice && p.until > now)
            .map(|(k, p)| (k.1, p.name.clone(), p.flags, p.pan))
            .collect();
        for (ch, name, flags, old) in &live {
            let Some(pan) = self.voice_pan(name, *flags).filter(|p| p != old) else {
                continue;
            };
            if let Some(p) = self.state.sounds.get_mut(&(Bus::Voice, *ch)) {
                p.pan = pan
            }
            self.events.push(Event::Pan {
                bus: Bus::Voice,
                ch: *ch,
                pan,
            });
        }
        let auto: Vec<(i32, bool)> = self
            .state
            .bgv_auto
            .iter()
            .map(|(ch, n)| (*ch, live.iter().any(|v| starts_with(&v.1, n.as_bytes()))))
            .collect();
        for (ch, talking) in auto {
            if self.state.bgv_held.contains(&ch) != talking {
                self.pause(Bus::Bgv, ch, talking, if talking { 100 } else { 1000 });
                if talking {
                    self.state.bgv_held.push(ch)
                } else {
                    self.state.bgv_held.retain(|c| *c != ch)
                }
            }
        }
    }

    // ---- saves ----------------------------------------------------------------------------
    fn thumbnail(&self) -> Vec<u8> {
        let file = self
            .state
            .thumb_file
            .as_ref()
            .and_then(|n| self.assets.find(n, &["PGD", "TGA", "BMP"]))
            .and_then(|(_, d)| crate::pgd::decode_any(d, &|b| self.assets.get(b)).ok())
            .filter(|i| i.width > 0 && i.height > 0);
        if let Some(i) = file {
            let px: Vec<u32> = i
                .bgra
                .chunks_exact(4)
                .map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0]))
                .collect();
            return self.shrink(&px, i.width as usize, i.height as usize);
        }
        self.shrink(&self.last_pixels(), width() as usize, height() as usize)
    }
    /// Box filter to the size of the thumbnails.
    fn shrink(&self, px: &[u32], pw: usize, ph: usize) -> Vec<u8> {
        let (w, h) = (self.state.thumb.0 as usize, self.state.thumb.1 as usize);
        let mut v = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let x0 = (x * pw / w).min(pw - 1);
                let x1 = ((x + 1) * pw / w).max(x0 + 1);
                let y0 = (y * ph / h).min(ph - 1);
                let y1 = ((y + 1) * ph / h).max(y0 + 1);
                let (mut s, mut n) = ([0u32; 3], 0);
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        let p = px[sy * pw + sx];
                        for (c, s) in s.iter_mut().enumerate() {
                            *s += p >> (8 * c) & 255
                        }
                        n += 1;
                    }
                }
                v.extend([
                    (s[0] / n.max(1)) as u8,
                    (s[1] / n.max(1)) as u8,
                    (s[2] / n.max(1)) as u8,
                    255,
                ]);
            }
        }
        if self.state.mosaic != 0 || self.system.config[1] != 0 {
            mosaic(&mut v, w, h, 6)
        }
        v
    }
    /// Creates or extends a sprite with a small text label, as used by the save list.
    fn label(&mut self, i: i32, text: Vec<u8>, x: i32, y: i32, (w, h): (u32, u32)) {
        if !(0..128).contains(&i) {
            return;
        }
        let ((size, color, edge), font) = (self.state.save_font, self.state.save_type);
        let src = Source::Text {
            text,
            size: size.clamp(6, 100) as u32,
            color,
            edge,
            effect: self.state.save_effect,
            font,
            width: w,
            height: h,
        };
        self.stamp(i, src, x, y, w, h);
    }
    fn stamp(&mut self, i: i32, src: Source, x: i32, y: i32, w: u32, h: u32) {
        if let Some(s) = self.state.sprites.get_mut(&i) {
            let base = std::mem::replace(&mut s.src, Source::Solid(1, 1, 0));
            s.src = push_op(
                base,
                Op {
                    kind: OpKind::Copy,
                    src,
                    dx: x,
                    dy: y,
                    w: w as i32,
                    h: h as i32,
                    sx: 0,
                    sy: 0,
                },
            );
        } else {
            let mut s = Sprite::new(src, 0, SPRITE_Z + self.state.priority - i);
            (s.x, s.y) = (x, y);
            self.state.sprites.insert(i, s);
            self.state.queue.push((i, true));
        }
    }

    // ---- backlog --------------------------------------------------------------------------
    /// Entry `i` counted from the newest one: name, text and their heights.
    fn history_layout(&self, i: usize) -> Option<(Flow, Flow, i32, i32)> {
        let h = self.history.get(self.history.len().checked_sub(i + 1)?)?;
        let f = self.assets.font(self.state.font_type)?;
        let t = &self.state.text;
        let size = t.size.max(8) as f32;
        let name = layout(&f, &h.name, size, 0, 0, 0);
        let text = layout(&f, &h.text, size, t.w, t.h, t.spacing);
        let (nh, th) = (
            if h.name.is_empty() { 0 } else { name.bottom + 2 },
            text.bottom + 2,
        );
        Some((name, text, nh, th))
    }
    fn history_begin(&mut self) {
        let ([_, top, _, bottom], gap) = (self.state.hist_rect, self.state.hist[6]);
        // The furthest position is where the oldest entries fill the view.
        let (mut y, mut last) = (top, 0);
        for i in (0..self.history.len()).rev() {
            y += self.history_layout(i).map_or(0, |l| l.2 + l.3);
            if y >= bottom {
                last = i + 1;
                break;
            }
            y += gap;
        }
        let height = y - top - if last == 0 { gap } else { 0 };
        self.hist_view = Some(HistoryView {
            pos: 0,
            top: last,
            shown: 0,
            height,
            hover: None,
            z: BUTTON_Z + 1 + self.state.priority,
        });
        let shown = self.history_rows().len();
        if let Some(v) = &mut self.hist_view {
            v.shown = shown
        }
    }
    /// Rows currently on screen as (index, y, height). They pile up from the bottom, the newest one first.
    fn history_rows(&self) -> Vec<(usize, i32, i32)> {
        let Some(v) = &self.hist_view else { return vec![] };
        let (mut y, mut out) = (self.state.hist_rect[3], vec![]);
        for i in v.pos..self.history.len() {
            let h = self.history_layout(i).map_or(0, |l| l.2 + l.3);
            y -= h;
            if y < self.state.hist_rect[1] {
                break;
            }
            out.push((i, y, h));
            y -= self.state.hist[6];
        }
        out
    }
    /// Entry `i` counted from the newest.
    fn history_at(&self, i: usize) -> Option<&History> {
        self.history.get(self.history.len().checked_sub(i + 1)?)
    }
    /// Part of a row that holds the text.
    fn history_box(&self, (i, y, _): (usize, i32, i32)) -> [i32; 4] {
        let (c, x) = (self.state.hist, self.state.hist_rect[0]);
        let (nh, th) = self.history_layout(i).map_or((0, 0), |l| (l.2, l.3));
        let y = y + if nh > 0 { c[3] } else { 0 };
        [x + c[2], y, self.state.text.size + 2 + self.state.text.w, th]
    }
    fn history_input(&mut self) {
        let (mx, my) = self.input.mouse;
        let rows = self.history_rows();
        let hit = rows
            .iter()
            .find(|row| {
                let [x, y, w, h] = self.history_box(**row);
                mx >= x
                    && mx < x + w
                    && my >= y
                    && my < y + h
                    && self.history_at(row.0).is_some_and(|h| !h.voice.is_empty())
            })
            .map(|r| r.0);
        if let Some(v) = &mut self.hist_view {
            (v.hover, v.shown) = (hit, rows.len())
        }
        if self.input.click
            && let Some(i) = hit
        {
            self.input.click = false;
            let v = self.history_at(i).map(|h| h.voice.clone()).unwrap_or_default();
            self.stop(Bus::Voice, -1, 0);
            self.voice_name(0, &v, 0x88, 0);
        }
    }
    fn draw_history(&mut self, out: &mut Frame) {
        let Some(v) = self.hist_view.clone() else { return };
        let (c, r) = (self.state.hist, self.state.hist_rect);
        let icon = self.source(self.state.hist_icon);
        for row in self.history_rows() {
            let (i, y, _) = row;
            let Some((name, text, nh, _)) = self.history_layout(i) else {
                continue;
            };
            let entry = self.history_at(i).cloned().unwrap_or_default();
            let on = v.hover == Some(i);
            let mut draws = vec![];
            if on {
                // The entry under the pointer is lit up.
                let [x, y, w, h] = self.history_box(row);
                draws.push(Draw {
                    blend: 2,
                    ..Draw::image(Source::Solid(w as u32, h as u32, 0xff4e_4e4e), x as f32, y as f32)
                });
            }
            if nh > 0
                && !entry.voice.is_empty()
                && let Some(src) = icon.clone()
            {
                draws.push(Draw::image(src, (r[0] + c[4]) as f32, (y + c[5]) as f32))
            }
            out.draw(&self.assets, &mut self.cache, &draws);
            let tint = if on { c[8] } else { c[7] } as u32 | 0xff00_0000;
            let ink = self.ink();
            let (fg, edge) = self.speaker_colors(&entry.name).unwrap_or((ink.fg, ink.edge));
            let ink = Ink {
                fg: multiply(fg, tint),
                edge: multiply(edge | 0xff00_0000, tint),
                ..ink
            };
            self.draw_flow(&name, (r[0] + c[0], y + c[1]), ink, out);
            let at = y + if nh > 0 { c[3] } else { 0 };
            self.draw_flow(&text, (r[0] + c[2], at), ink, out);
        }
    }
    /// Current colours and effect.
    fn ink(&self) -> Ink {
        Ink {
            fg: self.state.text.fg | 0xff00_0000,
            edge: self.state.text.edge | 0xff00_0000,
            effect: self.state.font_effect,
        }
    }
    /// Glyphs are drawn one pixel inside of the picture they belong to.
    fn draw_flow(&mut self, t: &Flow, at: (i32, i32), ink: Ink, out: &mut Frame) {
        let Some(f) = self.assets.font(self.state.font_type) else {
            return;
        };
        out.text(
            &mut self.cache,
            &f,
            self.assets.font(0).as_ref(),
            &t.glyphs,
            (at.0 + 1, at.1 + 1),
            ink,
            255,
            None,
        );
    }
    fn speaker_colors(&self, name: &[u8]) -> Option<(u32, u32)> {
        self.ext
            .colors
            .iter()
            .flatten()
            .find(|c| !name.is_empty() && c.0 == name)
            .map(|c| (c.1 | 0xff00_0000, c.2))
    }
    fn draw_preview(&mut self, out: &mut Frame) {
        let ink = self.ink();
        let (now, speed, wait) = (
            self.state.now,
            self.system.config[TEXT_SPEED].max(0) as u64,
            self.system.config[AUTO_SPEED].max(0) as u64,
        );
        let size = self.state.font_size.max(8);
        let Some(p) = &mut self.state.preview else { return };
        let Some(f) = self.assets.font(self.state.font_type) else {
            return;
        };
        let t = layout(&f, &p.text, size as f32, p.w, 0, 0);
        let length = t.length + 64;
        let units = (length / size) as u64;
        // It starts over after the time automatic mode would wait. Without a speed it simply stays.
        if p.until.is_some_and(|u| now >= u) {
            (p.start, p.until) = (now, None)
        }
        let done = now >= p.start + speed * units;
        if done && speed > 0 && p.until.is_none() {
            p.until = Some(now + wait * units + 500)
        }
        let reveal = (!done).then(|| Reveal {
            at: ((now - p.start) as f32 / (speed * units).max(1) as f32 * (length + 64) as f32) as i32,
            x: p.x,
            y: p.y,
            width: (p.w + size + 3) & !3,
            step: t.step,
        });
        out.text(
            &mut self.cache,
            &f,
            self.assets.font(0).as_ref(),
            &t.glyphs,
            (p.x + 1, p.y + 1),
            ink,
            255,
            reveal,
        );
    }
    // ---- frame ----------------------------------------------------------------------------
    /// A screen change; `click` tells whether a click ends it.
    fn begin_effect(&mut self, dur: u32, kind: i32, click: bool) {
        let last = self.last_pixels();
        self.from = Some(match kind {
            2 => {
                let mut v = last.to_vec();
                render::soften_frame(&mut v);
                Shared(Arc::new(v))
            }
            5 => Shared(Arc::new(vec![0xffff_ffff; last.len()])),
            _ => last,
        });
        self.fx = Some(Fx {
            start: self.state.now,
            dur,
            kind,
            click,
            half: false,
        });
    }

    pub fn tick(&mut self, now: u64, input: Input) {
        self.state.now = now.max(self.state.now);
        self.input = input;
        self.keys();
        if self.finished() {
            return;
        }
        if self.fx.is_some_and(|f| self.state.now >= f.start + f.dur as u64) {
            self.fx = None
        }
        let (depth, mut busy) = (self.state.vm.frames.len(), false);
        if self.fx.is_none() && self.state.now >= self.state.locked {
            busy = self.buttons() || self.system_buttons();
        }
        let handled = self.state.vm.frames.len() > depth;
        if self.notice_proc != 0 && std::mem::take(&mut self.notified) {
            self.enter(self.notice_proc, FrameKind::Button);
            self.run();
        }
        let waiting = self.state.vm.frames.len();
        // A click or a shortcut leaves nothing for the text in this frame.
        if !(busy && matches!(self.state.block, Block::Text { .. })) && self.unblock() {
            self.run()
        }
        // What a handler for the pointer interrupted goes on at once if the handler is through already.
        if handled
            && !busy
            && self.state.vm.frames.len() < waiting
            && self.state.block != Block::None
            && self.unblock()
        {
            self.run()
        }
        // Fast-forward has no reason to wait for the display.
        for _ in 0..200 {
            if !self.fast() || self.finished() || !self.unblock() {
                break;
            }
            self.run();
        }
        // The script's background thread polls once per frame on top of whatever is waiting.
        if let Some((l, true)) = self.state.thread
            && self.fx.is_none()
            && !self.finished()
            && !self.state.vm.frames.iter().any(|f| f.kind == FrameKind::Thread)
        {
            self.enter(l, FrameKind::Thread);
            self.run();
        }
        self.dress_buttons();
        self.animate();
        self.input = Input {
            mouse: self.input.mouse,
            mouse_down: self.input.mouse_down,
            ctrl: self.input.ctrl,
            ..Default::default()
        };
    }

    fn notify(&mut self, kind: usize, value: i32) {
        (self.notices[kind], self.notified) = (value, true);
        self.notice_new |= 1 << kind
    }

    fn enter(&mut self, label: i32, kind: FrameKind) {
        if label == 0 {
            return;
        }
        if let Some(pc) = self.tables.label(label) {
            let b = std::mem::take(&mut self.state.block);
            self.state.vm.call(pc as usize / 4, kind, b);
        }
    }

    /// Ends the waiting that a handler interrupted. Choices, sounds and movies go on.
    fn cancel_waits(&mut self) {
        let end = |b: &mut Block| {
            if matches!(
                b,
                Block::Time { .. } | Block::Click | Block::Text { .. } | Block::Action(_) | Block::Actions
            ) {
                *b = Block::None
            }
        };
        end(&mut self.state.block);
        self.state.vm.frames.iter_mut().for_each(|f| end(&mut f.block));
    }
    /// The pointer counts as gone from the buttons of a group.
    fn leave_button(&mut self, g: i32) {
        let Some(gr) = self.state.groups.get_mut(g as usize) else {
            return;
        };
        let Some(i) = gr.entered.take() else { return };
        gr.offmouse = i;
        let l = gr.buttons.get(&i).map_or(0, |b| b.leave);
        self.enter(l, FrameKind::Button);
    }

    fn advance(&self) -> bool {
        self.input.held & keys::ALT == 0 && self.input.click
            || self.input.wheel < 0
            || self.input.held & keys::ALT == 0 && self.input.keys & (keys::ENTER | keys::SPACE) != 0
    }

    fn unblock(&mut self) -> bool {
        let reading = matches!(self.state.block, Block::Text { .. } | Block::Click);
        let free = self.unblocked();
        // The icon goes away with the text that was read.
        if free && reading {
            self.set_waiting(false)
        }
        free
    }
    fn set_waiting(&mut self, on: bool) {
        let t = &mut self.state.text;
        (t.waiting, t.icon) = (on, on)
    }

    fn unblocked(&mut self) -> bool {
        let now = self.state.now;
        let skip = self.skipping();
        let adv = self.advance();
        let free = match self.state.block.clone() {
            Block::None => true,
            Block::Time { until, skip: s } => now >= until || self.fast() || s && (adv || skip),
            Block::Actions => {
                if adv || skip {
                    (0..8)
                        .filter(|n| self.state.actions[*n].mode != 3)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .for_each(|n| self.finish_action(n))
                }
                self.state.actions.iter().all(|a| a.mode == 0 || a.mode == 3)
            }
            Block::Effect => {
                if self.fast() || self.input.click && self.fx.is_some_and(|f| f.click) {
                    self.fx = None
                }
                self.fx.is_none()
            }
            Block::Text { stop } => {
                let t = &mut self.state.text;
                if t.done_at.is_none() && (adv || skip || now >= t.start + t.dur as u64) {
                    t.done_at = Some(now);
                    (t.waiting, t.icon) = (stop, stop);
                    if self.input.click || self.input.keys & keys::ENTER != 0 {
                        self.state.icon_at = now
                    }
                    !stop || skip
                } else if let Some(d) = t.done_at {
                    let wait = self.system.config[AUTO_SPEED].max(0) as u64 * t.units() + 500;
                    !stop || adv || skip || self.auto && now >= d + wait && !self.sounding(Bus::Voice, -1)
                } else {
                    false
                }
            }
            Block::Click => {
                adv || skip
                    || self.auto
                        && !self.sounding(Bus::Voice, -1)
                        && self.state.text.done_at.is_none_or(|d| {
                            now >= d
                                + 500
                                + self.system.config[AUTO_SPEED].max(0) as u64 * self.state.text.units()
                        })
            }
            Block::Select => {
                self.state.choices_off = false;
                let (was, [over, leave, decide]) = (self.state.select_hover, self.state.select_proc);
                match self.choose() {
                    Some(l) => {
                        self.previous.clone_from(&self.snapshot);
                        if let Some(pc) = self.tables.label(l) {
                            self.state.vm.pc = pc as usize / 4
                        }
                        self.state.choices.clear();
                        // The script's own handler runs before the chosen branch.
                        self.state.block = Block::None;
                        self.enter(decide, FrameKind::Call);
                        self.notify(NOTICE_CHOICE, 1);
                        true
                    }
                    None => {
                        let new = self.state.select_hover;
                        if new != was {
                            if new.is_some() {
                                self.enter(over, FrameKind::Button)
                            }
                            if was.is_some() {
                                self.enter(leave, FrameKind::Button)
                            }
                        }
                        false
                    }
                }
            }
            Block::Action(n) => {
                if adv || skip {
                    self.finish_action(n)
                }
                self.state.actions[n].mode == 0
            }
            Block::Sound(b, c) => skip || adv || !self.sounding(b, c),
            Block::Sprite(i) => skip || adv || self.movies.get(&i).is_none_or(|m| m.ended),
            Block::Movie => {
                let end = adv || skip || self.movies.get(&-1).is_none_or(|m| m.ended);
                if end {
                    self.close_movie(-1)
                }
                end
            }
        };
        if free {
            self.state.block = Block::None
        }
        free
    }
    fn open_movie(&mut self, key: i32, name: &str, looped: bool) -> bool {
        let input = match self.assets.locate(&format!("{name}.MPG")) {
            Some((p, start, len)) => MovieInput {
                path: p.to_path_buf(),
                start,
                len,
            },
            // The game also ships the same movies as WMV, which is not needed.
            None => match MovieInput::file(
                self.dir
                    .join("movie")
                    .join(format!("{}.mpg", name.to_ascii_lowercase())),
            ) {
                Ok(i) => i,
                Err(_) => return false,
            },
        };
        match Movie::open(&input, self.state.now, looped, key < 0) {
            Ok(m) => {
                self.movies.insert(key, m);
                self.events.push(Event::MovieAudio(input, looped));
                true
            }
            Err(e) => {
                eprintln!("movie {name} skipped: {e}");
                false
            }
        }
    }
    fn close_movie(&mut self, key: i32) {
        if self.movies.remove(&key).is_some() {
            self.events.push(Event::MovieStop)
        }
    }

    fn choose(&mut self) -> Option<i32> {
        if self.state.select_lock {
            return None;
        }
        let src = self.source(self.state.select[0]);
        let (w, h) = src.and_then(|s| self.info(&s)).map_or((400, 48), |i| (i.2, i.3));
        let n = self.state.choices.len();
        // The arrow keys put the pointer on a choice.
        if self.input.keys & (keys::UP | keys::DOWN) != 0 && n > 0 {
            let k = (self.state.select_key + if self.input.keys & keys::UP != 0 { -1 } else { 1 })
                .clamp(0, n as i32 - 1);
            self.state.select_key = k;
            let c = &self.state.choices[k as usize];
            self.input.mouse = (c.x + w / 2, c.y + h / 2);
            self.events
                .push(Event::Pointer(self.input.mouse.0, self.input.mouse.1));
        }
        let (mx, my) = self.input.mouse;
        let hit = self
            .state
            .choices
            .iter()
            .position(|c| c.flags & 2 != 0 && mx >= c.x && mx < c.x + w && my >= c.y && my < c.y + h);
        self.state.select_hover = hit;
        let key = self.input.keys & (keys::ENTER | keys::SPACE) != 0;
        let i = if self.input.click || key { hit } else { None }?;
        self.ext.chosen = i as i32;
        Some(self.state.choices[i].label)
    }

    fn button_visible(&self, g: usize, i: i32) -> Option<[i32; 4]> {
        let s = self
            .state
            .sprites
            .get(&(BTN_SLOT + g as i32 * 128 + i))
            .filter(|s| s.visible)?;
        let (w, h) = self.cell_size(s)?;
        let (x, y) = (
            s.x + s.ox + (s.act.x + s.anim_off.x) as i32,
            s.y + s.oy + (s.act.y + s.anim_off.y) as i32,
        );
        Some([x, y, x + w, y + h])
    }
    /// The button of a group under the pointer. A disabled one covers those behind it.
    fn pointed(&self, g: usize) -> Option<i32> {
        let (mx, my) = self.input.mouse;
        if mx < 0 || my < 0 {
            return None;
        }
        let hits = self.state.groups[g].buttons.iter().filter(|(i, _)| {
            self.button_visible(g, **i)
                .is_some_and(|r| mx >= r[0] && my >= r[1] && mx < r[2] && my < r[3])
        });
        hits.min_by_key(|(i, _)| self.state.sprites[&(BTN_SLOT + g as i32 * 128 + **i)].z)
            .filter(|(_, b)| b.enabled)
            .map(|(i, _)| *i)
    }
    /// Cell of a picture; only files have to be loaded for this.
    fn source_size(&self, s: &Source) -> Option<(i32, i32)> {
        match s {
            &Source::Solid(w, h, _)
            | &Source::Raw(w, h, _)
            | &Source::Text {
                width: w, height: h, ..
            } => Some((w as i32, h as i32)),
            Source::Filter(b, _) => self.source_size(b),
            _ => self.cache.peek(s).map(|f| f.cell()),
        }
    }
    fn cell_size(&self, s: &Sprite) -> Option<(i32, i32)> {
        if let Some(r) = s.rect {
            return Some((r[2] - r[0], r[3] - r[1]));
        }
        self.source_size(&s.src)
    }

    /// Takes the reactions of all buttons. Returns true if shortcuts have to wait.
    fn buttons(&mut self) -> bool {
        // Handlers to run; the last one runs first.
        let (mut handlers, mut busy) = (vec![], false);
        for g in 0..self.state.groups.len() {
            let now = self.state.now;
            let gr = &self.state.groups[g];
            // A locked group does not notice the cursor leaving either.
            if !gr.active || gr.lock_until.is_some_and(|t| now < t) {
                continue;
            }
            let mut done = None;
            if let Some((i, sound)) = gr.down {
                // A pressed button acts when its sound has ended.
                match sound {
                    None => self.press(g, i),
                    Some(t) if now >= t => {
                        done = Some(i);
                        self.state.groups[g].down = None
                    }
                    _ => {}
                }
            } else {
                let hit = self.pointed(g);
                let gr = &mut self.state.groups[g];
                let new = std::mem::replace(&mut gr.hover, hit) != hit;
                for (i, b) in gr.buttons.iter_mut().filter(|(_, b)| b.enabled) {
                    b.look = (hit == Some(*i)) as i32
                }
                if let Some(i) = hit {
                    let again = gr.buttons[&i].flags & 3 == 2 && self.ext.repeat & keys::LEFT_BUTTON != 0;
                    if self.input.click && gr.buttons[&i].flags & 3 != 0 || again {
                        self.press(g, i)
                    } else if new {
                        // Several of these may sound at once.
                        let (se, ch) = (gr.se[0], HOVER_SOUND + g as i32 * 8);
                        let ch = (ch..ch + 5).find(|c| !self.sounding(Bus::Se, *c)).unwrap_or(ch);
                        self.play(Bus::Se, ch, &self.name(se), Playing::default(), 0);
                    }
                }
            }
            if self.state.groups[g].down.is_some() {
                // Nothing else gets to see the keys meanwhile.
                busy = true;
                (
                    self.input.click,
                    self.input.right,
                    self.input.keys,
                    self.input.held,
                    self.input.ctrl,
                ) = (false, false, 0, 0, false);
                continue;
            }
            let hurry = self.skipping() || self.advance();
            let gr = &mut self.state.groups[g];
            if let Some(i) = done {
                busy = true;
                let click = gr.buttons.get(&i).map_or(0, |b| b.click);
                if click != 0 {
                    gr.pushed = i;
                    handlers.push(click);
                    if !hurry {
                        self.state.locked = now + 100
                    }
                    // A click also counts as leaving the button, which happens first.
                    if let Some(h) = gr.entered.take() {
                        gr.offmouse = h;
                        if let Some(b) = gr.buttons.get(&h) {
                            handlers.push(b.leave)
                        }
                    }
                }
            } else if let Some(h) = gr.entered {
                // Going from one button straight to another leaves the first one now and enters the second one next time.
                if gr.hover != Some(h) {
                    if let Some(b) = gr.buttons.get(&h) {
                        handlers.push(b.leave)
                    }
                    (gr.offmouse, gr.entered) = (h, None);
                    if gr.hover.is_none() && !hurry {
                        self.state.locked = now + 50
                    }
                }
            } else if let Some(h) = gr.hover
                && gr.buttons[&h].over != 0
            {
                handlers.push(gr.buttons[&h].over);
                (gr.onmouse, gr.entered) = (h, Some(h));
                if !hurry {
                    self.state.locked = now + 50
                }
            }
        }
        for l in handlers {
            self.enter(l, FrameKind::Button)
        }
        busy
    }
    fn press(&mut self, g: usize, i: i32) {
        let (se, ch) = (self.state.groups[g].se[1], HOVER_SOUND + g as i32 * 8 + 5);
        self.stop(Bus::Se, ch, 0);
        self.play(Bus::Se, ch, &self.name(se), Playing::default(), 0);
        let end = self.state.sounds.get(&(Bus::Se, ch)).map_or(0, |p| p.until);
        let gr = &mut self.state.groups[g];
        gr.down = Some((i, Some(end)));
        if let Some(b) = gr.buttons.get_mut(&i).filter(|b| b.enabled) {
            b.look = 2
        }
    }

    /// Brings the look of the buttons up to date with what the script just did.
    fn dress_buttons(&mut self) {
        for (k, on) in [(0, self.skip), (2, self.auto)] {
            if let Some((g, i)) = self.state.linked[k]
                && let Some(b) = self.state.groups.get_mut(g).and_then(|g| g.buttons.get_mut(&i))
            {
                b.toggle = on as i32
            }
        }
        // The plate behind the speaker's name, which replays the voice if there is one.
        if self.state.text.visible {
            let (named, voiced) = (
                !self.state.text.name.is_empty(),
                !self.state.text.voice.is_empty(),
            );
            if let Some((g, i)) = self.state.linked[3]
                && let Some(s) = self.button(g as i32, i)
            {
                s.visible = named
            }
            if let Some((g, i)) = self.state.linked[1] {
                if !named {
                    if let Some(s) = self.button(g as i32, i) {
                        s.visible = false
                    }
                } else if let Some(b) = self.state.groups[g].buttons.get_mut(&i) {
                    (b.enabled, b.toggle) = (voiced, !voiced as i32)
                }
            }
        }
        for g in 0..self.state.groups.len() {
            for (&i, b) in &self.state.groups[g].buttons {
                if let Some(s) = self.state.sprites.get_mut(&(BTN_SLOT + g as i32 * 128 + i)) {
                    s.cell.1 = b.toggle * 3 + b.look
                }
            }
        }
    }

    /// Script-defined shortcuts. Slots have a fixed meaning in the original runtime.
    /// Runs the handler of a shortcut. Returns true if there was one.
    fn system_buttons(&mut self) -> bool {
        let i = &self.input;
        let key = |b: u32| i.keys >> b & 1 != 0;
        let pressed = |slot: i32| match slot {
            0 => i.right,
            1 => i.wheel > 0,
            2 => i.wheel < 0,
            3 => i.click,
            4..=15 => key(slot as u32 + 7),   // F1..=F12
            16 => key(0),                     // Esc
            17..=20 => key(slot as u32 - 10), // up, down, left, right
            _ => false,
        };
        // Not while another key is held down.
        if self.ext.on != 0 {
            return false;
        }
        let hit = self
            .state
            .sys_btn
            .iter()
            .find(|(k, v)| v.1 && pressed(**k))
            .map(|(_, v)| v.0);
        let Some(l) = hit.filter(|l| *l != 0) else {
            return false;
        };
        if !(self.skipping() || self.advance()) {
            self.state.locked = self.state.now + 50
        }
        self.enter(l, FrameKind::Button);
        true
    }

    fn animate(&mut self) {
        let now = self.state.now;
        self.follow_voices();
        let duck = self.system.duck[0] != 0 && self.system.duck[2] != 0 && self.sounding(Bus::Voice, -1);
        if duck != self.ducked {
            self.ducked = duck;
            self.push_volumes()
        }
        self.fade_volumes();
        for s in self.state.sprites.values_mut() {
            s.act = Offset::default();
            let at = (s.x + s.ox, s.y + s.oy);
            if let Some(a) = &mut s.anim
                && !s.anim_pending
            {
                s.anim_off = a.update(now, at)
            }
            if s.wave.as_ref().is_some_and(|w| w.at(now).is_none()) {
                s.wave = None
            }
            if s.shake
                .as_ref()
                .is_some_and(|k| k.dur >= 0 && now >= k.start + k.dur as u64)
            {
                s.shake = None
            }
            if !s.closing && s.trans.as_ref().is_some_and(|t| now >= t.start + t.dur as u64) {
                s.trans = None
            }
        }
        self.state
            .sprites
            .retain(|_, s| !(s.closing && s.trans.as_ref().is_none_or(|t| now >= t.start + t.dur as u64)));
        if self
            .state
            .shake
            .as_ref()
            .is_some_and(|k| k.dur >= 0 && now >= k.start + k.dur as u64)
        {
            self.state.shake = None
        }
        if self.state.flash.is_some_and(|(_, s, d)| now >= s + d as u64) {
            self.state.flash = None
        }
        if self.state.raster.as_ref().is_some_and(|r| r.1.at(now).is_none()) {
            self.state.raster = None
        }
        for w in &mut self.state.weather {
            if w.as_ref().is_some_and(|w| w.over(now)) {
                *w = None
            }
        }
        for n in 0..8 {
            self.update_action(n)
        }
        self.follow_parents();
        let t = &self.state.text;
        let on = if !t.visible || t.body.is_empty() {
            0
        } else if self.skip {
            2
        } else if !t.icon {
            0
        } else if self.auto {
            3
        } else {
            1
        };
        for i in 1..=3 {
            let Some((src, visible)) = self
                .state
                .sprites
                .get(&(BASE_SLOT + i))
                .map(|s| (s.src.clone(), i == on))
            else {
                continue;
            };
            // The pictures of an icon lie side by side.
            let count = if visible {
                self.cache
                    .get(&self.assets, &src)
                    .map_or(1, |s| s.img.width as i32 / s.cell().0.max(1))
                    .max(1)
            } else {
                1
            };
            let frame =
                now.saturating_sub(self.state.icon_at) / self.state.icon_ms[i as usize - 1].max(1) as u64;
            let s = self.state.sprites.get_mut(&(BASE_SLOT + i)).unwrap();
            (s.visible, s.cell) = (visible, ((frame % count as u64) as i32, 0));
        }
    }

    fn update_action(&mut self, n: usize) {
        let now = self.state.now;
        if self.state.actions[n].mode == 0 {
            return;
        }
        let a = self.state.actions[n].clone();
        let t = now.saturating_sub(a.start);
        let mut end = 0u64;
        for (&line, secs) in &a.lines {
            let mut at = 0u64;
            for (i, s) in secs.iter().enumerate() {
                let (s0, s1) = (at, at + s.dur as u64);
                at = s1;
                if t < s0 || a.done.contains(&(line, i)) {
                    continue;
                }
                if s.kind == 9 && !a.done.contains(&(line, 100 + i)) {
                    // Sounds start with their section.
                    self.state.actions[n].done.push((line, 100 + i));
                    if let Some((file, name, kind)) = self.state.loaded.get(&s.target).cloned() {
                        self.effect(
                            s.target,
                            file,
                            &name,
                            s.p[0] & 1 | if s.p[1] != 0 { 4 } else { 0 },
                            s.p[1],
                            kind,
                        )
                    }
                }
                if t >= s1 {
                    self.apply(s, 1.0, true);
                    self.state.actions[n].done.push((line, i));
                } else {
                    self.apply(s, (t - s0) as f32 / s.dur.max(1) as f32, false);
                }
            }
            end = end.max(at);
        }
        if t >= end {
            let ac = &mut self.state.actions[n];
            if a.mode == 3 && a.loops != 1 && end > 0 {
                (ac.start, ac.loops) = (now, if a.loops > 0 { a.loops - 1 } else { a.loops });
                ac.done.clear();
            } else {
                *ac = Action::default()
            }
        }
    }
    fn finish_action(&mut self, n: usize) {
        let a = std::mem::take(&mut self.state.actions[n]);
        if a.mode == 0 {
            return;
        }
        for (&l, secs) in &a.lines {
            for (i, s) in secs.iter().enumerate() {
                if !a.done.contains(&(l, i)) {
                    self.apply(s, 1.0, true)
                }
            }
        }
    }
    fn apply(&mut self, s: &Section, t: f32, commit: bool) {
        let p = s.p;
        let jitter = (self.random() % 2001) as f32 / 1000.0 - 1.0;
        let jitter2 = (self.random() % 2001) as f32 / 1000.0 - 1.0;
        if s.kind == 9 {
            return;
        }
        let slot = self.slot(s.target);
        let whole = self
            .state
            .sprites
            .get(&slot)
            .and_then(|s| self.cache.peek(&s.src))
            .map_or((0, 0), |f| f.cell());
        let width = self
            .state
            .sprites
            .get(&slot)
            .and_then(|s| self.cell_size(s))
            .map_or(0, |c| c.0);
        let Some(sp) = self.state.sprites.get_mut(&slot) else {
            return;
        };
        let mut o = Offset::default();
        let k = match s.kind {
            6 => ease(p[1] as u8, t),
            7 => ease(2, t),
            8 => ease(1, t),
            13 | 14 | 16 => ease(p[0] as u8, t),
            18 | 19 => ease(p[9] as u8, t),
            15 => ease(3, t),
            _ => t,
        };
        match s.kind {
            0 | 7 | 8 | 15 => (o.x, o.y) = (p[0] as f32 * k, p[1] as f32 * k),
            1 if !commit => {
                let a = p[1] as f32 * (1.0 - t);
                o.rough = true;
                if p[0] != 0 {
                    o.x = a * jitter
                }
                if p[0] != 1 {
                    o.y = a * jitter2
                }
            }
            2 => o.alpha = p[0] as f32 * k,
            4 => o.rot = p[2] as f32 * k,
            5 => o.scale = p[0] as f32 / 100.0 * k,
            6 => o.x = (Self::pos_x(p[0], width) - sp.x) as f32 * k,
            10 => {
                // One pixel per interval in a straight line.
                let (x, y) = (p[0] as f32, p[1] as f32);
                let len = x.hypot(y);
                if len > 0.0 {
                    let d = (t * s.dur as f32 / p[2].max(1) as f32).floor().min(len) / len;
                    (o.x, o.y) = ((x * d).trunc(), (y * d).trunc())
                }
            }
            11 => {
                sp.cell = (p[0], p[1]);
                sp.rect = None;
                return;
            }
            12 => {
                sp.rect = Some([p[0], p[1], p[0].saturating_add(p[2]), p[1].saturating_add(p[3])]);
                return;
            }
            16 => {
                let r = sp.rect.unwrap_or([
                    sp.cell.0 * whole.0,
                    sp.cell.1 * whole.1,
                    (sp.cell.0 + 1) * whole.0,
                    (sp.cell.1 + 1) * whole.1,
                ]);
                let r = std::array::from_fn(|i| r[i] + (p[1 + i] as f32 * k).round() as i32);
                if commit {
                    sp.rect = Some(r)
                } else {
                    sp.act.rect = Some(r)
                }
                return;
            }
            17 => {
                for (o, p) in o.color.iter_mut().zip(p) {
                    *o = p as f32 * k
                }
            }
            18 | 19 => {
                let c = crate::anim::Orbit {
                    at: [p[0], p[1], p[2], p[3]],
                    delta: [p[4], p[5], p[6], p[7]],
                };
                if !commit || s.kind == 18 {
                    (o.x, o.y) = c.point(k)
                }
            }
            13 => o.scale = p[1] as f32 / 100.0 * k,
            14 => o.rot = p[3] as f32 * k,
            _ => return,
        }
        if commit {
            sp.x += o.x.round() as i32;
            sp.y += o.y.round() as i32;
            sp.scale += o.scale;
            sp.rot[2] += o.rot as i32;
            let a = ((sp.color >> 24) as f32 + o.alpha).round().clamp(0.0, 255.0) as u32;
            sp.color = tinted(sp.color & 0xff_ffff | a << 24, o.color);
        } else {
            sp.act.add(&o, 1.0)
        }
    }

    /// Children keep their place relative to the centre of the sprite they belong to.
    fn follow_parents(&mut self) {
        let v: Vec<(i32, Relation)> = self
            .state
            .sprites
            .iter()
            .filter_map(|(k, s)| Some((*k, s.rel.clone()?)))
            .collect();
        for (k, r) in v {
            let Some((p, (pw, ph))) = self
                .state
                .sprites
                .get(&r.parent)
                .and_then(|p| Some((p.clone(), self.cell_size(p)?)))
            else {
                continue;
            };
            let Some((w, h)) = self.state.sprites.get(&k).and_then(|s| self.cell_size(s)) else {
                continue;
            };
            let scale = p.scale + p.act.scale + p.anim_off.scale;
            let place = |at: f32, size: i32, own: i32, off: i32| {
                let d = (size / 2 - own / 2 - off) as f32;
                (at + d - d * scale) as i32
            };
            let x = (p.x + p.ox) as f32 + p.act.x + p.anim_off.x;
            let y = (p.y + p.oy) as f32 + p.act.y + p.anim_off.y;
            let alpha = p.act.alpha + p.anim_off.alpha;
            let s = self.state.sprites.get_mut(&k).unwrap();
            (s.x, s.y, s.depth) = (place(x, pw, w, s.ox), place(y, ph, h, s.oy), p.depth);
            s.scale = scale + r.scale;
            s.rot = std::array::from_fn(|i| p.rot[i] + r.rot[i]);
            s.rot[2] += (p.act.rot + p.anim_off.rot) as i32;
            s.color = (0..4).fold(0, |c, i| {
                let sh = 24 - 8 * i;
                let v = (p.color >> sh & 255) as i32 + r.color[i] + if i == 0 { alpha as i32 } else { 0 };
                c | (v.clamp(0, 255) as u32) << sh
            });
        }
    }

    fn random(&mut self) -> u32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 33) as u32
    }
    fn jitter(&mut self, s: &Shake) -> (i32, i32) {
        let k = if s.dur > 0 {
            1.0 - (self.state.now.saturating_sub(s.start)) as f32 / s.dur as f32
        } else {
            1.0
        };
        let a = ((s.amp * 2) as f32 * k.max(0.0)) as i32;
        if a < 1 {
            return (0, 0);
        }
        let (x, y) = (
            (self.random() as i32 & 0xffff) % a - a / 2,
            (self.random() as i32 & 0xffff) % a - a / 2,
        );
        match s.kind {
            0 => (0, y),
            1 => (x, 0),
            _ => (x, y),
        }
    }

    /// Renders the current state into an XRGB buffer.
    pub fn render(&mut self, out: &mut [u32]) {
        self.frame();
        out.copy_from_slice(&self.last_pixels());
    }
    fn last_pixels(&self) -> Pixels {
        self.last.1.get_or_init(|| self.last.0.pixels()).clone()
    }
    /// The current picture. It is the same one as before unless something changed.
    pub fn frame(&mut self) -> Arc<Frame> {
        // The scenes that a jump passes over are not seen.
        if !self.fast() {
            let new = self.compose();
            if new != *self.last.0 {
                self.last = (Arc::new(new), OnceLock::new())
            }
        }
        self.last.0.clone()
    }
    fn compose(&mut self) -> Frame {
        let mut out = Frame::default();
        let now = self.state.now;
        for (k, m) in &mut self.movies {
            if m.advance(now) {
                self.cache.set_movie(*k, m.size, &mut m.frame)
            }
        }
        if self.movies.contains_key(&-1) {
            let d = Draw::image(Source::Movie(-1), 0.0, 0.0);
            out.draw(&self.assets, &mut self.cache, &[d]);
            return out;
        }
        let global = self.state.shake.clone().map_or((0, 0), |s| self.jitter(&s));
        let mut order: Vec<(i32, i32)> = self
            .state
            .sprites
            .iter()
            .filter(|(_, s)| s.visible)
            .map(|(k, s)| (s.z, *k))
            .collect();
        order.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut draws = Vec::with_capacity(order.len() + 8);
        // What is not a sprite has its place between them, too: the depth, the part, and what it comes before.
        let mut parts: Vec<(i32, fn(&mut Self, &mut Frame), Option<usize>)> = vec![
            (TEXT_DRAW_Z, Self::draw_text, None),
            (self.state.select_z, Self::draw_choices, None),
        ];
        if let Some(v) = &self.hist_view {
            parts.push((v.z, Self::draw_history, None))
        }
        if let Some(p) = &self.state.preview {
            parts.push((p.z, Self::draw_preview, None))
        }
        parts.sort_by_key(|p| std::cmp::Reverse(p.0));
        let mut flakes: std::iter::Peekable<_> = self.flakes().into_iter().peekable();
        let ripple = self
            .state
            .raster
            .as_ref()
            .and_then(|(a, w)| Some((SPRITE_Z + self.state.priority - a[0], w.at(now)?)));
        let mut behind = 0;
        for (z, k) in order {
            while flakes.peek().is_some_and(|f| f.0 >= z) {
                draws.push(flakes.next().unwrap().1)
            }
            if ripple.is_some_and(|r| z >= r.0) {
                behind = draws.len()
                    + 1
                    + self.state.sprites[&k]
                        .trans
                        .as_ref()
                        .is_some_and(|t| t.from.is_some()) as usize
            }
            parts
                .iter_mut()
                .filter(|p| p.2.is_none() && z < p.0)
                .for_each(|p| p.2 = Some(draws.len()));
            let own = self.state.sprites[&k]
                .shake
                .clone()
                .map_or((0, 0), |s| self.jitter(&s));
            let s = &self.state.sprites[&k];
            let g = if s.locked || k >= BTN_SLOT || k == BASE_SLOT {
                (0, 0)
            } else {
                global
            };
            let (a, b) = (&s.act, &s.anim_off);
            // Shaking is meant to be rough, and the waiting icons go from one place to the next at once.
            let shaken = (BASE_SLOT + 1..=BASE_SLOT + 3).contains(&k)
                || s.shake.is_some()
                || a.rough
                || self.state.shake.is_some() && !(s.locked || k >= BTN_SLOT || k == BASE_SLOT);
            let mut d = Draw {
                id: if shaken { 0 } else { (k as i64 + 1) * 2 },
                src: s
                    .filters
                    .iter()
                    .fold(s.src.clone(), |b, k| Source::Filter(Box::new(b), *k)),
                x: (s.x + s.ox + own.0 + g.0) as f32 + a.x + b.x,
                y: (s.y + s.oy + own.1 + g.1) as f32 + a.y + b.y,
                scale: s.scale + a.scale + b.scale,
                rot: (s.rot[2] as f32 + a.rot + b.rot).to_radians(),
                color: 0,
                cell: b.cell.map_or(s.cell, |c| (s.cell.0 + c.0, s.cell.1 + c.1)),
                rect: a.rect.or(b.rect).or(s.rect),
                blend: s.blend,
                wave: s.wave.as_ref().and_then(|w| w.at(now)),
            };
            let alpha = ((s.color >> 24) as f32 + a.alpha + b.alpha).clamp(0.0, 255.0);
            let color = tinted(s.color, std::array::from_fn(|i| a.color[i] + b.color[i]));
            let with = |a: f32| color & 0xff_ffff | (a.round() as u32) << 24;
            if let Some(t) = &s.trans {
                let p = ((now.saturating_sub(t.start)) as f32 / t.dur.max(1) as f32).min(1.0);
                if s.closing {
                    d.color = with(alpha * (1.0 - p));
                } else {
                    if let Some(f) = &t.from {
                        draws.push(Draw {
                            id: d.id | (d.id != 0) as i64,
                            src: f.clone(),
                            color: with(alpha),
                            ..d.clone()
                        })
                    }
                    d.color = with(alpha * p);
                }
            } else {
                d.color = with(alpha)
            }
            draws.push(d);
        }
        draws.extend(flakes.map(|f| f.1));
        let end = draws.len();
        let mut rest = draws.split_off(parts[0].2.unwrap_or(end));
        if let Some((_, w)) = ripple {
            let near = draws.split_off(behind.min(draws.len()));
            out.draw(&self.assets, &mut self.cache, &draws);
            out.layers.push(Layer::Ripple(w));
            out.draw(&self.assets, &mut self.cache, &near);
        } else {
            out.draw(&self.assets, &mut self.cache, &draws)
        }
        for (i, (_, draw, at)) in parts.iter().enumerate() {
            draw(self, &mut out);
            let next = parts.get(i + 1).map_or(end, |p| p.2.unwrap_or(end));
            let after = rest.split_off(next - at.unwrap_or(end));
            out.draw(&self.assets, &mut self.cache, &rest);
            rest = after;
        }
        self.draw_entry(&mut out);
        if let Some((c, s, d)) = self.state.flash {
            let p = 1.0 - (now - s) as f32 / d.max(1) as f32;
            out.layers.push(Layer::Fill(c, (p * 256.0) as u32));
        }
        if let Some(f) = self.fx
            && let Some(mut from) = self.from.clone()
        {
            let part = ((now - f.start) as f32 / f.dur.max(1) as f32).min(1.0);
            let left = (255.0 * (1.0 - part)) as u32;
            let layer = match f.kind {
                3 => Layer::ClosingBox(from, 1.0 - part),
                5 => Layer::Fade(from, (255.0 * part) as u32),
                6 => {
                    if !f.half && now - f.start > f.dur as u64 / 2 {
                        from = out.pixels();
                        self.from = Some(from.clone());
                        self.fx = Some(Fx { half: true, ..f });
                    }
                    let k = (255.0 * (1.0 - ((part * 256.0).floor() * std::f32::consts::PI / 256.0).sin()))
                        as u32;
                    Layer::Mosaic(from, ((256 - k) >> 1) + 1)
                }
                10.. => match self
                    .cache
                    .get(&self.assets, &Source::File(format!("MASK{:02}", f.kind - 10)))
                {
                    Some(m) => Layer::Rule(from, Shared(m), left),
                    None => return out,
                },
                _ => Layer::Fade(from, left),
            };
            out.layers.push(layer);
        }
        out
    }

    /// Puts the waiting icons behind the last character.
    fn place_icons(&mut self) {
        let Some(f) = self.assets.font(self.state.font_type) else {
            return;
        };
        let t = &self.state.text;
        let (x, y) = layout(&f, &t.body, t.size as f32, t.w, t.h, t.spacing).pen;
        let at = (self.state.icon_mode == 1).then_some((t.x + x, t.y + y + t.spacing + 3));
        for i in 1..=3 {
            if let Some(s) = self.state.sprites.get_mut(&(BASE_SLOT + i)) {
                (s.ox, s.oy) = at.map_or((0, 0), |a| (a.0 - s.x, a.1 - s.y))
            }
        }
    }

    fn draw_text(&mut self, out: &mut Frame) {
        let ink = self.ink();
        let Self {
            state, assets, cache, ..
        } = self;
        let t = &state.text;
        if !t.visible || t.body.is_empty() && t.name.is_empty() && t.page.is_empty() {
            return;
        }
        let Some(f) = assets.font(state.font_type) else {
            return;
        };
        let ruby = assets.font(0);
        let alpha = state.sprites.get(&TEXT_SLOT).map_or(255, |s| {
            ((s.color >> 24) as f32 + s.act.alpha).clamp(0.0, 255.0) as u32
        });
        let size = t.size.max(8) as f32;
        if t.novel && t.above > 0 {
            let p = layout(&f, &t.page[..t.above.min(t.page.len())], size, t.w, 0, t.spacing);
            out.text(
                cache,
                &f,
                ruby.as_ref(),
                &p.glyphs,
                (t.page_at[0] + 1, t.page_at[1] + 1),
                ink,
                alpha,
                None,
            );
        }
        let ink = t.tint.map_or(ink, |(fg, edge)| Ink {
            fg,
            edge: edge | 0xff00_0000,
            ..ink
        });
        let body = layout(&f, &t.body, size, t.w, t.h, t.spacing);
        let reveal = (t.done_at.is_none() && t.dur > 0).then(|| {
            let part = (state.now.saturating_sub(t.start) as f32 / t.dur as f32).min(1.0);
            Reveal {
                at: (part * (t.length + 64) as f32) as i32,
                x: t.x,
                y: t.y,
                width: (t.w + t.size + 3) & !3,
                step: if t.body.windows(8).any(|w| w == b"<center>") {
                    t.h
                } else {
                    body.step
                },
            }
        });
        out.text(
            cache,
            &f,
            ruby.as_ref(),
            &body.glyphs,
            (t.x + 1, t.y + 1),
            ink,
            alpha,
            reveal,
        );
        let name = layout(&f, &t.name, size, 0, 0, 0);
        out.text(
            cache,
            &f,
            ruby.as_ref(),
            &name.glyphs,
            (t.nx + 1, t.ny + 1),
            ink,
            alpha,
            None,
        );
    }

    fn draw_choices(&mut self, out: &mut Frame) {
        if self.state.choices.is_empty() || self.state.choices_off {
            return;
        }
        let Some(src) = self.source(self.state.select[0]) else {
            return;
        };
        let Some((_, _, w, h)) = self.info(&src) else {
            return;
        };
        let (mut draws, ink, font) = (vec![], self.ink(), self.state.font_type);
        let size = self.state.font_size.max(8);
        for (i, c) in self.state.choices.iter().enumerate() {
            let on = self.state.select_hover == Some(i);
            // The text takes the colour too; one that cannot be chosen is half transparent.
            let color = self.state.select[if on { 2 } else { 1 }] as u32 | 0xff00_0000;
            let (color, inner) = if c.flags & 2 == 0 {
                (color & 0xff_ffff | 0x7f00_0000, 0x7fff_ffff)
            } else {
                (color, color)
            };
            draws.push(Draw {
                color,
                cell: (0, c.cell + on as i32),
                ..Draw::image(src.clone(), c.x as f32, c.y as f32)
            });
            let t = self.text(c.text);
            let Some((_, tw, th)) = self.assets.font(font).map(|f| crate::font::label(&f, &t, size)) else {
                continue;
            };
            let label = Source::Text {
                text: t,
                size: size as u32,
                color: ink.fg,
                edge: ink.edge,
                effect: ink.effect,
                font,
                width: tw as u32,
                height: th as u32,
            };
            draws.push(Draw {
                color: inner,
                ..Draw::image(
                    label,
                    (c.x + (w >> 1) - (tw >> 1)) as f32,
                    (c.y + (h >> 1) - (th >> 1)) as f32,
                )
            });
        }
        out.draw(&self.assets, &mut self.cache, &draws);
    }

    // ---- script ---------------------------------------------------------------------------
    fn run(&mut self) {
        self.yielded = false;
        for _ in 0..2_000_000 {
            if let Some(l) = self.state.scene_skip
                && self
                    .tables
                    .label(l)
                    .is_some_and(|p| p as usize / 4 == self.state.vm.pc)
            {
                self.state.scene_skip = None
            }
            match self.state.vm.step(&self.tables) {
                Step::Next => {}
                Step::Syscall(c, f) => {
                    self.syscall(c, f);
                    if self.state.block != Block::None || self.yielded || self.quit {
                        return;
                    }
                }
                Step::Returned(k) => {
                    let b = self.state.vm.frames.pop().map(|f| f.block).unwrap_or_default();
                    if k != FrameKind::Call {
                        self.state.block = b;
                        return;
                    }
                }
                // The script goes on behind this, as it does when returning to the title.
                Step::Reset => {
                    self.flush();
                    self.reset()
                }
                Step::Restart => {
                    self.reset();
                    self.state.vm.pc = self.tables.entry() as usize / 4;
                    self.state.sys_btn.clear();
                    return;
                }
                Step::End => {
                    self.quit = true;
                    self.events.push(Event::Quit);
                    return;
                }
                Step::Fault(m) => {
                    self.fault = Some(m);
                    return;
                }
            }
        }
        self.fault = Some(format!("script did not yield near word {}", self.state.vm.pc));
    }

    fn args<const N: usize>(&mut self) -> [i32; N] {
        std::array::from_fn(|_| self.state.vm.pop())
    }
    fn ret(&mut self, v: i32) {
        self.state.vm.set_ret(v)
    }

    fn text_length(&self, body: &[u8]) -> i32 {
        let t = &self.state.text;
        self.assets.font(self.state.font_type).map_or(0, |f| {
            layout(&f, body, t.size.max(8) as f32, t.w, t.h, t.spacing).length
        }) + 64
    }
    /// `timed` functions take the display time as another argument.
    fn begin_text(&mut self, stop: bool, timed: bool, keep: bool) {
        let [voice, name, text] = self.args();
        let speed = if timed { self.args::<1>()[0] } else { 0 };
        self.thumb = None;
        let body = self.expand(&self.text(text));
        let name = if name == NONE {
            vec![]
        } else {
            self.expand(&self.name_or_text(name))
        };
        let seen = self.mark_read(text);
        self.state.text.seen = seen;
        if self.skip && !seen && self.system.config[SKIP_UNREAD] == 0 {
            self.skip = false;
            self.notify(NOTICE_SKIP, 0);
        }
        let vn = self.name(voice);
        if !vn.is_empty() {
            self.stop(Bus::Voice, -1, 0);
            self.voice(0, voice, 0, 0);
        } else if self.system.voice_cut != 0 {
            self.stop(Bus::Voice, -1, 0)
        }
        self.state.save_text.clone_from(&body);
        if keep {
            self.history.push_back(History {
                name: name.clone(),
                text: body.clone(),
                voice: vn.clone(),
            });
            if self.history.len() > 128 {
                self.history.pop_front();
            }
        }
        let length = self.text_length(&body);
        let now = self.state.now;
        let tint = self
            .ext
            .colors
            .iter()
            .flatten()
            .find(|c| !name.is_empty() && c.0 == name)
            .map(|c| (c.1 | 0xff00_0000, c.2));
        if self.state.text.novel {
            self.turn_page(&name, &body)
        }
        let t = &mut self.state.text;
        t.tint = tint;
        (t.body, t.name, t.voice, t.start, t.length, t.done_at) = (body, name, vn, now, length, None);
        t.dur = if speed > 0 {
            speed as u32
        } else {
            (self.system.config[TEXT_SPEED].max(0) as u64 * t.units()) as u32
        };
        self.place_icons();
        self.show_text(true);
        self.flush();
        self.state.block = Block::Text { stop };
    }
    /// Speaker names are text ids, not file ids.
    fn name_or_text(&self, id: i32) -> Vec<u8> {
        self.text(id)
    }
    fn show_text(&mut self, v: bool) {
        self.state.text.visible = v;
        let g = self.state.text.btn_group;
        for (k, s) in self.state.sprites.iter_mut() {
            if *k == BASE_SLOT
                || g.is_some_and(|g| (BTN_SLOT + g * 128..BTN_SLOT + (g + 1) * 128).contains(k))
            {
                s.visible = v
            }
        }
        self.state.queue.retain(|q| q.0 != BASE_SLOT);
    }
    fn add_section(&mut self, kind: u8, n: usize) {
        let line = self.state.vm.pop();
        let target = if kind == 3 { 0 } else { self.state.vm.pop() };
        let mut p = [0; 10];
        p.iter_mut().take(n).for_each(|p| *p = self.state.vm.pop());
        let dur = self.state.vm.pop().max(1) as u32;
        if kind >= 18 {
            p[9] = self.state.vm.pop()
        }
        let cur = self.state.action_cur;
        if (0..32).contains(&line) {
            self.state.actions[cur]
                .lines
                .entry(line)
                .or_default()
                .push(Section { kind, target, p, dur })
        }
    }
    fn action_index(&self, n: i32) -> Option<usize> {
        if n == -1 {
            Some(self.state.action_cur)
        } else {
            usize::try_from(n).ok().filter(|&n| n < 8)
        }
    }
    fn start_action(&mut self, mode: u8) {
        let [n, time] = self.args();
        let Some(n) = self.action_index(n) else { return };
        let (now, instant) = (self.state.now, !self.effects() || self.fast());
        let a = &mut self.state.actions[n];
        if a.mode != 0 {
            return;
        }
        (a.mode, a.start, a.loops) = (mode, now, if mode == 3 { time } else { 0 });
        a.done.clear();
        if instant && mode != 3 {
            self.finish_action(n)
        } else if mode == 2 {
            self.state.block = Block::Action(n)
        }
    }

    fn syscall(&mut self, c: u8, f: u8) {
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
        let now = self.state.now;
        match (c, f) {
            // text -----------------------------------------------------------------------
            (2, 0) => {
                let [size, x, y, w, h, nx, ny, spacing] = self.args();
                let t = &mut self.state.text;
                // The width is a multiple of four.
                (t.ready, t.size, t.x, t.y, t.w, t.h, t.nx, t.ny, t.spacing) =
                    (true, size, x, y, w.saturating_add(3) & !3, h, nx, ny, spacing);
            }
            (2, 1) => {
                let [i, file, x, y] = self.args();
                let slot = BASE_SLOT + 1 + i.clamp(0, 9);
                if let Some(s) = self.put(slot, file, TEXT_Z - (slot - BASE_SLOT)) {
                    if (x, y) != (NONE, NONE) {
                        (s.x, s.y) = (x, y)
                    }
                }
                self.state.queue.retain(|q| q.0 != slot);
            }
            (2, 2 | 0xf..=0x12) if self.stops_at_unread() && self.end_scene_skip(3) => {}
            (2, 2) => {
                self.checkpoint();
                self.begin_text(true, true, true)
            }
            (2, 0x10) => {
                self.checkpoint();
                self.begin_text(true, false, true)
            }
            // The last one leaves no trace in the history.
            (2, 0xf | 0x11 | 0x12) => {
                self.checkpoint();
                self.begin_text(false, f != 0x11, f != 0x12)
            }
            // The choices disappear and return together with the text.
            (2, 3 | 4) => {
                let _ = self.args::<1>();
                if !self.fast() {
                    self.show_text(f == 4);
                    self.state.choices_off = f == 3;
                    if f == 4 {
                        self.state.text.icon = self.state.text.waiting
                    }
                }
            }
            (2, 5) => {
                let [g] = self.args();
                self.state.text.btn_group = (0..16).contains(&g).then_some(g);
            }
            (2, 8) => {
                let t = &mut self.state.text;
                t.body.clear();
                t.name.clear();
                t.page.clear();
                (t.above, t.used) = (0, 0);
            }
            (2, 9) => {
                let [v] = self.args();
                self.system.config[TEXT_SPEED] = v.clamp(0, 100);
            }
            (2, 0xa) => {
                let v = self.system.config[TEXT_SPEED];
                self.ret(v)
            }
            (2, 0xb) => {
                let [a, keep] = self.args();
                if keep != 0 {
                    self.system.config[WINDOW_ALPHA] = a
                }
                if let Some(s) = self.state.sprites.get_mut(&BASE_SLOT) {
                    s.color = s.color & 0xff_ffff | (a.clamp(0, 255) as u32) << 24
                }
            }
            (2, 0x13) => {
                let [voice, name, text, time] = self.args();
                let more = self.expand(&self.text(text));
                if name != NONE {
                    self.state.text.name = self.expand(&self.text(name))
                }
                let vn = self.name(voice);
                if !vn.is_empty() {
                    self.stop(Bus::Voice, -1, 0);
                    self.voice(0, voice, 0, 0);
                    self.state.text.voice = vn
                }
                // What is already there stays; only the new part appears.
                let speed = self.system.config[TEXT_SPEED].max(0) as u64;
                let had = speed * self.state.text.units();
                self.state.text.body.extend(more);
                self.state.text.length = self.text_length(&self.state.text.body);
                self.place_icons();
                let t = &mut self.state.text;
                t.dur = if time > 0 {
                    time as u32
                } else {
                    (speed * t.units()) as u32
                };
                (t.start, t.done_at) = (now.saturating_sub(had), None);
                self.state.block = Block::Text { stop: false };
            }
            (2, 0xe) => {
                let [i, ms] = self.args();
                if let Some(v) = self.state.icon_ms.get_mut(i.max(0) as usize) {
                    *v = ms
                }
            }
            (2, 0x17) => {
                let [v] = self.args();
                self.system.voice_cut = v
            }
            (2, 0x18) => {
                let v = self.system.voice_cut;
                self.ret(v)
            }
            (2, 0x20) => {
                let [v] = self.args();
                self.state.icon_mode = v
            }
            (2, 0x14) => {
                // Adds a line to the history without showing it.
                let [voice, text, name] = self.args();
                let text = self.expand(&self.text(text));
                self.state.save_text.clone_from(&text);
                let voice = if voice == NONE {
                    String::new()
                } else {
                    self.name(voice)
                };
                let name = self.expand(&self.text(name));
                self.history.push_back(History { name, text, voice });
                if self.history.len() > crate::save::HISTORY_LEN {
                    self.history.pop_front();
                }
            }
            (2, 0x15) => {
                let v = self.state.text.visible as i32;
                self.ret(v)
            }
            (2, 0x16) => {
                let [file, x, y, keep] = self.args();
                if keep == 1 {
                    self.system.config[WINDOW_FILE] = file
                }
                let vis = self.state.text.visible;
                if let Some(s) = self.put(BASE_SLOT, file, TEXT_Z) {
                    if (x, y) != (NONE, NONE) {
                        (s.x, s.y) = (x, y)
                    }
                    s.visible = vis;
                } else {
                    self.remove(BASE_SLOT)
                }
                self.state.queue.retain(|q| q.0 != BASE_SLOT);
            }
            // sprites --------------------------------------------------------------------
            (3, 2) => {
                let [file, i, px, py] = self.args();
                if !(0..128).contains(&i) {
                    return;
                }
                self.remove(i);
                let z = SPRITE_Z + self.state.priority - i;
                let Some(src) = self.source(file) else { return };
                let Some((_, _, w, h)) = self.info(&src) else {
                    return;
                };
                if let Some(s) = self.put(i, file, z) {
                    (s.x, s.y) = (Self::pos_x(px, w), Self::pos_y(py, h))
                }
            }
            (3, 3) => {
                let a = self.args();
                self.sprite_ex(a)
            }
            (3, 4) => {
                let [i, p] = self.args();
                let Some(s) = self.state.sprites.get(&i) else {
                    return;
                };
                let Some((w, h)) = self.cell_size(s) else { return };
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    (s.x, s.y) = (Self::pos_x(p, w), height() as i32 - h)
                }
            }
            (3, 5) => {
                let [i] = self.args();
                if i == -1 {
                    (0..128).for_each(|i| self.remove(i))
                } else {
                    self.remove(i)
                }
            }
            (3, 0xb) => {
                let [i, n] = self.args();
                (i.max(0)..i.saturating_add(n).min(128)).for_each(|i| self.remove(i))
            }
            (3, 6) => {
                let [i, a] = self.args();
                if let Some(s) = self.target(i) {
                    s.color = s.color & 0xff_ffff | (a.clamp(0, 255) as u32) << 24
                }
            }
            (3, 7) => {
                let [n] = self.args();
                self.state.priority += n * 134
            }
            (3, 8) => {
                let [i, dst] = self.args();
                let id = self.target(i).map(|s| (s.file, s.name.clone()));
                if let Some((_, n)) = &id {
                    self.set_string(dst, encoding_rs::SHIFT_JIS.encode(n).0.into_owned())
                }
                let id = id.map(|i| i.0);
                self.ret(id.unwrap_or(-1))
            }
            (3, 9) => {
                let [i, x, y] = self.args();
                if let Some(s) = self.target(i) {
                    s.center = (x, y)
                }
            }
            (3, 0xc) => {
                let [i, m] = self.args();
                let m = if (0..13).contains(&m) { m as u8 } else { 0 };
                for (k, s) in self.state.sprites.iter_mut() {
                    // Filters add up until they are taken off.
                    if *k == i || i == -1 && *k < 128 {
                        if m == 0 {
                            s.filters.clear()
                        } else if s.filters.len() < 16 {
                            s.filters.push(m)
                        }
                    }
                }
            }
            (3, 0x13) => {
                let [n, i, x, y, layer] = self.args();
                if let Some(v) = self.state.faces.get_mut(n as usize) {
                    *v = [i, layer * -134, x, y]
                }
            }
            (3, 0x14) => {
                let [file, n, dx, dy] = self.args();
                let Some(&[i, dz, cx, by]) = self.state.faces.get(n as usize) else {
                    return;
                };
                if i < 0 {
                    return;
                }
                self.remove(i);
                if file == NONE {
                    return;
                }
                let z = SPRITE_Z + self.state.priority - i - dz;
                let size = self.source(file).and_then(|s| self.info(&s));
                if let (Some(s), Some((_, _, w, h))) = (self.put(i, file, z), size) {
                    if cx != -1 && by != -1 {
                        (s.x, s.y) = (cx - w / 2, by - h)
                    }
                    s.x += dx;
                    s.y += dy;
                }
            }
            (3, 0x17) => {
                let [n] = self.args();
                if let Some(&[i, ..]) = self.state.faces.get(n as usize)
                    && i >= 0
                {
                    self.remove(i)
                }
            }
            (3, 0x33) => {
                let [i] = self.args();
                match self.state.sprites.get(&i) {
                    Some(s) if s.visible => {
                        self.state.copies.insert(i, s.src.clone());
                    }
                    _ => {
                        self.state.copies.remove(&i);
                    }
                }
            }
            (3, 0x34) => {
                let [i, _, d] = self.args();
                let from = self.state.copies.remove(&i);
                let on = !self.skipping() && self.effects();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.trans = on.then_some(Transition {
                        from,
                        start: now,
                        dur: d.max(1) as u32,
                    });
                    self.state.queue.push((i, true));
                    self.flush();
                }
            }
            (3, 0x36) => {
                let [i] = self.args();
                if self.fast() {
                    return;
                }
                self.state.shots += 1;
                let last = self.last_pixels();
                self.cache.set_shot(self.state.shots, &last);
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.src = Source::Shot(self.state.shots)
                }
            }
            (3, 0xd) => {
                let [i, _, d] = self.args();
                if self.skipping() || !self.effects() {
                    return self.remove(i);
                }
                if let Some(s) = self.state.sprites.get_mut(&i).filter(|s| !s.closing) {
                    s.trans = Some(Transition {
                        from: None,
                        start: now,
                        dur: d.max(1) as u32,
                    });
                    s.closing = true
                }
            }
            (3, 0xe) => {
                let [i, x, y, z] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    (s.x, s.y, s.depth) = (x, y, z)
                }
            }
            (3, 0xf) => {
                let [i, x, y] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.cell = (x, y);
                    s.rect = None
                }
            }
            (3, 0x10) => {
                let [i, m] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.blend = m + 1
                }
            }
            (3, 0x11) => {
                let [i, v] = self.args();
                if let Some(s) = self.target(i) {
                    s.scale = v as f32 / 100.0
                }
            }
            (3, 0x12) => {
                let [i, x, y, z] = self.args();
                if let Some(s) = self.target(i) {
                    s.rot = [x, y, z]
                }
            }
            (3, 0x16) => {
                let [i, text, x, y, z] = self.args();
                let t = self.expand(&self.text(text));
                let (head, t) = label_header(&t);
                let size = head[0].map_or(self.state.font_size, |v| v as i32).clamp(6, 200);
                let Some((_, w, h)) = self
                    .assets
                    .font(self.state.font_type)
                    .map(|f| crate::font::label(&f, t, size))
                else {
                    return;
                };
                if t.is_empty() {
                    return;
                }
                let ink = self.ink();
                let label = Source::Text {
                    text: t.to_vec(),
                    size: size as u32,
                    color: ink.fg,
                    edge: ink.edge,
                    effect: ink.effect,
                    font: self.state.font_type,
                    width: w as u32,
                    height: h as u32,
                };
                let op = |src, dx, dy| Op {
                    kind: OpKind::Copy,
                    src,
                    dx,
                    dy,
                    w,
                    h,
                    sx: 0,
                    sy: 0,
                };
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    let base = std::mem::replace(&mut s.src, Source::Solid(1, 1, 0));
                    s.src = push_op(base, op(label, x, y));
                } else {
                    let src = match head[1] {
                        Some(c) => push_op(Source::Solid(w as u32, h as u32, c), op(label, 0, 0)),
                        None => label,
                    };
                    let mut s = Sprite::new(src, 0, SPRITE_Z + self.state.priority - i);
                    (s.x, s.y, s.depth) = (x, y, z);
                    self.state.sprites.insert(i, s);
                    self.state.queue.push((i, true));
                }
            }
            (3, 0x18) => {
                let [i, x, y, w, h] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.rect = Some([x, y, x + w, y + h])
                }
            }
            (3, 0x19) => {
                let [i, x, y, z] = self.args();
                if let Some(s) = self.target(i) {
                    s.x += x;
                    s.y += y;
                    s.depth += z
                }
            }
            (3, 0x1a) => {
                let [i] = self.args();
                let v = self.target(i).map_or(-1, |s| (s.color >> 24) as i32);
                self.ret(v)
            }
            (3, 0x1c) => {
                let [i, x, y, z] = self.args();
                let Some(p) = self.target(i).map(|s| {
                    (
                        s.x + s.ox + (s.act.x + s.anim_off.x) as i32,
                        s.y + s.oy + (s.act.y + s.anim_off.y) as i32,
                        s.depth,
                    )
                }) else {
                    return;
                };
                for (d, v) in [(x, p.0), (y, p.1), (z, p.2)] {
                    self.state.vm.array_set(d, v)
                }
            }
            (3, 0x1d | 0x1e) => {
                let [i] = self.args();
                let slot = self.slot(i);
                if let Some(src) = self.state.sprites.get(&slot).map(|s| s.src.clone()) {
                    self.info(&src);
                }
                let v = self
                    .state
                    .sprites
                    .get(&slot)
                    .and_then(|s| self.cell_size(s))
                    .map_or(-1, |s| if f == 0x1d { s.0 } else { s.1 });
                self.ret(v)
            }
            (3, 0x1f | 0x26 | 0x37 | 0x38) => {
                let [i, dx, dy, w, h, src, sx, sy, slot] = self.args();
                let kind = match f {
                    0x1f => 1,
                    0x26 => 2,
                    0x38 => 3,
                    _ => 4,
                };
                let op = [kind, src, dx, dy, sx, sy, w, h];
                self.mix(i, op);
                if let Some(o) = self
                    .state
                    .sprites
                    .get_mut(&i)
                    .and_then(|s| s.ops.get_mut(slot as usize))
                {
                    *o = op
                }
            }
            (3, 0x22) => {
                let [i, v] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.user = v
                }
            }
            (3, 0x23) => {
                let [i] = self.args();
                let v = self.state.sprites.get(&i).map_or(0, |s| s.user);
                self.ret(v)
            }
            (3, 0x31) => {
                let [parent, child, x, y, slot] = self.args();
                let Ok(slot) = usize::try_from(slot) else { return };
                let Some(p) = self.state.sprites.get_mut(&parent) else {
                    return;
                };
                let Some(o) = p.ops.get_mut(slot) else { return };
                if child < 0 {
                    let old = std::mem::replace(o, [0, -1, 0, 0, 0, 0, 0, 0]);
                    if old[0] & persist::CHILD != 0
                        && let Some(c) = self.state.sprites.get_mut(&old[1])
                    {
                        c.rel = None
                    }
                    return;
                }
                let p = p.clone();
                let Some(c) = self.state.sprites.get_mut(&child) else {
                    return;
                };
                c.rel = Some(Relation {
                    parent,
                    scale: c.scale * p.scale - p.scale,
                    rot: std::array::from_fn(|i| c.rot[i] - p.rot[i]),
                    color: std::array::from_fn(|i| (c.color >> (24 - 8 * i) & 255) as i32 - 255),
                });
                (c.ox, c.oy) = (x, y);
                let o = &mut self.state.sprites.get_mut(&parent).unwrap().ops[slot];
                (o[0], o[1]) = (o[0] | persist::CHILD, child);
            }
            (3, 0x20) => {
                let [i, file, x, y, w, h] = self.args();
                self.remove(i);
                let z = SPRITE_Z + self.state.priority - i;
                let Some(Source::Solid(_, _, col)) = self.source(file) else {
                    return;
                };
                let mut s = Sprite::new(
                    Source::Solid(w.clamp(1, 2048) as u32, h.clamp(1, 2048) as u32, col),
                    file,
                    z,
                );
                s.name = self.name(file);
                (s.x, s.y) = (x, y);
                self.state.sprites.insert(i, s);
                self.state.queue.push((i, true));
            }
            (3, 0x24) => {
                let [i] = self.args();
                let v = self.target(i).map_or(-1, |s| (s.scale * 100.0) as i32);
                self.ret(v)
            }
            (3, 0x25) => {
                let [i, col] = self.args();
                if let Some(s) = self.target(i) {
                    s.color = s.color & 0xff00_0000 | col as u32 & 0xff_ffff
                }
            }
            (3, 0x27) => {
                let [i, kind, amp, dur] = self.args();
                if dur > 0 && (!self.effects() || self.skipping()) {
                    return;
                }
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.shake = (dur != 0).then_some(Shake {
                        kind,
                        amp: if amp == 0 { 1 } else { amp },
                        start: now,
                        dur,
                    })
                }
            }
            (3, 0x28) => {
                let [i, col, x, y, w, h] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    let base = std::mem::replace(&mut s.src, Source::Solid(1, 1, 0));
                    s.src = push_op(
                        base,
                        Op {
                            kind: OpKind::Copy,
                            src: Source::Solid(w.clamp(1, 2048) as u32, h.clamp(1, 2048) as u32, col as u32),
                            dx: x,
                            dy: y,
                            w,
                            h,
                            sx: 0,
                            sy: 0,
                        },
                    );
                }
            }
            (3, 0x2c | 0x2d) => {
                let [i] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.locked = f == 0x2c
                }
            }
            (3, 0x2e | 0x2f) => {
                let [i] = self.args();
                if self.state.sprites.contains_key(&i) {
                    self.state.queue.push((i, f == 0x2e))
                }
            }
            (3, 0x30) => {
                let [i] = self.args();
                let v = self.state.sprites.contains_key(&i) as i32;
                self.ret(v)
            }
            (3, 0x32) => {
                let [file, i, _, d] = self.args();
                self.mark(file);
                let Some(src) = self.source(file) else { return };
                let on = !self.skipping() && self.effects();
                let name = self.name(file);
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    let old = std::mem::replace(&mut s.src, src);
                    (s.file, s.name, s.ops, s.filters) = (file, name, Default::default(), vec![]);
                    s.trans = on.then_some(Transition {
                        from: Some(old),
                        start: now,
                        dur: d.max(1) as u32,
                    });
                }
            }
            (3, 0x39) => {
                let [i, file, defer] = self.args();
                self.set_anim(i, file, defer != 0)
            }
            // music, sound, voice ----------------------------------------------------------
            (4, 0) => {
                let [ch, file, flags, fade, a, b, c] = self.args();
                self.mark(file);
                let n = self.name(file);
                self.stop(Bus::Bgm, ch, fade);
                let fade = self.fade(Bus::Bgm, flags, fade);
                self.play(
                    Bus::Bgm,
                    ch.max(0),
                    &n,
                    Playing {
                        file,
                        flags,
                        args: [a, b, c],
                        ..Default::default()
                    },
                    fade,
                );
            }
            (4, 1) => {
                let [ch, fade] = self.args();
                self.stop(Bus::Bgm, ch, fade)
            }
            (4, 2) => self.set_volume(BGM),
            (4, 3) => self.get_volume(BGM),
            (4, 7) => {
                let [ch, p, fade] = self.args();
                self.pause(Bus::Bgm, ch.max(0), p != 0, fade)
            }
            (4, 8) => {
                let [dst] = self.args();
                let n = self
                    .state
                    .sounds
                    .iter()
                    .find(|(k, _)| k.0 == Bus::Bgm)
                    .map(|(_, p)| p.name.trim_end_matches(".OGG").to_string());
                self.set_string(dst, n.clone().unwrap_or_default().into_bytes());
                self.ret(n.is_some() as i32)
            }
            (4, 0xb) => self.set_volume(MASTER),
            (4, 0xc) => self.get_volume(MASTER),
            (4, 6) => {
                let [on, v] = self.args();
                (self.system.duck[0], self.system.duck[1]) = (on, v);
                self.push_volumes()
            }
            (4, 0xd | 0xe) | (0xd, 0x14 | 0x18) => {
                let [m] = self.args();
                self.system.audible[match (c, f) {
                    (4, 0xd) => MASTER,
                    (4, _) => BGM,
                    (_, 0x18) => VOICE,
                    _ => BGV,
                }] = (m == 0) as i32;
                self.push_volumes()
            }
            (4, 0xf) => {
                let [m] = self.args();
                self.system.duck[2] = (m == 0) as i32;
                self.push_volumes()
            }
            (5, 0xe) => {
                let [m, k] = self.args();
                self.system.audible[SE + k.clamp(0, 2) as usize] = (m == 0) as i32;
                self.push_volumes()
            }
            (0xd, 4) => {
                let [i, prefix, vol, on] = self.args();
                self.mark(prefix);
                let mut name = [0; 16];
                crate::save::put_str(&mut name, &upper(self.name_bytes(prefix)));
                if let Some(v) = self.speaker_slot(i) {
                    *v = (1, on, vol, name)
                }
            }
            (5, 0) => {
                let [file, ch, kind] = self.args();
                let n = self.name(file);
                self.state.loaded.insert(ch, (file, n, kind));
            }
            (5, 1) => {
                let [ch, flags, fade] = self.args();
                if let Some((file, n, kind)) = self.state.loaded.get(&ch).cloned() {
                    self.effect(ch, file, &n, flags, fade, kind)
                }
            }
            (5, 6) => {
                let [ch] = self.args();
                self.state.loaded.remove(&ch);
            }
            (5, 2) => {
                let [ch, file, flags, fade, kind] = self.args();
                self.mark(file);
                let n = self.name(file);
                // A given channel falls silent even if the new effect is skipped.
                let ch = if ch == -1 {
                    self.free_channel(Bus::Se, 16)
                } else {
                    self.stop(Bus::Se, ch, 0);
                    ch
                };
                self.effect(ch, file, &n, flags, fade, kind);
                self.ret(ch)
            }
            (5, 3) => {
                let [ch, fade] = self.args();
                self.stop(Bus::Se, ch, fade)
            }
            (5, 4) => {
                let [v, k] = self.args();
                self.system.volumes[SE + k.clamp(0, 2) as usize] = v.clamp(0, 100) * 100;
                self.push_volumes()
            }
            (5, 5) => {
                let [k] = self.args();
                self.get_volume(SE + k.clamp(0, 2) as usize)
            }
            (5, 0xd) => {
                let [x] = self.args();
                self.state.se_pan = pan_at(
                    match x {
                        ..0 => -column(1),
                        0..=20 => column(x),
                        _ => width() as i32 + column(1),
                    },
                    self.system.pan_range,
                )
            }
            (5, 7) => {
                let [ch] = self.args();
                self.state.block = Block::Sound(Bus::Se, ch)
            }
            (0xd, 0 | 0x19) => {
                let [ch, file, flags, fade] = self.args();
                let ch = if ch == -1 {
                    self.free_channel(Bus::Voice, 8)
                } else {
                    ch
                };
                let ok = self.voice(ch, file, flags, fade);
                if ok && flags & 2 != 0 {
                    self.state.block = Block::Sound(Bus::Voice, ch)
                }
                self.ret(ch)
            }
            (0xd, 1) => {
                let [ch, fade] = self.args();
                self.stop(Bus::Voice, ch, fade)
            }
            (0xd, 2) => self.set_volume(VOICE),
            (0xd, 3) => self.get_volume(VOICE),
            (0xd, 5) => {
                let [i, on, _] = self.args();
                if let Some(v) = self.speaker_slot(i) {
                    v.1 = on
                }
            }
            (0xd, 6) => {
                let [i] = self.args();
                let v = self.speaker_slot(i).map_or(1, |v| v.1);
                self.ret(v)
            }
            (0xd, 8) => {
                let [ch, file, flags, fade] = self.args();
                self.mark(file);
                let n = self.name(file);
                let ch = if ch == -1 {
                    self.free_channel(Bus::Bgv, 8)
                } else {
                    ch
                };
                self.stop(Bus::Bgv, ch, 0);
                if self.state.bgv_off.contains(&ch) || self.state.bgv_off.contains(&-1) {
                    return self.ret(ch);
                }
                let fade = self.fade(Bus::Bgv, flags, fade);
                self.play(
                    Bus::Bgv,
                    ch,
                    &n,
                    Playing {
                        file,
                        flags,
                        ..Default::default()
                    },
                    fade,
                );
                self.ret(ch)
            }
            (0xd, 9) => {
                let [ch, fade] = self.args();
                self.stop(Bus::Bgv, ch, fade);
                self.state.bgv_auto.retain(|k, _| ch != -1 && *k != ch);
                self.state.bgv_held.retain(|k| ch != -1 && *k != ch);
            }
            (0xd, 0xb) => {
                let [i] = self.args();
                let v = self.speaker_slot(i).map_or(100, |v| v.2);
                self.ret(v)
            }
            (0xd, 0xc) => {
                let [i, v, _] = self.args();
                if let Some(e) = self.speaker_slot(i) {
                    e.2 = v.clamp(0, 100)
                }
            }
            (0xd, 7) => {
                let [v] = self.args();
                self.system.voice_keep = v
            }
            (0xd, 0xe) => {
                let [v] = self.args();
                self.system.pan_range = v.clamp(0, 100) * 100
            }
            (0xd, 0xf) => {
                let [v] = self.args();
                self.system.autopan = v
            }
            (0xd, 0x10) => {
                let [slot, i, name, column] = self.args();
                let name = if i == -1 && column == 0 {
                    String::new()
                } else {
                    self.name(name)
                };
                if let Some(p) = self.state.pan.get_mut(slot as usize) {
                    *p = if name.is_empty() {
                        (0, false, name)
                    } else {
                        (i, column != 0, name)
                    }
                }
            }
            (0xd, 0x11) => {
                let v = self.system.autopan;
                self.ret(v)
            }
            (0xd, 0x13) => {
                let [ch, on, fade] = self.args();
                self.pause(Bus::Bgv, ch, on != 0, fade)
            }
            (0xd, 0x17) => {
                let [ch, name] = self.args();
                let n = self.name(name);
                self.state.bgv_auto.insert(ch, n);
            }
            (0xd, 0x12) => {
                let [ch] = self.args();
                self.state.block = Block::Sound(Bus::Voice, ch)
            }
            (0xd, 0x15) => self.set_volume(BGV),
            (0xd, 0x16) => self.get_volume(BGV),
            // choices --------------------------------------------------------------------
            (6, 0) => self.state.select = self.args(),
            // The jump comes back to this command.
            (6, 1) if self.fast() && self.end_scene_skip(3) => {}
            (6, 1) => {
                self.checkpoint();
                let [v] = self.args();
                self.show_text(v != 0);
                self.state.scene_skip = None;
                self.state.choices.clear();
                self.state.select_z = TEXT_Z + self.state.priority;
                (self.state.select_hover, self.state.select_key) = (None, -1);
                self.notify(NOTICE_CHOICE, 0)
            }
            (6, 2) => {
                let [text, label, x, y, flags, cell] = self.args();
                if flags & 1 != 0 {
                    self.state.choices.push(Choice {
                        text,
                        label,
                        x,
                        y,
                        flags,
                        cell,
                    })
                }
            }
            (6, 3) => {
                self.flush();
                self.state.block = Block::Select
            }
            (6, 4) => self.state.choices.clear(),
            (6, 6) => self.state.select_proc = self.args(),
            // waiting --------------------------------------------------------------------
            // -1 waits for a click, without end if clicks do not count.
            (7, 0) => {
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
            (7, 1 | 7) => {
                let [t] = self.args();
                if (f, t) == (1, -1) {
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
            (7, 2) => self.state.timers[0] = now,
            (7, 3) => {
                let [t] = self.args();
                self.state.block = Block::Time {
                    until: self.state.timers[0] + t.max(0) as u64,
                    skip: false,
                }
            }
            (7, 4) => self.state.timers[0] = 0,
            (7, 6) => self.cancel_waits(),
            (7, 5) => self.yielded = true,
            (7, 8) => {
                let v = (now - self.state.timers[0]) as i32;
                self.ret(v)
            }
            // buttons --------------------------------------------------------------------
            (8, 0) => {
                let [g, over, click] = self.args();
                // A group in use stays as it is.
                if let Some(g) = self.state.groups.get_mut(g as usize).filter(|g| !g.active) {
                    *g = Group {
                        active: true,
                        se: [over, click],
                        pushed: -1,
                        onmouse: -1,
                        offmouse: -1,
                        ..Default::default()
                    }
                }
            }
            (8, 1) => {
                let [g] = self.args();
                self.release_group(g, true)
            }
            (8, 3) => {
                let [g, i, file, click, over, leave, flags] = self.args();
                if !(0..16).contains(&g) || !(0..128).contains(&i) {
                    return;
                }
                let z = BUTTON_Z + self.state.priority - i;
                if self.put(BTN_SLOT + g * 128 + i, file, z).is_some() {
                    self.state.groups[g as usize].buttons.insert(
                        i,
                        Button {
                            click,
                            over,
                            leave,
                            enabled: true,
                            toggle: 0,
                            flags,
                            look: 0,
                        },
                    );
                    // Buttons of the text window appear together with it.
                    if self.state.text.btn_group == Some(g) {
                        self.state.queue.retain(|q| q.0 != BTN_SLOT + g * 128 + i)
                    }
                }
            }
            (8, 4 | 5) => {
                let [g, i] = self.args();
                let v: Vec<i32> = if i == -1 { self.group_ids(g) } else { vec![i] };
                self.state
                    .queue
                    .extend(v.into_iter().map(|i| (BTN_SLOT + g * 128 + i, f == 5)));
            }
            (8, 6) => {
                let [g, i, x, y] = self.args();
                if let Some(s) = self.button(g, i) {
                    (s.x, s.y) = (x, y)
                }
            }
            (8, 7) => {
                let [g, i, x, y, w, h] = self.args();
                if let Some(s) = self.button(g, i) {
                    s.rect = Some([x, y, x + w, y + h])
                }
            }
            (8, 8) => {
                let [g, i] = self.args();
                let over = self.state.groups.get(g as usize).and_then(|g| g.entered);
                if over.is_some_and(|o| i == -1 || i == o) {
                    self.leave_button(g)
                }
                if i == -1 {
                    self.release_group(g, false)
                } else {
                    self.release_button(g, i)
                }
            }
            (8, 9) => {
                let [g, i, range, vertical, snap] = self.args();
                let m = self.input.mouse;
                let slot = BTN_SLOT + g * 128 + i;
                let Some((w, h)) = self.state.sprites.get(&slot).and_then(|s| self.cell_size(s)) else {
                    return;
                };
                let s = self.state.sprites.get_mut(&slot).unwrap();
                // Outside of the window it stays where it is.
                if (if vertical == 0 { m.0 } else { m.1 }) == -1 {
                    let v = if vertical == 0 { s.ox } else { s.oy };
                    return self.ret(v);
                }
                let v = if vertical == 0 {
                    m.0 - w / 2 - s.x
                } else {
                    m.1 - h / 2 - s.y
                }
                .clamp(0, range.max(0));
                let r = range.max(100);
                if vertical == 0 {
                    s.ox = v
                } else {
                    s.oy = v + if snap != 0 && v != r { v % (r / 100) } else { 0 }
                }
                self.ret(v)
            }
            (8, 0xa) => {
                let [g, i, a, vertical, b] = self.args();
                if let Some(s) = self.button(g, i) {
                    let v = a * b / 100;
                    if vertical == 0 { s.ox = v } else { s.oy = v }
                }
            }
            (8, 0xb) => {
                let [g, _] = self.args();
                let up = self.ext.on & keys::LEFT_BUTTON == 0;
                if let Some(g) = self.state.groups.get_mut(g as usize) {
                    g.released = up
                }
            }
            (8, 0xc) => {
                let [g, _] = self.args();
                let up = self.ext.pull & keys::LEFT_BUTTON != 0;
                let end = self.state.groups.get_mut(g as usize).is_none_or(|g| {
                    g.released |= up;
                    g.released
                });
                // Waits for the next frame only while it goes on.
                self.yielded = !end;
                self.ret(if end { -1 } else { 0 })
            }
            (8, 0xd) => {
                let [g, i, v] = self.args();
                if let Some(b) = self
                    .state
                    .groups
                    .get_mut(g as usize)
                    .and_then(|g| g.buttons.get_mut(&i))
                {
                    (b.toggle, b.look) = (v, 0)
                }
                if let Some(s) = self.button(g, i) {
                    s.cell.1 = v * 3
                }
            }
            (8, 0xe) => {
                let [g, i, x, y] = self.args();
                let Some((a, b)) = self.button(g, i).map(|s| (s.x + s.ox, s.y + s.oy)) else {
                    return;
                };
                self.state.vm.array_set(x, a);
                self.state.vm.array_set(y, b);
            }
            (8, 0xf) => {
                let [g, i, on] = self.args();
                if let Some(g) = self.state.groups.get_mut(g as usize) {
                    for (k, b) in g.buttons.iter_mut() {
                        if i == -1 || *k == i {
                            b.enabled = on != 0
                        }
                    }
                }
            }
            (8, 0x10) => {
                let [g, i, a] = self.args();
                if let Some(s) = self.button(g, i) {
                    s.color = s.color & 0xff_ffff | (a.clamp(0, 255) as u32) << 24
                }
            }
            (8, 0x11 | 0x17 | 0x19) => {
                let [g] = self.args();
                let v = self.state.groups.get(g as usize).map_or(-1, |g| match f {
                    0x11 => g.pushed,
                    0x17 => g.onmouse,
                    _ => g.offmouse,
                });
                self.ret(v)
            }
            (8, 0x12) => {
                let [g, i, kind] = self.args();
                if let Some(l) = self.state.linked.get_mut((kind - 1) as usize) {
                    *l = usize::try_from(g).ok().map(|g| (g, i))
                }
                // The area that opens the hidden part of the window lies behind it.
                if kind == 4
                    && let Some(s) = self.button(g, i)
                {
                    s.z = TEXT_Z
                }
            }
            (8, 0x13) => {
                let [g, t] = self.args();
                if let Some(g) = self.state.groups.get_mut(g as usize) {
                    g.lock_until = Some(if t > 0 { now + t as u64 } else { u64::MAX })
                }
            }
            (8, 0x14) => {
                let [g] = self.args();
                if let Some(g) = self.state.groups.get_mut(g as usize) {
                    g.lock_until = None
                }
            }
            (8, 0x15) => {
                let [g, i, file, defer] = self.args();
                self.set_anim(BTN_SLOT + g * 128 + i, file, defer != 0)
            }
            (8, 0x16) => {
                let [g, i] = self.args();
                if let Some(g) = self
                    .state
                    .groups
                    .get_mut(g as usize)
                    .filter(|g| g.down.is_none() && g.buttons.contains_key(&i))
                {
                    g.down = Some((i, None))
                }
            }
            (8, 0x1a) => {
                let [g] = self.args();
                self.leave_button(g)
            }
            (8, 0x18) => {
                let [g, i] = self.args();
                if let Some(s) = self.button(g, i) {
                    s.anim = None;
                    s.anim_off = Offset::default()
                }
            }
            // system ---------------------------------------------------------------------
            (9, 0) => {
                let [v] = self.args();
                // Skipping cannot start on a text that has not been read before.
                if v != 0 && self.system.config[SKIP_UNREAD] == 0 && !self.state.text.seen {
                    self.notify(NOTICE_SKIP, 0)
                } else {
                    self.skip = v != 0
                }
            }
            (9, 1) => {
                let v = self.skip as i32;
                self.ret(v)
            }
            (9, 2) => {
                let [v] = self.args();
                self.auto = v != 0;
                // Turning it on shows its icon at once, until the text goes on.
                let t = &mut self.state.text;
                t.icon = t.waiting || self.auto && t.visible && !t.novel;
            }
            (9, 3) => {
                let v = self.auto as i32;
                self.ret(v)
            }
            (9, 4) => {
                let [v] = self.args();
                self.system.config[AUTO_SPEED] = v.clamp(0, 100)
            }
            (9, 5) => {
                let v = self.system.config[AUTO_SPEED];
                self.ret(v)
            }
            (9, 6) => {
                let [v] = self.args();
                self.system.config[FULLSCREEN] = v;
                self.events.push(Event::Fullscreen(v != 0))
            }
            (9, 7) => {
                let [v] = self.args();
                self.system.config[SKIP_UNREAD] = v
            }
            (9, 8) => {
                let [v] = self.args();
                self.system.config[EFFECT] = v
            }
            (9, 9) => {
                let v = self.system.config[FULLSCREEN];
                self.ret(v)
            }
            (9, 0xa) => {
                let v = self.system.config[SKIP_UNREAD];
                self.ret(v)
            }
            (9, 0xb) => {
                let v = self.effects() as i32;
                self.ret(v)
            }
            (9, 0xc) => {
                let [x, y] = self.args();
                let m = self.input.mouse;
                self.state.vm.array_set(x, m.0);
                self.state.vm.array_set(y, m.1)
            }
            (9, 0xe) => self.state.vm.clear_globals(),
            (9, 0x11) => {
                let [v] = self.args();
                if (0..4).contains(&v) || v == crate::font::BUNDLED && self.assets.fonts.has_packed() {
                    self.state.font_type = v
                }
            }
            (9, 0x13) => {
                let [fg, bk] = self.args();
                (self.state.text.fg, self.state.text.edge) = (fg as u32 | 0xff00_0000, bk as u32)
            }
            (9, 0x15) => self.state.vm.save_array(),
            (9, 0x16) => self.state.vm.restore_array(),
            (9, 0x17) => {
                let [l] = self.args();
                if let Some(p) = self.tables.label(l) {
                    let pc = std::mem::replace(&mut self.state.vm.pc, p as usize / 4);
                    self.state.vm.call(pc, FrameKind::Call, Block::None);
                }
            }
            (9, 0x18) => {
                let [n] = self.args();
                for _ in 0..n.max(1) {
                    let Some(i) = self
                        .state
                        .vm
                        .frames
                        .iter()
                        .rposition(|f| f.kind != FrameKind::Thread)
                    else {
                        break;
                    };
                    self.state.vm.frames.remove(i);
                }
            }
            (9, 0x1b) => {
                let [v] = self.args();
                self.state.font_size = v.clamp(6, 200)
            }
            (9, 0x1c) => {
                let v = self.state.font_size;
                self.ret(v)
            }
            (9, 0x1d) => {
                let v = self.state.font_type;
                self.ret(v)
            }
            (9, 0x1e) => {
                let [v] = self.args();
                self.state.font_effect = v
            }
            (9, 0x1f) => {
                let v = self.state.font_effect;
                self.ret(v)
            }
            (9, 0x23) => {
                let i = &mut self.input;
                (i.click, i.right, i.keys, i.wheel) = (false, false, 0, 0)
            }
            (9, 0x31) => {
                let [v] = self.args();
                self.system.config[CURSOR_TIME] = v
            }
            (9, 0x32) => {
                let v = self.system.config[CURSOR_TIME];
                self.ret(v)
            }
            (9, 0x33) => {
                let [l] = self.args();
                // What the script prepared stays on the screen meanwhile.
                self.from = None;
                self.frame();
                self.from = Some(self.last_pixels());
                self.state.scene_skip = Some(l);
                self.cancel_waits()
            }
            (9, 0x34) => {
                self.end_scene_skip(0);
            }
            (9, 0x35) => {
                let v = self
                    .state
                    .vm
                    .frames
                    .iter()
                    .filter(|f| f.kind != FrameKind::Thread)
                    .count() as i32;
                self.ret(v)
            }
            // saves ----------------------------------------------------------------------
            (0xa, 0) => {
                let [n, newest] = self.args();
                if self.save(n) && newest != 0 {
                    self.system.config[NEWEST] = n;
                }
                self.save_system()
            }
            (0xa, 1) => {
                let [n] = self.args();
                self.load(n);
            }
            (0xa, 2) => {
                let [t] = self.args();
                self.state.title = t
            }
            (0xa, 3) => {
                let [n, h, m, sec] = self.args();
                if let Some(t) = self.save_time(n) {
                    use chrono::Timelike;
                    for (d, v) in [(h, t.hour()), (m, t.minute()), (sec, t.second())] {
                        self.state.vm.array_set(d, v as i32)
                    }
                }
            }
            (0xa, 4) => {
                let [w, h] = self.args();
                self.state.thumb = (
                    w.clamp(1, width() as i32) as u32,
                    h.clamp(1, height() as i32) as u32,
                )
            }
            (0xa, 5) => {
                let [i, n, x, y] = self.args();
                let Some(f) = self.read_save(n) else { return };
                let [w, h] = f.size;
                if w > 0 && f.thumb.len() == w as usize * h as usize * 4 {
                    self.stamp(i, Source::Raw(w, h, f.thumb), x, y, w, h)
                }
            }
            (0xa, 6 | 0x10) => {
                let [i, n, x, y] = self.args();
                let Some(s) = self.read_save(n) else { return };
                let t = if f == 6 {
                    self.text(s.title)
                } else {
                    crate::save::get_str(&s.text).to_vec()
                };
                let (size, (w, h)) = (self.state.save_font.0.clamp(6, 100), self.state.save_rect);
                let t = match self.assets.font(self.state.save_type) {
                    Some(font) if f == 0x10 => crate::font::wrap(&font, &t, size, w as i32, h as i32),
                    _ => t,
                };
                self.label(i, t, x, y, (w, h))
            }
            (0xa, 7) => {
                let [v] = self.args();
                self.state.save_font.0 = v
            }
            (0xa, 8) => {
                let [n, y, m, d, w] = self.args();
                if let Some(t) = self.save_time(n) {
                    use chrono::Datelike;
                    for (k, v) in [
                        (y, t.year()),
                        (m, t.month() as i32),
                        (d, t.day() as i32),
                        (w, t.weekday().num_days_from_sunday() as i32),
                    ] {
                        self.state.vm.array_set(k, v)
                    }
                }
            }
            (0xa, 9) => {
                let [n] = self.args();
                let v = if n == -1 {
                    (0..1000).any(|n| self.save_path(n).exists())
                } else {
                    self.save_path(n).exists()
                } as i32;
                self.ret(v)
            }
            (0xa, 0xd | 0xe) => {
                let [i, n, x, y, kind] = self.args();
                let Some(t) = self.save_time(n) else { return };
                let s = match (f, kind) {
                    (0xd, 0) => t.format("%H:%M:%S"),
                    (0xd, _) => t.format("%H:%M"),
                    (_, 0) => t.format("%Y/%m/%d"),
                    _ => t.format("%Y/%m/%d %a"),
                }
                .to_string();
                // The bundled font has wide digits. Where it stands in for a system font, which has narrow ones, make up for that.
                let (size, wide) = (
                    self.state.save_font.0,
                    self.assets
                        .font(self.state.save_type)
                        .is_some_and(|f| f.id & 7 == crate::font::BUNDLED as u8)
                        && self.state.save_type != crate::font::BUNDLED,
                );
                if wide {
                    self.state.save_font.0 = size * 5 / 7
                }
                self.label(
                    i,
                    s.into_bytes(),
                    x,
                    y + if wide { size / 7 } else { 0 },
                    (self.state.save_rect.0, size.clamp(6, 100) as u32 + 6),
                );
                self.state.save_font.0 = size
            }
            (0xa, 0xf) => {
                let [w, h] = self.args();
                self.state.save_rect = (
                    w.clamp(1, width() as i32) as u32,
                    h.clamp(1, height() as i32) as u32,
                )
            }
            (0xa, 0x11) => {
                let v = self.system.config[NEWEST];
                self.ret(v)
            }
            (0xa, 0x15) => {
                let [t] = self.args();
                self.state.save_text = self.expand(&self.text(t))
            }
            (0xa, 0x16) => self.thumb = Some(self.thumbnail()),
            (0xa, 0x1b) => {
                let [fg, bk] = self.args();
                (self.state.save_font.1, self.state.save_font.2) = (fg as u32 & 0xff_ffff, bk as u32)
            }
            (0xa, 0x1c) => {
                let [n] = self.args();
                let v = self.delete_save(n) as i32;
                self.ret(v)
            }
            (0xa, 0x1d) => {
                let [a, b] = self.args();
                let v = self.swap_saves(a, b) as i32;
                self.ret(v)
            }
            (0xa, 0x1e) => {
                let [a, b] = self.args();
                let v = self.copy_save(a, b) as i32;
                self.ret(v)
            }
            (0xa, 0x20) => {
                let [n, on] = self.args();
                self.set_locked(n, on)
            }
            (0xa, 0x21) => {
                let [n] = self.args();
                let v = self.is_locked(n) as i32;
                self.ret(v)
            }
            (0xa, 0xc) => {
                let [v] = self.args();
                self.state.mosaic = v
            }
            (0xa, 0x18) => {
                let [l] = self.args();
                self.state.after = (l != -1).then_some(l)
            }
            (0xa, 0x19) => self.save_system(),
            (0xa, 0x22) => {
                let v = self.previous.is_some() as i32;
                self.ret(v)
            }
            (0xa, 0x23) => (self.snapshot, self.previous) = (None, None),
            (0xa, 0x24) => {
                let [v] = self.args();
                self.state.no_save = v != 0
            }
            // backlog --------------------------------------------------------------------
            (0xe, 0) => {
                self.state.hist = self.args();
                self.state.hist_rect = [0, 0, width() as i32, height() as i32];
                self.history.clear()
            }
            (0xe, 1) => self.history_begin(),
            (0xe, 2) => self.hist_view = None,
            (0xe, 3) => {
                let v = self.history.len() as i32;
                self.ret(v)
            }
            (0xe, 4) => {
                let [p] = self.args();
                let n = self.history.len();
                if let Some(v) = &mut self.hist_view
                    && p >= 0
                    && p as usize <= n
                {
                    v.pos = p as usize
                }
            }
            (0xe, 5) => {
                let v = self.hist_view.as_ref().map_or(0, |v| v.height);
                self.ret(v)
            }
            (0xe, 6) => self.history_input(),
            (0xe, 7) => {
                let v = self.hist_view.as_ref().map_or(0, |v| v.pos) as i32;
                self.ret(v)
            }
            (0xe, 8) => {
                let v = self.hist_view.as_ref().map_or(0, |v| v.top) as i32;
                self.ret(v)
            }
            (0xe, 9) => {
                let v = self.hist_view.as_ref().map_or(0, |v| v.shown) as i32;
                self.ret(v)
            }
            (0xe, 0xa) => self.state.hist_rect = self.args(),
            (0xe, 0xb) => self.history.clear(),
            (0xe, 0xc) => {
                let [f] = self.args();
                self.state.hist_icon = f
            }
            (2, 0x19) => {
                let [t, x, y, w, _] = self.args();
                self.state.preview = Some(Preview {
                    text: self.text(t),
                    x,
                    y,
                    w,
                    z: BUTTON_Z + self.state.priority,
                    start: now,
                    until: None,
                })
            }
            (2, 0x1a) => self.state.preview = None,
            (2, 0x1b | 0x1d) => {} // draw the sample or the message again, which happens in every frame here
            (0xa, 0xb) => {
                let [n] = self.args();
                if n == persist::PREVIOUS {
                    self.previous.clone_from(&self.snapshot);
                }
                self.checkpoint_at(0)
            }
            // movies ---------------------------------------------------------------------
            (0xb, 0) => {
                let [file, _] = self.args();
                let n = self.name(file);
                if !self.fast() && self.open_movie(-1, &n, false) {
                    self.state.block = Block::Movie
                }
            }
            (0xb, 1) => {
                let [file, i, x, y, z, looped, _, _] = self.args();
                if !(0..128).contains(&i) {
                    return;
                }
                self.remove(i);
                let n = self.name(file);
                if self.open_movie(i, &n, looped != 0) {
                    let mut s = Sprite::new(Source::Movie(i), file, SPRITE_Z + self.state.priority - i);
                    (s.name, s.looped) = (n, looped != 0);
                    (s.x, s.y, s.depth) = (x, y, z);
                    self.state.sprites.insert(i, s);
                    self.state.queue.push((i, true));
                }
            }
            (0xb, 3) => {
                let [i] = self.args();
                if self.movies.contains_key(&i) {
                    self.state.block = Block::Sprite(i)
                }
            }
            (0xb, 2) => {
                let [i] = self.args();
                let v: Vec<i32> = self
                    .movies
                    .keys()
                    .copied()
                    .filter(|k| *k >= 0 && (i == -1 || *k == i))
                    .collect();
                v.into_iter().for_each(|i| self.remove(i))
            }
            // shortcuts ------------------------------------------------------------------
            (0xc, 0) => {
                let [k, l, _] = self.args();
                self.state.sys_btn.insert(k, (l, true));
            }
            (0xc, 1) => {
                let [k] = self.args();
                if k == 0xffff {
                    self.state.sys_btn.clear()
                } else {
                    self.state.sys_btn.remove(&k);
                }
            }
            (0xc, 2) => {
                let [k, on] = self.args();
                for (i, v) in self.state.sys_btn.iter_mut() {
                    if k == 0xffff || *i == k {
                        v.1 = on != 0
                    }
                }
            }
            // screen effects ---------------------------------------------------------------
            (0x10, 0) => {
                let [m, fade] = self.args();
                let fade = if self.skipping() { 0 } else { fade };
                self.stop_weather(m, fade);
                if m & 1 == 0 {
                    return;
                }
                // A fading shake behaves like a finite one that starts now.
                self.state.shake = self.state.shake.take().filter(|_| fade > 0).map(|s| Shake {
                    start: now,
                    dur: fade,
                    ..s
                });
            }
            (0x10, 1) => {
                let [kind, amp, dur, _] = self.args();
                if dur != -1 && (!self.effects() || self.skipping()) {
                    return;
                }
                self.state.shake = Some(Shake {
                    kind,
                    amp,
                    start: now,
                    dur,
                });
                if dur != -1 {
                    self.state.block = Block::Time {
                        until: now + dur.max(0) as u64,
                        skip: true,
                    }
                }
            }
            (0x10, 2) => {
                let [r, g, b, d] = self.args();
                if !self.effects() || self.skipping() {
                    self.yielded = true;
                    return;
                }
                self.state.flash = Some((
                    (r as u32 & 255) << 16 | (g as u32 & 255) << 8 | b as u32 & 255,
                    now,
                    d.max(1) as u32,
                ));
                self.state.block = Block::Time {
                    until: now + d.max(0) as u64,
                    skip: true,
                };
            }
            // actions --------------------------------------------------------------------
            (0x11, 0) => self.start_action(1),
            (0x11, 1) => self.start_action(2),
            (0x11, 2) => self.start_action(3),
            (0x11, 3) => {
                let [n] = self.args();
                if let Some(n) = self.action_index(n) {
                    self.finish_action(n)
                }
            }
            (0x11, 4) => {
                let [n] = self.args();
                if let Some(n) = self.action_index(n) {
                    self.state.block = Block::Action(n)
                }
            }
            (0x11, 5) => self.add_section(0, 3),
            (0x11, 6) => self.add_section(6, 2),
            (0x11, 7) => self.add_section(1, 2),
            (0x11, 8) => self.add_section(2, 1),
            (0x11, 9) => self.add_section(3, 0),
            (0x11, 0xa) => self.add_section(4, 3),
            (0x11, 0xb) => self.add_section(5, 1),
            (0x11, 0xe) => self.add_section(7, 3),
            (0x11, 0xf) => self.add_section(8, 3),
            (0x11, 0x11) => self.add_section(10, 3),
            (0x11, 0x10) => self.add_section(9, 2),
            (0x11, 0x1f) => self.add_section(16, 5),
            (0x11, 0x20) => self.add_section(17, 3),
            (0x11, 0x21) => self.add_section(18, 8),
            (0x11, 0x22) => self.add_section(19, 8),
            (0x11, 0x12) => self.add_section(11, 2),
            (0x11, 0x13) => self.add_section(12, 4),
            (0x11, 0x14) => self.add_section(13, 2),
            (0x11, 0x15) => self.add_section(14, 4),
            (0x11, 0x1d) => self.add_section(15, 3),
            (0x11, 0x17) => {
                let [n] = self.args();
                let v = self.state.action_cur as i32;
                self.ret(v);
                if (0..8).contains(&n) {
                    self.state.action_cur = n as usize
                }
            }
            (0x11, 0x18) => {
                let v = self.state.action_cur as i32;
                self.ret(v)
            }
            (0x11, 0x1c) => (0..8).for_each(|n| self.finish_action(n)),
            (0x11, 0x1e) => {
                let [n] = self.args();
                if let Some(n) = self.action_index(n) {
                    self.state.clear_action[n] = true
                }
            }
            // strings and files --------------------------------------------------------------
            (0x12, 3) => {
                let [a, b] = self.args();
                let v = find(&upper(self.name_bytes(a)), &upper(self.name_bytes(b))).is_some() as i32;
                self.ret(v)
            }
            (0x12, 4) => {
                let [d, s] = self.args();
                let mut v = self.text(d);
                v.extend(self.name_bytes(s));
                self.set_string(d, v)
            }
            (0x12, 5) => {
                let [s, off, len] = self.args();
                let b = self.name_bytes(s);
                let o = (off.max(0) as usize).min(b.len());
                let v = if len > 0 {
                    number(&b[o..(o + len as usize).min(b.len())])
                } else {
                    b.get(o).map_or(0, |c| *c as i8 as i32)
                };
                self.ret(v)
            }
            (0x12, 6) => {
                let _ = self.args::<1>();
                let i = self.state.next_string;
                self.state.next_string = (i + 1) % 8;
                self.state.strings[i].clear();
                self.ret(STR | i as i32)
            }
            (0x12, 7) => {
                let [d, s, n] = self.args();
                let mut v = self.name_bytes(s);
                if n >= 0 {
                    v.truncate(n as usize)
                }
                self.set_string(d, v)
            }
            (0x12, 8) => {
                let [n] = self.args();
                let v = self.file_exists(&self.name(n)) as i32;
                self.ret(v)
            }
            (0x12, 9) => {
                let [dst, fmt] = self.args();
                let a: [i32; 8] = self.args();
                let f = self.text(fmt);
                let mut it = a.into_iter();
                let v = format_with(&f, |c| {
                    let v = it.next().unwrap_or(0);
                    (
                        v,
                        match c {
                            b'f' | b'F' => self.name_bytes(v),
                            b't' | b'T' | b's' => self.text(v),
                            _ => vec![],
                        },
                    )
                });
                self.set_string(dst, v)
            }
            (0x12, 0xa) => {
                let _ = self.args::<1>();
                self.ret(1)
            }
            (0x12, 0xc) => {
                let a: [i32; 8] = self.args();
                let v = a.iter().fold(0, |v, i| v | self.access(*i)) as i32;
                self.ret(v)
            }
            (0x12, 0xd | 0xe | 0x28) => {
                let [i] = self.args();
                match f {
                    0xd => self.mark(i),
                    0xe => self.set_access(i, |a| a & !2),
                    _ => self.set_access(i, |_| 0),
                }
            }
            (0x12, 0xf) => self.ret(1), // result of a start-up check, stored but never read
            (0x12, 0x10) => {
                let _ = self.args::<1>();
                self.yielded = true
            }
            (0x12, 0x12) => {
                let [d, a, b] = self.args();
                let (mut s, a, b) = (self.text(d), self.name_bytes(a), self.name_bytes(b));
                if !a.is_empty()
                    && let Some(i) = find(&s, &a)
                {
                    s.splice(i..i + a.len(), b);
                    self.set_string(d, s)
                }
            }
            (0x12, 0x15) => {
                let [s] = self.args();
                let v = self.name_bytes(s).len() as i32;
                self.ret(v)
            }
            (0x12, 0x1c | 0x1d) => {}
            (0x12, 0x1e) => {
                let [n] = self.args();
                let v = self
                    .assets
                    .find(&self.name(n), &["CSV", "TXT"])
                    .map(|(_, d)| parse_csv(d));
                let v = v.map_or(0, |f| {
                    let i = self
                        .state
                        .files
                        .iter()
                        .position(Option::is_none)
                        .unwrap_or(self.state.files.len());
                    if i == self.state.files.len() {
                        self.state.files.push(None)
                    }
                    self.state.files[i] = Some(f);
                    i as i32 + 1
                });
                self.ret(v)
            }
            (0x12, 0x1f) => {
                let [h, dst, n] = self.args();
                let mut out = vec![];
                if let Some(f) = self.file(h)
                    && n >= 0
                    && f.pos + n as usize <= f.cells.len()
                {
                    out = f.cells[f.pos..f.pos + n as usize].to_vec();
                    f.pos += n as usize;
                }
                let ok = out.len() as i32 == n && n > 0;
                for (i, v) in out.into_iter().enumerate() {
                    self.state.vm.array_set(dst + i as i32, v)
                }
                self.ret(ok as i32)
            }
            (0x12, 0x20) => {
                let [h] = self.args();
                if let Some(f) = self.state.files.get_mut((h - 1).max(0) as usize) {
                    *f = None
                }
            }
            (0x12, 0x21) => {
                let [h, off, whence] = self.args();
                if let Some(f) = self.file(h) {
                    f.pos = (match whence {
                        0 => 0,
                        1 => f.pos as i32,
                        _ => f.cells.len() as i32,
                    } + off)
                        .max(0) as usize
                }
            }
            (0x12, 0x22) => {
                let [h, r, dst] = self.args();
                let v = self
                    .file(h)
                    .and_then(|f| f.strings.get((r & i32::MAX) as usize).cloned())
                    .unwrap_or_default();
                self.set_string(dst, v)
            }
            (0x12, 0x23) => {
                let _ = self.args::<1>();
            }
            (0x12, 0x24) => {
                let [a, b, def, dst, file] = self.args();
                let v = self
                    .ini_get(a, b, file)
                    .map(|s| encoding_rs::SHIFT_JIS.encode(&s).0.into_owned())
                    .unwrap_or_else(|| self.text(def));
                let n = v.len() as i32;
                self.set_string(dst, v);
                self.ret(n)
            }
            (0x12, 0x25) => {
                let [a, b, def, file] = self.args();
                let v = self.ini_get(a, b, file).map_or(def, |s| number(s.as_bytes()));
                self.ret(v)
            }
            // misc -----------------------------------------------------------------------
            (0x14, 0) => {
                let [a, b] = self.args();
                let n = (b - a + 1).max(1);
                let v = (self.random() >> 1) as i32 % n + a;
                self.ret(v)
            }
            (0x14, 1) => {
                let [a] = self.args();
                self.ret(a.wrapping_abs())
            }
            (0x15, 0) => {
                let [l] = self.args();
                self.state.thread = Some((l, true))
            }
            (0x15, 1) => self.state.thread = None,
            (0x15, 2) => {
                let [on] = self.args();
                if let Some(t) = &mut self.state.thread {
                    t.1 = on != 0
                }
            }
            (0x16, 0) => {
                let [kind, time, click] = self.args();
                let on =
                    matches!(kind, 1..=3 | 5 | 6 | 10..=29) && time > 0 && self.effects() && !self.skipping();
                if on {
                    self.begin_effect(time as u32, kind, click != 0)
                }
                self.flush();
                self.state.block = if on { Block::Effect } else { Block::None };
                self.yielded = true;
            }
            (0x16, 1) => self.flush(),
            (0x17, 0) => (self.notice_proc, self.notice_new, self.notified) = (self.args::<1>()[0], 0, false),
            (0x17, 1) => {
                // A collected notice stays readable, like in the original.
                let i = (0..8).find(|&i| self.notice_new & 1 << i != 0);
                if let Some(i) = i {
                    self.notice_new &= !(1 << i)
                }
                self.ret(i.map_or(-1, |i| i as i32))
            }
            (0x17, 2) => {
                let [i] = self.args();
                let v = self.notices.get(i as usize).copied().unwrap_or(0);
                self.ret(v)
            }
            _ => {
                if self.extra(c, f) {
                    return;
                }
                let n = self.names.get(&(c, f)).map_or(0, |n| n.0);
                (0..n).for_each(|_| {
                    self.state.vm.pop();
                });
                self.note(c, f);
            }
        }
    }

    /// Idle time after which the pointer should be hidden, as chosen on the settings screen.
    pub fn cursor_timeout(&self) -> Option<std::time::Duration> {
        let ms = self.system.config[CURSOR_TIME];
        (ms > 0).then(|| std::time::Duration::from_millis(ms as u64))
    }
    /// Top left corners of the choices that can currently be picked.
    pub fn choice_positions(&self) -> Vec<(i32, i32)> {
        if self.state.block != Block::Select {
            return vec![];
        }
        self.state
            .choices
            .iter()
            .filter(|c| c.flags & 2 != 0)
            .map(|c| (c.x, c.y))
            .collect()
    }
    /// Skips unread text as well, regardless of the player's setting.
    pub fn force_skip(&mut self) {
        (self.skip, self.system.config[SKIP_UNREAD]) = (true, 1)
    }
    pub fn sprite_list(&self) -> Vec<String> {
        self.state
            .sprites
            .iter()
            .map(|(k, s)| {
                format!(
                    "sprite {k:#x} {} at={:?} z={} color={:08x} visible={} {:?}",
                    s.name,
                    (s.x + s.ox, s.y + s.oy),
                    s.z,
                    s.color,
                    s.visible,
                    s.src
                )
            })
            .collect()
    }
    pub fn button_list(&self) -> Vec<String> {
        let mut v = vec![];
        for (g, gr) in self.state.groups.iter().enumerate().filter(|g| g.1.active) {
            for (i, b) in &gr.buttons {
                let n = self
                    .state
                    .sprites
                    .get(&(BTN_SLOT + g as i32 * 128 + i))
                    .map(|s| &s.src);
                v.push(format!(
                    "{g}/{i} at={:?} rect={:?} enabled={} toggle={} look={} lock={:?} {n:?}",
                    self.state.sprites.get(&(BTN_SLOT + g as i32 * 128 + i)).map(|s| (
                        s.x,
                        s.y,
                        s.color >> 24,
                        s.visible
                    )),
                    self.button_visible(g, *i),
                    b.enabled,
                    b.toggle,
                    b.look,
                    gr.lock_until
                ));
            }
        }
        v
    }

    fn note(&mut self, c: u8, f: u8) {
        *self.unimplemented.entry((c, f)).or_default() += 1
    }
    pub fn syscall_name(&self, c: u8, f: u8) -> &'static str {
        self.names.get(&(c, f)).map_or("?", |n| n.1)
    }
    fn file(&mut self, h: i32) -> Option<&mut CsvFile> {
        self.state.files.get_mut(usize::try_from(h - 1).ok()?)?.as_mut()
    }
    fn file_exists(&self, n: &str) -> bool {
        self.assets
            .find(n, &["PGD", "TGA", "BMP", "OGG", "MPG", "ANI", "CSV", "MIX"])
            .is_some()
    }
    fn ini_get(&self, a: i32, b: i32, file: i32) -> Option<String> {
        let (a, b) = (
            sjis(&self.text(a)).to_ascii_lowercase(),
            sjis(&self.text(b)).to_ascii_lowercase(),
        );
        if let Some(v) = self
            .written_ini(file)
            .and_then(|m| m.get(&(a.clone(), b.clone())).cloned())
        {
            return Some(v);
        }
        self.ini
            .get(&(a.clone(), b.clone()))
            .or_else(|| self.ini.get(&(b, a)))
            .cloned()
    }
    fn set_volume(&mut self, i: usize) {
        let [v] = self.args();
        self.system.volumes[i] = v.clamp(0, 100) * 100;
        self.push_volumes();
    }
    fn get_volume(&mut self, i: usize) {
        let v = self.system.volumes[i] / 100;
        self.ret(v)
    }
    fn speaker_slot(&mut self, i: i32) -> Option<&mut (i32, i32, i32, [u8; 16])> {
        if i == -1 {
            Some(&mut self.system.voices[ANY_VOICE])
        } else {
            self.system.voices[..ANY_VOICE].get_mut(i as usize)
        }
    }
    /// Draws into the picture of a sprite: kind, source, destination, source position, size.
    fn mix(&mut self, i: i32, [kind, src, dx, dy, sx, sy, w, h]: [i32; 8]) {
        let from = if kind & 15 == 2 {
            self.state.sprites.get(&src).map(|s| s.src.clone())
        } else {
            self.source(src)
        };
        if let (Some(from), Some(s)) = (from, self.state.sprites.get_mut(&i)) {
            let kind = if kind & 15 == 4 {
                OpKind::Mask
            } else {
                OpKind::Copy
            };
            let base = std::mem::replace(&mut s.src, Source::Solid(1, 1, 0));
            s.src = push_op(
                base,
                Op {
                    kind,
                    src: from,
                    dx,
                    dy,
                    w,
                    h,
                    sx,
                    sy,
                },
            );
        }
    }
    fn sprite_ex(&mut self, [file, i, x, y, depth]: [i32; 5]) {
        if !(0..128).contains(&i) {
            return;
        }
        self.remove(i);
        let z = SPRITE_Z + self.state.priority - i;
        if let Some(s) = self.put(i, file, z)
            && (x, y) != (0xffff, 0xffff)
        {
            (s.x, s.y, s.depth) = (x, y, depth)
        }
    }
    fn button(&mut self, g: i32, i: i32) -> Option<&mut Sprite> {
        self.state.sprites.get_mut(&(BTN_SLOT + g * 128 + i))
    }
    fn group_ids(&self, g: i32) -> Vec<i32> {
        self.state
            .groups
            .get(g as usize)
            .map_or(vec![], |g| g.buttons.keys().copied().collect())
    }
    fn release_button(&mut self, g: i32, i: i32) {
        self.remove(BTN_SLOT + g * 128 + i);
        if let Some(gr) = self.state.groups.get_mut(g as usize) {
            gr.buttons.remove(&i);
            if gr.hover == Some(i) {
                gr.hover = None
            }
            if gr.entered == Some(i) {
                gr.entered = None
            }
        }
    }
    fn release_group(&mut self, g: i32, all: bool) {
        for i in self.group_ids(g) {
            self.release_button(g, i)
        }
        if all && let Some(gr) = self.state.groups.get_mut(g as usize) {
            *gr = Group::default()
        }
    }

    /// One-line summary for tools and bug reports.
    pub fn status(&self) -> String {
        format!(
            "block={:?} sprites={} frames={} base={} args={} sp={} pc={} text={:?}",
            self.state.block,
            self.state.sprites.values().filter(|s| s.visible).count(),
            self.state.vm.frames.len(),
            self.state.vm.base(),
            self.state.vm.arg_top(),
            self.state.vm.sp,
            self.state.vm.pc,
            sjis(&self.state.text.body)
        )
    }
}

/// Channels of the button sounds, eight for each group.
const HOVER_SOUND: i32 = 100;
const SPRITE_Z: i32 = 4999;
const BUTTON_Z: i32 = 4866;
const TEXT_Z: i32 = 4871;
/// Text is drawn in front of the window, its name plate and the buttons below number 15.
const TEXT_DRAW_Z: i32 = 4852;
/// Text layer slots following the window base (0) and the three icons (1..=3).
const TEXT_SLOT: i32 = BASE_SLOT + 4;

/// Columns used by scripts to place pictures: 20 across the screen.
fn column(n: i32) -> i32 {
    n * width() as i32 / 20
}
/// Adds offsets to red, green and blue.
fn tinted(c: u32, add: [f32; 3]) -> u32 {
    if add == [0.0; 3] {
        return c;
    }
    (0..3).fold(c & 0xff00_0000, |o, i| {
        let s = 16 - 8 * i;
        o | (((c >> s & 255) as f32 + add[i]).round().clamp(0.0, 255.0) as u32) << s
    })
}
/// Pan for a horizontal screen position: the edges are `max`, in 1/100 dB.
fn pan_at(x: i32, max: i32) -> i32 {
    match x {
        ..0 => -max,
        0.. if x <= width() as i32 => (x as f32 / width() as f32 * (max * 2) as f32 - max as f32) as i32,
        _ => max,
    }
}
/// Multiplies two colours channel by channel.
fn multiply(a: u32, b: u32) -> u32 {
    (0..4)
        .map(|i| ((a >> (8 * i) & 255) * (b >> (8 * i) & 255) / 255) << (8 * i))
        .sum()
}
fn starts_with(name: &str, prefix: &[u8]) -> bool {
    name.as_bytes()
        .get(..prefix.len())
        .is_some_and(|n| n.eq_ignore_ascii_case(prefix))
}
/// Replaces `n` x `n` blocks by their average colour.
fn mosaic(px: &mut [u8], w: usize, h: usize, n: usize) {
    for by in (0..h).step_by(n) {
        for bx in (0..w).step_by(n) {
            let at: Vec<usize> = (by..(by + n).min(h))
                .flat_map(|y| (bx..(bx + n).min(w)).map(move |x| (y * w + x) * 4))
                .collect();
            for c in 0..3 {
                let v = at.iter().map(|i| px[i + c] as usize).sum::<usize>() / at.len();
                at.iter().for_each(|i| px[i + c] = v as u8);
            }
        }
    }
}
fn upper(mut v: Vec<u8>) -> Vec<u8> {
    v.make_ascii_uppercase();
    v
}
/// Splits `<size=N bkcolor=0xAARRGGBB>` off the front of a label.
fn label_header(t: &[u8]) -> ([Option<u32>; 2], &[u8]) {
    let Some(e) = t
        .strip_prefix(b"<")
        .and_then(|t| t.iter().position(|&c| c == b'>'))
        .map(|e| e + 1)
        .filter(|&e| t[..e].contains(&b'='))
    else {
        return ([None; 2], t);
    };
    let head = sjis(&t[1..e]);
    let get = |k: &str| {
        head.split_whitespace()
            .find_map(|w| w.strip_prefix(k))
            .map(str::to_string)
    };
    let hex = |s: String| u32::from_str_radix(s.trim_start_matches("0x").trim_start_matches("0X"), 16).ok();
    (
        [
            get("size=").and_then(|s| s.parse().ok()),
            get("bkcolor=").and_then(hex),
        ],
        &t[e + 1..],
    )
}
fn push_op(s: Source, op: Op) -> Source {
    match s {
        Source::Composite(b, mut v) => {
            v.push(op);
            Source::Composite(b, v)
        }
        b => Source::Composite(Box::new(b), vec![op]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn panning() {
        assert_eq!(
            [-1, 0, 320, 640, 1280, 1281].map(|x| pan_at(x, 1000)),
            [-1000, -1000, -500, 0, 1000, 1000]
        );
        assert!(starts_with("VO11_00010.OGG", b"vo11") && !starts_with("VO", b"VO11"));
    }
    #[test]
    fn mosaic_averages_blocks() {
        let mut p = vec![0, 0, 0, 255, 100, 50, 10, 255, 9, 9, 9, 255];
        mosaic(&mut p, 3, 1, 2);
        assert_eq!(p, [50, 25, 5, 255, 50, 25, 5, 255, 9, 9, 9, 255]);
    }
    #[test]
    fn printf() {
        let mut a = [7, 255, 3].into_iter();
        assert_eq!(
            format_with(b"a%02d %06x%%%t", |c| (
                a.next().unwrap(),
                if c == b't' { b"zz".to_vec() } else { vec![] }
            )),
            b"a07 0000ff%zz"
        );
    }
    #[test]
    fn csv() {
        let f = parse_csv(b"// c\r\n910,-6,\"ST01\"\r\n1");
        assert_eq!(f.cells, [910, -6, i32::MIN, 1]);
        assert_eq!(f.strings, [b"ST01".to_vec()]);
    }
    #[test]
    fn ini() {
        let m = parse_ini(b"[Text]\n;x\nA_B = \"q\"\n");
        assert_eq!(m[&("text".to_string(), "a_b".to_string())], "q");
    }
}
