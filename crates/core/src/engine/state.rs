//! Everything a running game remembers.
use super::*;

#[derive(Clone, Default)]
pub(super) struct TextBox {
    /// The script has defined the window.
    pub(super) ready: bool,
    pub(super) size: i32,
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) w: i32,
    pub(super) h: i32,
    pub(super) name_x: i32,
    pub(super) name_y: i32,
    pub(super) spacing: i32,
    pub(super) fg: u32,
    pub(super) edge: u32,
    pub(super) name: Vec<u8>,
    pub(super) body: Vec<u8>,
    pub(super) voice: String,
    pub(super) visible: bool,
    pub(super) start: u64,
    pub(super) done_at: Option<u64>,
    /// The text is complete and waits for the reader, and whether the waiting icon is shown.
    pub(super) waiting: bool,
    pub(super) icon: bool,
    /// Display time in ms, and the length of the text in pixels plus the soft edge.
    pub(super) dur: u32,
    pub(super) length: i32,
    pub(super) btn_group: Option<i32>,
    /// This text had been read before.
    pub(super) seen: bool,
    /// Colours of this speaker.
    pub(super) tint: Option<(u32, u32)>,
    /// Novel mode: paragraphs share the page x, y, w, h.
    pub(super) novel: bool,
    pub(super) page_at: [i32; 4],
    pub(super) page: Vec<u8>,
    /// Bytes of `page` above the current paragraph, whether that had a speaker, and its bottom.
    pub(super) above: usize,
    pub(super) named: bool,
    pub(super) used: i32,
}

impl TextBox {
    /// Length in characters.
    pub(super) fn units(&self) -> u64 {
        (self.length / self.size.max(1)).max(0) as u64
    }
}

#[derive(Clone)]
pub(super) struct Button {
    pub(super) click: i32,
    pub(super) over: i32,
    pub(super) leave: i32,
    pub(super) enabled: bool,
    pub(super) toggle: i32,
    /// 1: reacts to a press, 2: also while the mouse button stays down.
    pub(super) flags: i32,
    /// 0: idle, 1: pointed at, 2: pressed.
    pub(super) look: i32,
}

#[derive(Clone, Default)]
pub(super) struct Group {
    pub(super) active: bool,
    pub(super) sounds: [i32; 2],
    pub(super) buttons: BTreeMap<i32, Button>,
    pub(super) hover: Option<i32>,
    pub(super) entered: Option<i32>,
    pub(super) pushed: i32,
    pub(super) onmouse: i32,
    pub(super) offmouse: i32,
    pub(super) lock_until: Option<u64>,
    /// The mouse button is up, which ends dragging.
    pub(super) released: bool,
    /// Pressed button and the end of its sound, once that has started.
    pub(super) down: Option<(i32, Option<u64>)>,
}

#[derive(Clone)]
pub(super) struct Choice {
    pub(super) text: i32,
    pub(super) label: i32,
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) flags: i32,
    pub(super) cell: i32,
}

#[derive(Clone)]
pub(super) struct Section {
    pub(super) kind: u8,
    pub(super) target: i32,
    pub(super) params: [i32; 10],
    pub(super) dur: u32,
}

#[derive(Clone, Default)]
pub(super) struct Action {
    pub(super) mode: u8,
    pub(super) start: u64,
    pub(super) lines: BTreeMap<i32, Vec<Section>>,
    pub(super) done: Vec<(i32, usize)>,
    pub(super) loops: i32,
}

