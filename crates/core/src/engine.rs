//! Game runtime: executes the script, owns the scene and emits audio/system events.
use crate::save::{SaveFile, SystemFile};
use crate::{
    anim::{Anim, Offset, ease},
    code,
    font::{Flow, layout},
    movie::{Movie, MovieInput},
    pac::{Assets, u32_at},
    render::{self, Cache, Frame, Ink, Layer, Pixels, Reveal, Shared},
    scene::*,
    storage::{Disk, Folder, Location},
    syscalls::SYSCALLS,
    tables::{Tables, sjis},
    vm::{FrameKind, Step, Vm},
};
pub use inspect::PAGES;
use std::path::Path;
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{Arc, OnceLock},
};
use weather::Weather;

mod actions;
mod buttons;
mod commands;
mod content;
mod extra;
mod history;
mod inspect;
mod parse;
mod persist;
mod picture;
mod resume;
mod sound;
mod sprites;
mod state;
mod text;
mod thumbnail;
mod waiting;
mod weather;

use content::*;
use extra::*;
use parse::*;
use picture::*;
use sound::*;
use sprites::*;
use state::*;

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

pub struct Engine {
    pub assets: Assets,
    pub tables: Tables,
    pub state: State,
    system: SystemFile,
    /// Seen flags of files that FILE.DAT does not list.
    extra_access: Vec<(String, u8)>,
    snapshot: Option<SaveFile>,
    /// The memory that all saves share, as it was then.
    snapshot_work: Vec<i32>,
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
    save_dir: Arc<dyn Folder>,
    ini: HashMap<(String, String), String>,
    names: HashMap<(u8, u8), (usize, &'static str)>,
    pub skip: bool,
    pub auto: bool,
    /// The picture on the screen, and its pixels once something asked for them.
    last: (Arc<Frame>, OnceLock<Pixels>),
    /// The old picture of a screen change.
    from: Option<Pixels>,
    effect: Option<Fx>,
    pub unimplemented: BTreeMap<(u8, u8), u32>,
    pub trace: bool,
    pub fault: Option<String>,
    rng: u64,
    graphics: HashMap<String, Graphic>,
    quit: bool,
    yielded: bool,
    dir: Arc<dyn Folder>,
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

/// Section and key, and the value.
type Ini = HashMap<(String, String), String>;

fn setting(ini: &Ini, section: &str, key: &str, default: i32) -> i32 {
    ini.get(&(section.to_string(), key.to_string()))
        .map_or(default, |v| number(v.as_bytes()))
}

fn choose_size(ini: &Ini) {
    let size = |a: &str, b: &str| {
        Some((setting(ini, "graphics", a, 0), setting(ini, "graphics", b, 0))).filter(|s| s.0 > 0 && s.1 > 0)
    };
    let (w, h) = size("def_bk_width", "def_bk_height")
        .or_else(|| size("def_cg_width", "def_cg_height"))
        .map_or((1280, 720), |(w, h)| (w as u32, h as u32));
    let (w, h) = forced_size().unwrap_or((w, h));
    set_size(w, h)
}

/// Scripts load the fonts themselves, but text may come first. Gives back the font to begin with.
fn load_fonts(assets: &mut Assets, ini: &Ini) -> i32 {
    let named = |k: &str, d: &str| {
        ini.get(&("text".to_string(), k.to_string()))
            .filter(|v| !v.is_empty())
            .cloned()
            .unwrap_or_else(|| d.into())
    };
    assets.load_font(&named("add_fontname", "DEFAULT_FONT"));
    assets.load_symbols(&named("ex_fontname", "FONT_EX"));
    let font_type = if assets.fonts.has_packed() {
        setting(ini, "initialize", "def_font_type", crate::font::BUNDLED)
    } else {
        0
    };
    if (0..4).contains(&font_type) || !assets.fonts.has_packed() {
        crate::font::warm_up()
    }
    font_type
}

/// Volumes and speeds as long as the player has not changed them.
fn first_settings(ini: &Ini, mut fresh: SystemFile) -> SystemFile {
    for (i, key, d) in [
        (MASTER, "master", 100),
        (BGM, "bgm", 50),
        (BGV, "bgv", 30),
        (VOICE, "voice", 80),
        (SE, "se", 80),
        (SE + 1, "se", 80),
        (SE + 2, "se", 80),
    ] {
        fresh.volumes[i] = setting(ini, "initialize", &format!("def_{key}_volume"), d) * 100;
    }
    (fresh.config[TEXT_SPEED], fresh.config[AUTO_SPEED]) = (
        setting(ini, "initialize", "def_text_speed", 50),
        setting(ini, "initialize", "def_auto_speed", 50),
    );
    fresh
}

impl Engine {
    pub fn new(dir: &Path, save_dir: &Path) -> Result<Self, String> {
        Self::open(
            Arc::new(Disk(dir.to_path_buf())),
            Arc::new(Disk(save_dir.to_path_buf())),
        )
        .map_err(|error| format!("{}: {error}", dir.display()))
    }
    pub fn open(dir: Arc<dyn Folder>, save_dir: Arc<dyn Folder>) -> Result<Self, String> {
        let mut assets = Assets::from_folder(&dir).map_err(|error| error.to_string())?;
        let tables = Tables::load(&assets)?;
        let ini = assets.get("SYSTEM.INI").map(parse_ini).unwrap_or_default();
        choose_size(&ini);
        let font_type = load_fonts(&mut assets, &ini);
        let look = (
            setting(&ini, "initialize", "font_size", 28),
            font_type,
            setting(&ini, "initialize", "def_font_effect", 1),
        );
        let vm = Vm::new(&tables);
        let nfiles = (tables.files.len() - 16) / 32;
        let ntexts = u32_at(&tables.text, 12).unwrap_or(0) as usize;
        let script = tables.code.get(1).copied().unwrap_or(0) as i32;
        let system = save_dir
            .read("system.dat")
            .ok()
            .and_then(|bytes| SystemFile::parse(&bytes, script, ntexts, nfiles))
            .unwrap_or_else(|| first_settings(&ini, SystemFile::new(script, ntexts, nfiles)));
        let extra_access = save_dir
            .read("access.dat")
            .map(|b| crate::save::parse_access(&b))
            .unwrap_or_default();
        let mut state = Self::blank(vm);
        (state.font_size, state.font_type, state.font_effect) = look;
        state.text.size = look.0;
        state.vm.work_mem_mut().copy_from_slice(&system.work);
        let listed = SYSCALLS.iter().map(|&(c, f, n, s)| ((c, f), (n as usize, s)));
        let unlisted = code::unlisted_arguments(&tables.code);
        let names = unlisted
            .into_iter()
            .map(|(command, n)| (command, (n, "?")))
            .chain(listed)
            .collect();
        let mut engine = Self {
            assets,
            tables,
            state,
            system,
            extra_access,
            snapshot: None,
            snapshot_work: vec![],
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
            save_dir,
            ini,
            names,
            skip: false,
            auto: false,
            last: Default::default(),
            from: None,
            effect: None,
            unimplemented: BTreeMap::new(),
            trace: false,
            fault: None,
            graphics: HashMap::new(),
            rng: 0x9e37_79b9_7f4a_7c15,
            quit: false,
            yielded: false,
            dir,
            movies: HashMap::new(),
            ext: Extra::default(),
            debug: false,
            log: VecDeque::new(),
        };
        engine.graphics = engine
            .assets
            .get("GRAPHIC.DAT")
            .map(|b| {
                let mut b = b.to_vec();
                crate::crypt::decrypt(&mut b);
                parse_graphics(&b)
            })
            .unwrap_or_default();
        engine.push_volumes();
        Ok(engine)
    }

    fn blank(vm: Vm<Block>) -> State {
        let mut state = State {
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
            state
                .sprites
                .insert(TEXT_SLOT + i, Sprite::new(Source::Solid(1, 1, 0), 0, TEXT_Z));
        }
        state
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

    // ---- scene helpers --------------------------------------------------------------------
    fn fast(&self) -> bool {
        self.state.scene_skip.is_some()
    }

    fn skipping(&self) -> bool {
        self.fast() || self.skip || self.input.ctrl
    }

    pub fn tick(&mut self, now: u64, input: Input) {
        self.state.now = now.max(self.state.now);
        self.input = input;
        self.keys();
        if self.finished() {
            return;
        }
        if self
            .effect
            .is_some_and(|f| self.state.now >= f.start + f.dur as u64)
        {
            self.effect = None
        }
        let (depth, mut busy) = (self.state.vm.frames.len(), false);
        if self.effect.is_none() && self.state.now >= self.state.locked {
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
            && self.effect.is_none()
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

    fn open_movie(&mut self, key: i32, name: &str, looped: bool) -> bool {
        let input = match self.assets.locate(&format!("{name}.MPG")) {
            Some((p, start, len)) => MovieInput {
                place: p.clone(),
                start,
                len,
            },
            // The game also ships the same movies as WMV, which is not needed.
            None => match MovieInput::file(Location {
                folder: self.dir.inside("movie"),
                name: format!("{}.mpg", name.to_ascii_lowercase()),
            }) {
                Ok(i) => i,
                Err(_) => return false,
            },
        };
        match Movie::open(&input, self.state.now, looped, key < 0) {
            Ok(movie) => {
                self.movies.insert(key, movie);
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
                Step::Syscall(category, function) => {
                    self.run_command(category, function);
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

    /// Idle time after which the pointer should be hidden, as chosen on the settings screen.
    pub fn cursor_timeout(&self) -> Option<std::time::Duration> {
        let ms = self.system.config[CURSOR_TIME];
        (ms > 0).then(|| std::time::Duration::from_millis(ms as u64))
    }

    /// Skips unread text as well, regardless of the player's setting.
    pub fn force_skip(&mut self) {
        (self.skip, self.system.config[SKIP_UNREAD]) = (true, 1)
    }

    fn note(&mut self, c: u8, f: u8) {
        *self.unimplemented.entry((c, f)).or_default() += 1
    }

    pub fn syscall_name(&self, c: u8, f: u8) -> &'static str {
        self.names.get(&(c, f)).map_or("?", |n| n.1)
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
