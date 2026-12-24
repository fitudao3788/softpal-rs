#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
use settings::{Choice, ORIGINAL, Rate, SHARP, Settings, parse_scaler, parse_switch};
use softbuffer::Context;
use softpal_core::{
    cursor,
    engine::{Engine, Event, Input, PAGES, force_size, keys},
    render::{Frame, Layer},
    scene::{height, width},
    tween::{Motion, Tween},
};
use softpal_gpu::Scaler;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, channel},
    },
    time::{Duration, Instant},
};
use ui::{Act, Facts, Panel, Ui};
use view::View;
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, OwnedDisplayHandle},
    keyboard::{KeyCode, ModifiersState, PhysicalKey},
    window::{CustomCursor, Fullscreen, Window, WindowId},
};

mod app;
mod audio;
mod desktop;
mod keyboard;
mod options;
mod raster;
mod scale;
mod settings;
mod ui;
mod view;

use app::*;
use desktop::*;
use keyboard::*;
use options::*;

fn run() -> Result<(), String> {
    let opt = options()?;
    // Small pieces of work on many threads cost more than they save.
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(std::thread::available_parallelism().map_or(1, |n| n.get()).min(4))
        .build_global();
    let mut engine = Engine::new(&opt.game, &opt.save).map_err(|e| format!("{}: {e}", opt.game.display()))?;
    engine.debug = opt.debug;
    let title = opt
        .game
        .canonicalize()
        .ok()
        .and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "softpal-rs".into());
    let el = EventLoop::new().map_err(|e| e.to_string())?;
    let context = Context::new(el.owned_display_handle()).map_err(|e| e.to_string())?;
    let mut settings = Settings::load(&opt.save);
    // For this run; it is remembered once something is changed in the settings.
    if let Some(c) = &opt.gpu {
        settings.choice = c.clone()
    }
    if let Some(scaler) = opt.scaler {
        settings.scaler = scaler
    }
    if let Some(r) = opt.rate {
        settings.rate = r
    }
    if let Some(s) = opt.sync {
        settings.sync = s
    }
    let now = Instant::now();
    let mut app = App {
        engine,
        audio: audio::Audio::new(),
        caption: title.clone(),
        title,
        opt,
        context,
        view: None,
        settings,
        broken: false,
        renew: false,
        ready: false,
        ui: Ui::new(),
        cards: vec![],
        listing: None,
        pointer: None,
        shown: None,
        dirty: true,
        motion: Motion::default(),
        tween: None,
        refresh: (0, None),
        step: (Instant::now(), FRAME),
        paint: Instant::now(),
        between: 0,
        came: None,
        gaps: vec![],
        input: Input {
            mouse: (-1, -1),
            ..Default::default()
        },
        mods: ModifiersState::empty(),
        scroll: 0.0,
        clock: Duration::ZERO,
        ticked: now,
        debug: Debug::default(),
        typing: false,
        active: true,
        rested: Duration::ZERO,
        resting: false,
        quit: false,
        nudge: 0,
        wish: None,
        stay: false,
        size: PhysicalSize::default(),
        sized: None,
        wanted: PhysicalSize::default(),
        next: now,
        moved: now,
        frames: 0,
        busy: Duration::ZERO,
        worst: Duration::ZERO,
    };
    el.run_app(&mut app).map_err(|e| e.to_string())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            error(&e);
            std::process::ExitCode::FAILURE
        }
    }
}