/// A sound with its original arguments; `args` are loop points (music) or the category (effects).
#[derive(Clone)]
pub(super) struct Playing {
    pub(super) name: String,
    pub(super) file: i32,
    pub(super) looped: bool,
    pub(super) volume: i32,
    pub(super) until: u64,
    pub(super) flags: i32,
    pub(super) args: [i32; 3],
    pub(super) pan: i32,
    pub(super) paused: bool,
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
    pub(super) strings: Vec<Vec<u8>>,
    pub(super) next_string: usize,
    pub(super) sprites: BTreeMap<i32, Sprite>,
    pub(super) queue: Vec<(i32, bool)>,
    pub(super) priority: i32,
    pub(super) text: TextBox,
    pub(super) groups: Vec<Group>,
    pub(super) choices: Vec<Choice>,
    pub(super) select: [i32; 4],
    pub(super) select_proc: [i32; 3],
    pub(super) select_hover: Option<usize>,
    /// Choice the arrow keys moved to, and whether the choices are hidden together with the text.
    pub(super) select_key: i32,
    pub(super) choices_off: bool,
    /// Depth of the choices.
    pub(super) select_z: i32,
    pub(super) actions: Vec<Action>,
    pub(super) action_cur: usize,
    pub(super) sounds: HashMap<(Bus, i32), Playing>,
    /// Effects prepared for playing: file, name, category.
    pub(super) loaded: HashMap<i32, (i32, String, i32)>,
    /// Pan of the next effect that asks for one.
    pub(super) se_pan: i32,
    /// Voice panning by speaker: sprite or screen column, is a column, file name prefix.
    pub(super) pan: Vec<(i32, bool, String)>,
    /// Background voices that pause while a voice with this prefix is heard.
    pub(super) bgv_auto: HashMap<i32, String>,
    pub(super) bgv_held: Vec<i32>,
    pub(super) timers: [u64; 2],
    pub(super) shake: Option<Shake>,
    pub(super) flash: Option<(u32, u64, u32)>,
    pub(super) thread: Option<(i32, bool)>,
    pub(super) sys_btn: BTreeMap<i32, (i32, bool)>,
    pub(super) scene_skip: Option<i32>,
    /// Buttons and shortcuts are dead until then.
    pub(super) locked: u64,
    pub(super) files: Vec<Option<CsvFile>>,
    pub(super) title: i32,
    pub(super) font_type: i32,
    pub(super) font_effect: i32,
    /// Label called after a save was loaded.
    pub(super) after: Option<i32>,
    /// The script forbids taking new save points.
    pub(super) no_save: bool,
    /// Thumbnails are pixelated.
    pub(super) mosaic: i32,
    pub(super) icon_mode: i32,
    /// Milliseconds per picture of the waiting icons.
    pub(super) icon_ms: [i32; 3],
    /// Start of the waiting icons' animation.
    pub(super) icon_at: u64,
    pub(super) clear_action: [bool; 8],
    pub(super) font_size: i32,
    /// Portrait windows: sprite, z offset, centre x, bottom y.
    pub(super) faces: [[i32; 4]; 8],
    pub(super) copies: HashMap<i32, Source>,
    pub(super) shots: u64,
    /// Buttons that mirror engine state: skip, voice replay, auto, voice present.
    pub(super) linked: [Option<(usize, i32)>; 4],
    /// Sample text of the settings screen.
    pub(super) preview: Option<Preview>,
    /// name dx,dy / text dx,dy / icon dx,dy / gap / colour / hover colour
    pub(super) hist: [i32; 9],
    pub(super) hist_rect: [i32; 4],
    pub(super) hist_icon: i32,
    pub(super) save_text: Vec<u8>,
    /// Size, colour and outline colour.
    pub(super) save_font: (i32, u32, u32),
    pub(super) save_type: i32,
    pub(super) save_effect: i32,
    pub(super) thumb: (u32, u32),
    pub(super) save_rect: (u32, u32),
    /// Snow and petals.
    pub(super) weather: [Option<Weather>; 2],
    /// Ripple of everything behind a layer: arguments and state.
    pub(super) raster: Option<([i32; 4], Wave)>,
    pub(super) select_lock: bool,
    /// Volume changes under way: from, to, start, duration.
    pub(super) fades: HashMap<(Bus, i32), (i32, i32, u64, u32)>,
    /// Music prepared for playing: file, name, loop points.
    pub(super) loaded_bgm: HashMap<i32, (i32, String, [i32; 3])>,
    pub(super) bgv_off: Vec<i32>,
    pub(super) set_aside: Option<(usize, Action)>,
    /// Picture used instead of the screen for the next saves.
    pub(super) thumb_file: Option<String>,
}

/// Screen change under way. Its second half has begun once the new picture was captured.
#[derive(Clone, Copy)]
pub(super) struct Fx {
    pub(super) start: u64,
    pub(super) dur: u32,
    pub(super) kind: i32,
    pub(super) click: bool,
    pub(super) half: bool,
}

/// Open backlog screen.
#[derive(Clone, Default)]
pub(super) struct HistoryView {
    pub(super) pos: usize,
    pub(super) top: usize,
    pub(super) shown: usize,
    pub(super) height: i32,
    pub(super) hover: Option<usize>,
    pub(super) z: i32,
}

/// Sample text of the settings screen, shown over and over at the current speed.
#[derive(Clone)]
pub(super) struct Preview {
    pub(super) text: Vec<u8>,
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) w: i32,
    pub(super) z: i32,
    pub(super) start: u64,
    pub(super) until: Option<u64>,
}

#[derive(Clone, Default)]
pub(super) struct History {
    pub(super) name: Vec<u8>,
    pub(super) text: Vec<u8>,
    pub(super) voice: String,
}
