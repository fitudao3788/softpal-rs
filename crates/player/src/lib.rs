//! The player: a window, sound and input for the engine.
use library::Library;
pub use library::System;
use settings::{Choice, ORIGINAL, Rate, SHARP, Settings};
use softbuffer::Context;
use softpal_core::{
    cursor,
    engine::{Engine, Event, Input, PAGES, keys},
    render::{Frame, Layer},
    scene::{height, width},
    storage::Disk,
    tween::{Motion, Tween},
};
use softpal_gpu::Scaler;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError, channel},
    },
    time::{Duration, Instant},
};
use touch::Touch;
use ui::{Act, Facts, Panel, Ui};
use view::View;
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, OwnedDisplayHandle},
    keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey},
    window::{CustomCursor, Fullscreen, Window, WindowId},
};

mod app;
mod audio;
#[cfg(not(target_os = "android"))]
mod command_line;
mod desktop;
mod keyboard;
mod library;
mod options;
mod raster;
mod scale;
mod settings;
mod touch;
mod ui;
mod view;

use app::*;
#[cfg(not(target_os = "android"))]
use command_line::*;
use desktop::*;
use keyboard::*;
use options::*;

/// The system gives the player the whole screen, and it is used with fingers.
const MOBILE: bool = cfg!(any(target_os = "android", target_os = "ios"));
const NAME: &str = "softpal-rs";

fn title_of(game: &Path) -> String {
    game.canonicalize()
        .ok()
        .and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
        .unwrap_or_else(|| NAME.into())
}

/// Starts with the list of games, which is kept in the folder.
pub fn run_library(el: EventLoop<()>, dir: PathBuf, system: Arc<dyn System>) -> Result<(), String> {
    let library = Some(dir);
    run(
        el,
        Options {
            library,
            ..Default::default()
        },
        Some(system),
    )
}

fn run(el: EventLoop<()>, opt: Options, system: Option<Arc<dyn System>>) -> Result<(), String> {
    // Small pieces of work on many threads cost more than they save.
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(std::thread::available_parallelism().map_or(1, |n| n.get()).min(4))
        .build_global();
    let engine = opt
        .game
        .as_ref()
        .map(|(game, save)| Engine::new(game, save))
        .transpose()?;
    let title = opt.game.as_ref().map_or(NAME.into(), |(game, _)| title_of(game));
    let library = opt
        .library
        .clone()
        .zip(system)
        .map(|(dir, system)| Library::load(Arc::new(Disk(dir)), system));
    let context = Context::new(el.owned_display_handle()).map_err(|e| e.to_string())?;
    let place = opt.game.as_ref().map(|g| &g.1).or(opt.library.as_ref());
    let mut settings = Settings::load(Arc::new(Disk(place.expect("neither a game nor a list").clone())));
    opt.adjust(&mut settings);
    let now = Instant::now();
    let mut app = App {
        audio: engine.as_ref().and_then(|_| audio::Audio::new()),
        engine,
        game: String::new(),
        library,
        chosen: None,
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
        touch: Touch::default(),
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
        ended: false,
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
    app.go_on();
    el.run_app(&mut app).map_err(|e| e.to_string())
}

/// Starts as the command line says.
#[cfg(not(target_os = "android"))]
pub fn start() -> std::process::ExitCode {
    let done = options().and_then(|opt| {
        run(
            EventLoop::new().map_err(|e| e.to_string())?,
            opt,
            Some(Arc::new(Computer)),
        )
    });
    match done {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            error(&e);
            std::process::ExitCode::FAILURE
        }
    }
}
