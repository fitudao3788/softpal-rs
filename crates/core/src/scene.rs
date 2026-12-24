//! Retained scene: pixels are resolved lazily by the renderer.
use crate::anim::{Anim, Offset};

/// Size of the screen the game was made for. One process runs one game at a time, which sets this at its start.
static SIZE: [std::sync::atomic::AtomicU32; 2] = [
    std::sync::atomic::AtomicU32::new(1280),
    std::sync::atomic::AtomicU32::new(720),
];
pub fn width() -> u32 {
    SIZE[0].load(std::sync::atomic::Ordering::Relaxed)
}
pub fn height() -> u32 {
    SIZE[1].load(std::sync::atomic::Ordering::Relaxed)
}
pub fn set_size(w: u32, h: u32) {
    for (s, v) in SIZE.iter().zip([w, h]) {
        s.store(v.clamp(160, 8192), std::sync::atomic::Ordering::Relaxed)
    }
}

/// Where the pixels of a sprite come from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    File(String),
    /// ARGB fill.
    Solid(u32, u32, u32),
    /// `edge` is the outline colour, 0 for none.
    Text {
        text: Vec<u8>,
        size: u32,
        color: u32,
        edge: u32,
        effect: i32,
        font: i32,
        width: u32,
        height: u32,
    },
    /// BGRA pixels, used for save thumbnails.
    Raw(u32, u32, Vec<u8>),
    /// Current frame of the movie playing on this sprite.
    Movie(i32),
    /// Copy of a presented frame; lives only in the cache.
    Shot(u64),
    Filter(Box<Source>, u8),
    Composite(Box<Source>, Vec<Op>),
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum OpKind {
    Copy,
    Mask,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Op {
    pub kind: OpKind,
    pub src: Source,
    pub dx: i32,
    pub dy: i32,
    pub w: i32,
    pub h: i32,
    pub sx: i32,
    pub sy: i32,
}

#[derive(Clone, Debug)]
pub struct Transition {
    pub from: Option<Source>,
    pub start: u64,
    pub dur: u32,
}

/// Ripple effect: percent of the width and height, period, and when it began or is to end.
#[derive(Clone, Debug, PartialEq)]
pub struct Wave {
    pub x: i32,
    pub y: i32,
    pub period: u32,
    pub start: u64,
    pub end: Option<(u64, u32)>,
}
impl Wave {
    /// Phase 0..1 and the two strengths, `None` when it has died down.
    pub fn at(&self, now: u64) -> Option<[f32; 3]> {
        let strength = match self.end {
            Some((s, d)) => {
                let t = now.saturating_sub(s);
                if t >= d as u64 {
                    return None;
                }
                1.0 - t as f32 / d as f32
            }
            None => (now.saturating_sub(self.start) as f32 / self.period.max(1) as f32).min(1.0),
        };
        let phase = (now % self.period.max(1) as u64) as f32 / self.period.max(1) as f32;
        Some([
            phase,
            self.x as f32 / 100.0 * strength,
            self.y as f32 / 100.0 * strength,
        ])
    }
}
/// Displacement of `n` rows or columns, as a fraction of the other dimension.
pub fn ripple(n: usize, phase: f32, amount: f32) -> Vec<f32> {
    let u = amount.clamp(0.0, 0.99);
    (0..n)
        .map(|i| {
            let v = (i as f32 + 0.5) / n as f32 * 180.0 + 360.0 * (1.0 - u) * phase;
            (v * std::f32::consts::PI / (180.0 * (1.0 - u))).sin() * 0.1 * u
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct Shake {
    pub kind: i32,
    pub amp: i32,
    pub start: u64,
    pub dur: i32,
}

/// Ties a sprite to another one: factors and offsets relative to the parent.
#[derive(Clone, Debug)]
pub struct Relation {
    pub parent: i32,
    pub scale: f32,
    pub rot: [i32; 3],
    pub color: [i32; 4],
}

#[derive(Clone, Debug)]
pub struct Sprite {
    pub src: Source,
    pub file: i32,
    /// Name `file` had when the sprite was made.
    pub name: String,
    /// Value the script attached.
    pub user: i32,
    /// Movie that starts again at its end.
    pub looped: bool,
    pub rel: Option<Relation>,
    /// Pictures drawn into this one, as recorded in save files: kind, source, dx, dy, sx, sy, w, h.
    pub ops: [[i32; 8]; 8],
    /// Smaller is closer to the viewer.
    pub z: i32,
    pub x: i32,
    pub y: i32,
    pub depth: i32,
    pub ox: i32,
    pub oy: i32,
    pub scale: f32,
    pub rot: [i32; 3],
    pub center: (i32, i32),
    pub color: u32,
    /// Sheet cell for button states (column, row).
    pub cell: (i32, i32),
    pub rect: Option<[i32; 4]>,
    pub visible: bool,
    pub locked: bool,
    pub blend: i32,
    /// 0 none, 1 sepia, 2 grey, 5..=12 blur.
    /// Colour filters and blurs in the order they were applied.
    pub filters: Vec<u8>,
    pub act: Offset,
    pub anim: Option<Anim>,
    pub anim_pending: bool,
    pub anim_off: Offset,
    pub shake: Option<Shake>,
    pub wave: Option<Wave>,
    pub trans: Option<Transition>,
    pub closing: bool,
}

impl Sprite {
    pub fn new(src: Source, file: i32, z: i32) -> Self {
        Self {
            src,
            file,
            name: String::new(),
            user: 0,
            looped: false,
            rel: None,
            ops: [[0; 8]; 8],
            z,
            x: 0,
            y: 0,
            depth: 0,
            ox: 0,
            oy: 0,
            scale: 1.0,
            rot: [0; 3],
            center: (0, 0),
            color: !0,
            cell: (0, 0),
            rect: None,
            visible: false,
            locked: false,
            blend: 0,
            filters: vec![],
            act: Offset::default(),
            anim: None,
            anim_pending: false,
            anim_off: Offset::default(),
            shake: None,
            wave: None,
            trans: None,
            closing: false,
        }
    }
}

/// One resolved quad, back to front.
#[derive(Clone, Debug)]
pub struct Draw {
    /// Names the same thing in successive pictures; 0 for what does not move evenly.
    pub id: i64,
    pub src: Source,
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    /// Radians.
    pub rot: f32,
    pub color: u32,
    pub cell: (i32, i32),
    pub rect: Option<[i32; 4]>,
    pub blend: i32,
    /// Phase and strength of a ripple.
    pub wave: Option<[f32; 3]>,
}
impl Draw {
    pub fn image(src: Source, x: f32, y: f32) -> Self {
        Self {
            id: 0,
            src,
            x,
            y,
            scale: 1.0,
            rot: 0.0,
            color: !0,
            cell: (0, 0),
            rect: None,
            blend: 0,
            wave: None,
        }
    }
}
