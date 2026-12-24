//! What the player remembers besides the saves of the game.
use softpal_core::storage::Folder;
use softpal_gpu::Scaler;
use std::sync::Arc;

pub const SHARP: f32 = 0.8;

#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Auto,
    Cpu,
    Card(String),
}

impl Choice {
    pub fn parse(s: &str) -> Self {
        match s.trim() {
            "" | "auto" => Self::Auto,
            "cpu" => Self::Cpu,
            n => Self::Card(n.into()),
        }
    }
    pub fn text(&self) -> &str {
        match self {
            Self::Auto => "auto",
            Self::Cpu => "cpu",
            Self::Card(n) => n,
        }
    }
}

pub fn parse_scaler(s: &str) -> Option<Scaler> {
    match s.trim() {
        "bilinear" => Some(Scaler::Bilinear),
        "fsr" => Some(Scaler::Fsr),
        _ => None,
    }
}

pub fn parse_switch(s: &str) -> Option<bool> {
    match s.trim() {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// How many pictures a second there may be while something moves. The original has 60.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rate {
    Screen,
    Most(u32),
}

pub const ORIGINAL: Rate = Rate::Most(60);

impl Rate {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "auto" => Some(Self::Screen),
            n => n.parse().ok().filter(|n| *n >= 60).map(Self::Most),
        }
    }
    pub fn text(self) -> String {
        match self {
            Self::Screen => "auto".into(),
            Self::Most(n) => n.to_string(),
        }
    }
    /// The rate on a screen. `None` if that is not worth more than the pictures of the game.
    pub fn on(self, screen: u32) -> Option<u32> {
        Some(match self {
            Self::Screen => screen,
            Self::Most(n) => n.min(screen),
        })
        .filter(|n| screen >= 70 && *n > 60)
    }
}

const FILE: &str = "softpal-rs.cfg";

/// What is remembered besides the saves of the game.
#[derive(Clone)]
pub struct Settings {
    /// Where they are kept.
    folder: Arc<dyn Folder>,
    pub choice: Choice,
    pub scaler: Scaler,
    pub sharp: f32,
    pub rate: Rate,
    pub sync: bool,
}

impl Settings {
    pub fn load(folder: Arc<dyn Folder>) -> Self {
        Self {
            folder: folder.clone(),
            choice: Choice::Auto,
            scaler: Scaler::default(),
            sharp: SHARP,
            rate: Rate::Screen,
            sync: true,
        }
        .of_game(folder)
    }
    /// The settings of the game with this folder for saves. What it does not have is taken from these.
    pub fn of_game(&self, folder: Arc<dyn Folder>) -> Self {
        let mut settings = Self {
            folder,
            ..self.clone()
        };
        let kept = settings.folder.read(FILE).unwrap_or_default();
        for l in String::from_utf8_lossy(&kept).lines() {
            match l.split_once('=') {
                Some(("gpu", v)) => settings.choice = Choice::parse(v),
                Some(("scale", v)) => settings.scaler = parse_scaler(v).unwrap_or_default(),
                Some(("sharp", v)) => {
                    settings.sharp = v
                        .trim()
                        .parse()
                        .map_or(SHARP, |p: f32| (p / 100.0).clamp(0.0, 1.0))
                }
                Some(("fps", v)) => settings.rate = Rate::parse(v).unwrap_or(Rate::Screen),
                Some(("vsync", v)) => settings.sync = parse_switch(v).unwrap_or(true),
                _ => {}
            }
        }
        settings
    }
    pub fn store(&self) {
        let scale = match self.scaler {
            Scaler::Bilinear => "bilinear",
            Scaler::Fsr => "fsr",
        };
        if let Err(error) = self.folder.write(
            FILE,
            format!(
                "gpu={}\nscale={scale}\nsharp={:.0}\nfps={}\nvsync={}\n",
                self.choice.text(),
                self.sharp * 100.0,
                self.rate.text(),
                if self.sync { "on" } else { "off" }
            )
            .as_bytes(),
        ) {
            eprintln!("{}/{FILE}: {error}", self.folder.place())
        }
    }
}
