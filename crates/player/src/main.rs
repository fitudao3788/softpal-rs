#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod audio;
mod raster;
mod scale;
mod ui;
mod view;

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
use view::{Choice, ORIGINAL, Rate, SHARP, Settings, View};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, OwnedDisplayHandle},
    keyboard::{KeyCode, ModifiersState, PhysicalKey},
    window::{CustomCursor, Fullscreen, Window, WindowId},
};

const FRAME: Duration = Duration::from_nanos(16_666_667);

struct Options {
    game: PathBuf,
    save: PathBuf,
    fullscreen: bool,
    exit_after: Option<u64>,
    behind: bool,
    debug: bool,
    gpu: Option<Choice>,
    scaler: Option<Scaler>,
    rate: Option<Rate>,
    sync: Option<bool>,
    todo: Vec<(u64, String)>,
}

/// Debug view: page and first line, `None` while closed.
#[derive(Default)]
struct Debug {
    page: Option<usize>,
    top: usize,
    lines: usize,
    last: usize,
    paused: bool,
    step: bool,
}

struct App {
    engine: Engine,
    audio: Option<audio::Audio>,
    opt: Options,
    title: String,
    context: Context<OwnedDisplayHandle>,
    view: Option<View>,
    settings: Settings,
    /// The graphics card failed, so the processor paints for the rest of the session.
    broken: bool,
    /// The window has to be made anew for something else to paint it.
    renew: bool,
    ready: bool,
    ui: Ui,
    /// Names of the cards, and where they come from while the processor paints.
    cards: Vec<String>,
    listing: Option<Receiver<Vec<String>>>,
    pointer: Option<(Option<String>, i32, i32)>,
    /// Text of the title bar.
    caption: String,
    shown: Option<Arc<Frame>>,
    /// The window needs the picture even if it did not change.
    dirty: bool,
    motion: Motion,
    /// The way to the shown picture while something moves. It arrives one step late.
    tween: Option<Tween>,
    /// Rate of the screen and when that was looked up.
    refresh: (u32, Option<Instant>),
    /// When the last step was and how long after the one before.
    step: (Instant, Duration),
    /// When the next picture between two steps is due.
    paint: Instant,
    between: u64,
    /// For tests: when the last picture came and the time between two while something moves, in ms.
    came: Option<Instant>,
    gaps: Vec<f32>,
    input: Input,
    mods: ModifiersState,
    scroll: f64,
    /// Game time, which stands still while paused.
    clock: Duration,
    ticked: Instant,
    debug: Debug,
    typing: bool,
    /// Without the focus the game goes on but gets no input.
    active: bool,
    /// How long the game stood still behind a panel.
    rested: Duration,
    /// The panel is there and the game knows.
    resting: bool,
    quit: bool,
    /// Steps that the game may take behind a panel.
    nudge: u32,
    /// Whether the full screen was asked for, until the game answers.
    wish: Option<bool>,
    /// For tests, which send events while the real pointer is elsewhere.
    stay: bool,
    /// Last window size, when it changed and what was asked for because of its proportions.
    size: PhysicalSize<u32>,
    sized: Option<Instant>,
    wanted: PhysicalSize<u32>,
    next: Instant,
    moved: Instant,
    frames: u64,
    busy: Duration,
    worst: Duration,
}

impl App {
    fn frame(&mut self, el: &ActiveEventLoop) {
        let t = Instant::now();
        let Some(v) = &mut self.view else { return };
        match v.ready(&self.context) {
            Ok(true) => {
                if !std::mem::replace(&mut self.ready, true) {
                    let (other, name) = (v.substituted(), v.name());
                    if self.broken {
                        self.say("GPUを使えなくなったため CPU で描画します")
                    } else if other {
                        self.say(&format!("設定したGPUを使えないため {name} で描画します"))
                    }
                }
            }
            // The game waits meanwhile.
            Ok(false) => {
                self.ticked = t;
                return;
            }
            Err(e) => {
                error(&format!("画面を用意できません: {e}"));
                return el.exit();
            }
        }
        let passed = t - std::mem::replace(&mut self.ticked, t);
        self.run_todo(el);
        self.settle(el);
        if self.quit
            || self
                .opt
                .exit_after
                .is_some_and(|m| (self.clock + self.rested).as_millis() as u64 >= m)
        {
            return el.exit();
        }
        if self.ui.panel().is_some() {
            // The game stands still behind a panel, and the time does not count.
            self.rested += passed;
            // The script itself switches to the full screen, so it gets a moment in which no time passes.
            if self.nudge > 0 {
                self.nudge -= 1;
                self.engine.tick(
                    self.clock.as_millis() as u64,
                    Input {
                        mouse: (-1, -1),
                        ..Default::default()
                    },
                );
                self.take_events(el);
            }
            self.show();
            return self.keep_proportions();
        }
        if self.debug.paused && !std::mem::take(&mut self.debug.step) {
            // Only the debug view reacts.
            return self.show();
        }
        self.step = (t, passed);
        self.clock += if self.debug.paused { FRAME } else { passed };
        let now = self.clock.as_millis() as u64;
        let held = Input {
            mouse: self.input.mouse,
            mouse_down: self.input.mouse_down,
            ctrl: self.input.ctrl,
            held: self.input.held,
            ..Default::default()
        };
        let mut input = std::mem::replace(&mut self.input, held);
        if !self.active {
            input = Input {
                mouse: (-1, -1),
                ..Default::default()
            }
        }
        self.engine.tick(now, input);
        self.take_events(el);
        if let Some(a) = &mut self.audio {
            a.update()
        }
        if let Some(f) = &self.engine.fault
            && self.opt.exit_after.is_none()
        {
            let m = format!("スクリプトの実行を続けられません: {f}");
            eprintln!("{m}");
            self.ui.open(Panel::Message(m, true));
        } else if self.engine.finished() {
            return el.exit();
        }
        self.show();
        self.keep_proportions();
        if let Some(View { window: w, .. }) = &self.view {
            let hide = self
                .engine
                .cursor_timeout()
                .is_some_and(|s| self.moved.elapsed() > s);
            w.set_cursor_visible(!hide);
        }
        self.frames += 1;
        self.busy += t.elapsed();
        self.worst = self.worst.max(t.elapsed());
    }
    /// Does what the game asked for.
    fn take_events(&mut self, el: &ActiveEventLoop) {
        for e in std::mem::take(&mut self.engine.events) {
            match e {
                // A script that did not know the state of the window switches the wrong way, so it is told once more.
                Event::Fullscreen(on) if self.wish.take().is_some_and(|w| w != on) => {
                    self.engine.toggle_screen(on);
                    self.nudge = 3
                }
                Event::Fullscreen(on) => self.set_fullscreen(on || self.opt.fullscreen),
                Event::Quit => el.exit(),
                Event::Resize(w, h) => {
                    if let Some(v) = &self.view {
                        let _ = v.window.request_inner_size(LogicalSize::new(w, h));
                    }
                }
                Event::Title(s) => {
                    self.caption = if s.is_empty() {
                        self.title.clone()
                    } else {
                        format!("{} - {s}", self.title)
                    };
                    if let Some(v) = &self.view {
                        v.window.set_title(&self.caption)
                    }
                }
                Event::Open(page) => open(&page),
                Event::Message(m) => {
                    eprintln!("{m}");
                    self.ui.open(Panel::Message(m, false))
                }
                Event::Pointer(x, y) => {
                    if let Some(View { window: w, .. }) = &self.view {
                        self.input.mouse = (x, y);
                        let s = w.inner_size();
                        let (ox, oy, pw, ph) = scale::fit(s.width, s.height);
                        let _ = w.set_cursor_position(PhysicalPosition::new(
                            ox as f64 + (x as f64 + 0.5) * pw as f64 / width() as f64,
                            oy as f64 + (y as f64 + 0.5) * ph as f64 / height() as f64,
                        ));
                    }
                }
                Event::Cursor(n, x, y) => {
                    self.pointer = Some((n.clone(), x, y));
                    self.set_cursor(el, n, x, y)
                }
                Event::TextInput(r) => {
                    self.typing = r.is_some();
                    let Some(View { window: w, .. }) = &self.view else {
                        continue;
                    };
                    w.set_ime_allowed(self.typing);
                    if let Some([x, y, rw, rh]) = r {
                        let s = w.inner_size();
                        let (ox, oy, pw, ph) = scale::fit(s.width, s.height);
                        let k = |v: i32, p: u32, c: u32| v as f64 * p as f64 / c as f64;
                        w.set_ime_cursor_area(
                            PhysicalPosition::new(
                                ox as f64 + k(x, pw, width()),
                                oy as f64 + k(y, ph, height()),
                            ),
                            PhysicalSize::new(k(rw, pw, width()), k(rh, ph, height())),
                        );
                    }
                }
                e => {
                    if let Some(a) = &mut self.audio {
                        a.handle(e, &self.engine.assets)
                    }
                }
            }
        }
    }
    /// Shows the picture if it changed, with the debug view and messages on top.
    fn show(&mut self) {
        let mut f = self.engine.frame();
        let dark = matches!(self.ui.panel(), Some(Panel::Quit | Panel::Message(..)));
        if dark || self.debug.page.is_some() {
            let mut g = (*f).clone();
            if let Some(p) = self.debug.page {
                self.debug.lines = self.engine.draw_inspect(&mut g, p, self.debug.top)
            }
            if dark {
                g.layers.push(Layer::Dim(1))
            }
            f = Arc::new(g);
        }
        let fast = self.rate().is_some();
        match &self.shown {
            Some(s) if Arc::ptr_eq(s, &f) || **s == *f => {
                self.motion = Motion::default();
                self.dirty |= self.tween.take().is_some();
            }
            old => {
                self.tween = old
                    .as_ref()
                    .filter(|_| fast)
                    .and_then(|o| self.motion.between(o, &f));
                (self.shown, self.dirty) = (Some(f), true);
                if self.tween.is_some() {
                    // It starts in a moment, and the picture itself follows at the end.
                    (self.dirty, self.paint) = (false, self.step.0);
                    return;
                }
            }
        }
        if self.dirty || self.view.as_ref().is_some_and(|v| v.outgrown()) {
            self.present()
        }
    }
    /// Pictures a second while something moves, if that is more than the game has.
    fn rate(&mut self) -> Option<u32> {
        let v = self.view.as_ref()?;
        // The window may have moved to another screen.
        if self
            .refresh
            .1
            .is_none_or(|t| t.elapsed() > Duration::from_secs(1))
        {
            self.refresh = (v.refresh(), Some(Instant::now()))
        }
        self.settings
            .rate
            .on(self.refresh.0)
            .filter(|_| v.enlarges_well())
    }
    /// Shows a picture between the last two steps.
    fn paint_between(&mut self) {
        let (Some(w), Some(rate)) = (&self.tween, self.settings.rate.on(self.refresh.0)) else {
            return;
        };
        let now = Instant::now();
        let (at, long) = self.step;
        let left = FRAME.saturating_sub(now - at).as_secs_f32() / long.as_secs_f32().max(0.001);
        // The screen sets the pace if it is waited for; this only keeps hidden windows from running free then.
        let waits = self.settings.sync || !self.view.as_ref().is_some_and(|v| v.hurries());
        let pause = Duration::from_secs_f64(
            if waits && self.settings.rate == Rate::Screen {
                0.8
            } else {
                1.0
            } / rate as f64,
        );
        self.paint = (self.paint + pause).max(now);
        if left <= 0.0 {
            self.tween = None;
            return self.present();
        }
        self.present_that(Arc::new(w.at(1.0 - left.min(1.0))));
        self.between += 1;
    }
    fn next_rate(&mut self) {
        self.settings.rate = if self.settings.rate == ORIGINAL {
            Rate::Screen
        } else {
            ORIGINAL
        };
        self.settings.store();
        self.refresh.1 = None;
    }
    fn say(&mut self, m: &str) {
        self.ui.say(m)
    }
    /// Tells the rest of the player that a panel came or went.
    fn settle(&mut self, el: &ActiveEventLoop) {
        let acts = self.update_ui();
        for a in acts {
            self.act(a)
        }
        let on = self.ui.panel().is_some();
        if on == self.resting {
            return;
        }
        self.resting = on;
        self.release_all();
        self.moved = Instant::now();
        if let Some(a) = &mut self.audio {
            a.hold_movie(on)
        }
        if let Some(v) = &self.view {
            v.window.set_cursor_visible(true);
            v.window.set_cursor(winit::window::CursorIcon::Default);
        }
        if !on && let Some((n, x, y)) = self.pointer.clone() {
            self.set_cursor(el, n, x, y)
        }
    }
    fn update_ui(&mut self) -> Vec<Act> {
        let Some(v) = &self.view else { return vec![] };
        if let Some(c) = v.cards() {
            if self.cards.is_empty() {
                self.cards = c.to_vec()
            }
        } else if self.ui.panel() == Some(&Panel::Settings) && self.cards.is_empty() {
            // This takes a moment, so it happens elsewhere.
            let get = self.listing.get_or_insert_with(|| {
                let (send, get) = channel();
                std::thread::spawn(move || {
                    let _ = send.send(softpal_gpu::list());
                });
                get
            });
            if let Ok(c) = get.try_recv() {
                self.cards = c
            }
        }
        let (cards, screen) = (&self.cards, self.refresh.0);
        let before = self.ui.overlay.clone();
        let acts = self.ui.update(&v.window, &self.settings, || Facts {
            painter: v.name(),
            on_card: v.enlarges_well(),
            hurries: v.hurries(),
            cards: cards.clone(),
            screen,
            full: v.window.fullscreen().is_some(),
        });
        self.dirty |= before != self.ui.overlay;
        acts
    }
    fn act(&mut self, a: Act) {
        let keep = !matches!(
            a,
            Act::Quit | Act::Close | Act::Sharp(_, false) | Act::Rate(_, false)
        );
        match a {
            Act::Quit => self.quit = true,
            Act::Close => {
                if self.ui.panel() == Some(&Panel::Settings) {
                    self.settings.store()
                }
                self.ui.close()
            }
            Act::Painter(c) => {
                self.settings.choice = c;
                (self.broken, self.renew) = (false, true)
            }
            Act::Scaler(s) => (self.settings.scaler, self.dirty) = (s, true),
            Act::Sharp(v, _) => (self.settings.sharp, self.dirty) = (v, true),
            Act::Rate(r, _) => self.settings.rate = r,
            Act::Sync(on) => (self.settings.sync, self.dirty) = (on, true),
            Act::Screen => return self.toggle_screen(),
            Act::Defaults => {
                self.renew |= self.settings.choice != Choice::Auto || self.broken;
                self.broken = false;
                (
                    self.settings.choice,
                    self.settings.scaler,
                    self.settings.sharp,
                    self.settings.rate,
                    self.settings.sync,
                    self.dirty,
                ) = (Choice::Auto, Scaler::Bilinear, SHARP, Rate::Screen, true, true);
            }
        }
        if keep {
            self.settings.store()
        }
    }
    fn run_todo(&mut self, el: &ActiveEventLoop) {
        let now = (self.clock + self.rested).as_millis() as u64;
        while let Some(i) = self.opt.todo.iter().position(|d| d.0 <= now) {
            match self.opt.todo.remove(i).1.as_str() {
                "scaler" => self.next_scaler(),
                "painter" => self.next_painter(),
                "screen" => self.toggle_screen(),
                "smooth" => self.next_rate(),
                "quit" => self.ask_to_quit(el),
                "stay" => self.stay = true,
                "settings" => self.ui.open(Panel::Settings),
                "message" => self
                    .ui
                    .open(Panel::Message("試験用のお知らせです。".into(), false)),
                "error" => self.ui.open(Panel::Message("試験用のエラーです。".into(), true)),
                "fail" => (self.broken, self.renew) = (true, true),
                d => {
                    if let Some((x, y)) = d
                        .split_once(',')
                        .and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)))
                    {
                        (
                            self.input.mouse,
                            self.input.click,
                            self.input.released,
                            self.active,
                        ) = ((x, y), true, true, true)
                    }
                }
            }
        }
    }
    fn next_scaler(&mut self) {
        (self.settings.scaler, self.dirty) = (
            if self.settings.scaler == Scaler::Bilinear {
                Scaler::Fsr
            } else {
                Scaler::Bilinear
            },
            true,
        );
        self.settings.store();
    }
    fn next_painter(&mut self) {
        let Some(v) = &self.view else { return };
        self.settings.choice = v.next(&self.settings.choice);
        self.settings.store();
        (self.broken, self.renew) = (false, true);
    }
    /// Makes the window, or makes it anew in the same place.
    fn open_window(&mut self, el: &ActiveEventLoop) {
        let old = self.view.take().map(|v| {
            (
                v.window.inner_size(),
                v.window.outer_position().ok(),
                v.window.fullscreen().is_some(),
            )
        });
        let again = old.is_some();
        let mut attr = Window::default_attributes()
            .with_title(self.caption.clone())
            .with_active(!self.opt.behind)
            .with_min_inner_size(LogicalSize::new(320.0, 180.0));
        attr = match &old {
            Some((s, _, false)) => attr.with_inner_size(*s),
            _ => attr.with_inner_size(LogicalSize::new(width() as f64, height() as f64)),
        };
        if let Some((_, Some(p), _)) = &old {
            attr = attr.with_position(*p)
        }
        if self.opt.fullscreen || old.is_some_and(|o| o.2) {
            attr = attr.with_fullscreen(Some(Fullscreen::Borderless(None)))
        }
        let choice = if self.broken {
            Choice::Cpu
        } else {
            self.settings.choice.clone()
        };
        match el
            .create_window(attr)
            .map_err(|e| e.to_string())
            .and_then(|w| View::new(w, &self.context, &choice))
        {
            Ok(v) => {
                self.ui.attach(&v.window);
                self.view = Some(v)
            }
            Err(e) => {
                error(&format!("ウィンドウを作成できません: {e}"));
                return el.exit();
            }
        }
        (self.dirty, self.renew, self.tween, self.refresh.1) = (true, false, None, None);
        if again {
            if !self.resting
                && let Some((n, x, y)) = self.pointer.clone()
            {
                self.set_cursor(el, n, x, y)
            }
            if let Some(v) = &self.view {
                v.window.set_ime_allowed(self.typing)
            }
            self.release_all();
            // Known once the card is ready, which takes a moment.
            self.ready = false;
        }
        self.measure();
        self.next = Instant::now();
    }
    fn set_cursor(&mut self, el: &ActiveEventLoop, name: Option<String>, x: i32, y: i32) {
        let Some(View { window: w, .. }) = &self.view else {
            return;
        };
        let Some(n) = name else {
            return w.set_cursor(winit::window::CursorIcon::Default);
        };
        let c = self
            .engine
            .assets
            .find(&n, &["ANI", "CUR"])
            .and_then(|(_, d)| cursor::parse(d));
        let hot = |v: i32, max: u32| v.clamp(0, max as i32 - 1) as u16;
        match c.map(|c| {
            CustomCursor::from_rgba(
                c.rgba,
                c.width as u16,
                c.height as u16,
                hot(x, c.width),
                hot(y, c.height),
            )
        }) {
            Some(Ok(s)) => w.set_cursor(el.create_custom_cursor(s)),
            _ => self.engine.report(format!("pointer {n} not usable")),
        }
    }
    /// Keys of the debug view. Returns false for all others.
    fn debug_key(&mut self, k: KeyCode) -> bool {
        let (d, n) = (&mut self.debug, PAGES.len());
        match k {
            KeyCode::Insert => {
                d.page = if d.page.is_some() { None } else { Some(d.last) };
                self.dirty = true
            }
            KeyCode::Home | KeyCode::End if d.page.is_some() => {
                d.last = (d.last + if k == KeyCode::End { 1 } else { n - 1 }) % n;
                (d.page, d.top) = (Some(d.last), 0);
            }
            KeyCode::PageUp => d.top = d.top.saturating_sub(20),
            KeyCode::PageDown => d.top = (d.top + 20).min(d.lines.saturating_sub(1)),
            KeyCode::Pause | KeyCode::KeyP => {
                d.paused = !d.paused;
                self.dirty = true
            }
            KeyCode::Period => d.step = d.paused,
            KeyCode::KeyT => {
                self.engine.trace = !self.engine.trace;
                eprintln!("trace {}", self.engine.trace)
            }
            _ => return false,
        }
        true
    }
    /// Asks before the window is closed, like the original.
    fn ask_to_quit(&mut self, el: &ActiveEventLoop) {
        if self.view.is_none() || !self.ready {
            return el.exit();
        }
        self.ui.open(Panel::Quit);
    }
    fn release_all(&mut self) {
        self.input = Input {
            mouse: (-1, -1),
            ..Default::default()
        }
    }
    fn toggle_screen(&mut self) {
        let full = self
            .view
            .as_ref()
            .is_some_and(|v| v.window.fullscreen().is_some());
        self.opt.fullscreen = false;
        self.engine.toggle_screen(full);
        (self.nudge, self.wish) = (3, Some(!full));
    }
    /// A window that was resized by hand gets the proportions of the game's screen.
    fn keep_proportions(&mut self) {
        if self
            .sized
            .is_none_or(|t| t.elapsed() < Duration::from_millis(200))
        {
            return;
        }
        self.sized = None;
        let Some(View { window: w, .. }) = &self.view else {
            return;
        };
        let (s, old) = (w.inner_size(), std::mem::replace(&mut self.size, w.inner_size()));
        if w.fullscreen().is_some() || s.width == 0 || s.height == 0 {
            return;
        }
        let new = scale::proportional((s.width, s.height), s.width == old.width);
        // Once is enough if the desktop has its own idea.
        if new.0.abs_diff(s.width).max(new.1.abs_diff(s.height)) > 1 && self.wanted != s {
            self.wanted = s;
            self.size = PhysicalSize::new(new.0, new.1);
            let _ = w.request_inner_size(self.size);
        }
    }
    /// Tells the game about the screen, which some scripts ask for.
    fn measure(&mut self) {
        let Some(View { window: w, .. }) = &self.view else {
            return;
        };
        let m = w
            .current_monitor()
            .map_or((1920, 1080), |m| (m.size().width as i32, m.size().height as i32));
        self.engine
            .set_desktop(m, w.outer_position().map_or((0, 0), |p| (p.x, p.y)));
    }
    fn present(&mut self) {
        if let Some(f) = self.shown.clone() {
            self.present_that(f)
        }
    }
    fn present_that(&mut self, f: Arc<Frame>) {
        let Some(v) = &mut self.view else { return };
        match v.show(&f, &self.settings, self.ui.overlay.as_ref()) {
            Ok(done) => {
                self.dirty = !done;
                if self.opt.exit_after.is_some() {
                    let last = self.came.replace(Instant::now());
                    if self.tween.is_some()
                        && let Some(t) = last
                    {
                        self.gaps.push(t.elapsed().as_secs_f32() * 1e3)
                    }
                }
            }
            Err(e) => {
                eprintln!("{}: {e}", v.name());
                (self.broken, self.renew) = (true, true);
            }
        }
    }
    fn set_fullscreen(&mut self, on: bool) {
        if let Some(View { window: w, .. }) = &self.view {
            w.set_fullscreen(on.then_some(Fullscreen::Borderless(None)))
        }
        self.dirty = true;
    }
    fn pointer(&mut self, p: PhysicalPosition<f64>) {
        if let Some(View { window: w, .. }) = &self.view {
            let s = w.inner_size();
            self.input.mouse = scale::to_canvas(p.x, p.y, s.width, s.height);
        }
        self.moved = Instant::now();
    }
    fn press(&mut self, down: bool) {
        self.input.click |= down;
        self.input.released |= !down;
        self.input.mouse_down = down;
    }
}

fn key_bit(k: KeyCode) -> u32 {
    match k {
        KeyCode::Escape => keys::ESC,
        KeyCode::Tab => keys::TAB,
        KeyCode::ShiftLeft | KeyCode::ShiftRight => keys::SHIFT,
        KeyCode::ControlLeft | KeyCode::ControlRight => keys::CTRL,
        KeyCode::AltLeft | KeyCode::AltRight => keys::ALT,
        KeyCode::KeyY => keys::Y,
        KeyCode::KeyN => keys::N,
        KeyCode::Enter | KeyCode::NumpadEnter => keys::ENTER,
        KeyCode::Space => keys::SPACE,
        KeyCode::ArrowUp => keys::UP,
        KeyCode::ArrowDown => keys::DOWN,
        KeyCode::ArrowLeft => keys::LEFT,
        KeyCode::ArrowRight => keys::RIGHT,
        _ => {
            const F: [KeyCode; 12] = [
                KeyCode::F1,
                KeyCode::F2,
                KeyCode::F3,
                KeyCode::F4,
                KeyCode::F5,
                KeyCode::F6,
                KeyCode::F7,
                KeyCode::F8,
                KeyCode::F9,
                KeyCode::F10,
                KeyCode::F11,
                KeyCode::F12,
            ];
            F.iter().position(|f| *f == k).map_or(0, |i| keys::F1 << i)
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.view.is_some() {
            return;
        }
        self.open_window(el);
    }
    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, e: WindowEvent) {
        // The last words of a window that was replaced.
        let Some(v) = self.view.as_ref().filter(|v| v.window.id() == id) else {
            return;
        };
        if self.stay && matches!(e, WindowEvent::CursorLeft { .. }) {
            return;
        }
        self.ui.event(&v.window, &e);
        let resting = self.ui.panel().is_some();
        match e {
            WindowEvent::CloseRequested => self.ask_to_quit(el),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.dirty = true;
                let Some(View { window: w, .. }) = &self.view else {
                    return;
                };
                // Enlarging the window means full screen here.
                if w.is_maximized() && w.fullscreen().is_none() {
                    w.set_maximized(false);
                    self.toggle_screen()
                } else {
                    self.sized = Some(Instant::now())
                }
            }
            WindowEvent::Moved(_) => self.measure(),
            WindowEvent::RedrawRequested => self.present(),
            WindowEvent::Focused(on) => {
                self.active = on;
                if !on {
                    self.release_all()
                }
            }
            WindowEvent::CursorLeft { .. } => self.input.mouse = (-1, -1),
            WindowEvent::Ime(winit::event::Ime::Commit(s)) if self.typing => self.input.typed += &s,
            WindowEvent::CursorMoved { position, .. } => self.pointer(position),
            // These are for the panel only.
            WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. } | WindowEvent::Touch(_)
                if resting => {}
            WindowEvent::MouseInput { state, button, .. } => match button {
                MouseButton::Left => self.press(state == ElementState::Pressed),
                MouseButton::Right | MouseButton::Middle => {
                    let (down, bit) = (
                        state == ElementState::Pressed,
                        if button == MouseButton::Right {
                            keys::RIGHT_BUTTON
                        } else {
                            keys::MIDDLE_BUTTON
                        },
                    );
                    if down {
                        self.input.keys |= bit;
                        self.input.held |= bit
                    } else {
                        self.input.held &= !bit
                    }
                    if bit == keys::RIGHT_BUTTON {
                        self.input.right |= down
                    }
                }
                _ => {}
            },
            WindowEvent::Touch(t) => {
                self.pointer(t.location);
                match t.phase {
                    TouchPhase::Started => self.press(true),
                    TouchPhase::Moved => {}
                    _ => self.press(false),
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.scroll += match delta {
                    MouseScrollDelta::LineDelta(_, y) => y as f64,
                    MouseScrollDelta::PixelDelta(p) => p.y / 60.0,
                };
                let n = self.scroll.trunc();
                self.scroll -= n;
                self.input.wheel += n as i32;
            }
            WindowEvent::ModifiersChanged(m) => {
                self.mods = m.state();
                self.input.ctrl = self.mods.control_key()
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Released => {
                if let PhysicalKey::Code(k) = event.physical_key {
                    self.input.held &= !key_bit(k)
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if self.typing && !resting {
                    if event.logical_key == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Backspace)
                    {
                        self.input.typed.push('\u{8}')
                    } else if let Some(t) = &event.text {
                        self.input.typed += t
                    }
                }
                let PhysicalKey::Code(k) = event.physical_key else {
                    return;
                };
                let settings = k == KeyCode::KeyS && self.mods.alt_key();
                if resting && !(settings && self.ui.panel() == Some(&Panel::Settings)) {
                    return;
                }
                if event.repeat || self.opt.debug && !self.typing && self.debug_key(k) {
                    return;
                }
                if settings && !self.typing {
                    if resting {
                        self.act(Act::Close)
                    } else {
                        self.ui.open(Panel::Settings)
                    }
                } else if !resting {
                    self.input.keys |= key_bit(k);
                    self.input.held |= key_bit(k);
                }
            }
            _ => {}
        }
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        if self.renew {
            self.open_window(el)
        }
        if now >= self.next {
            // After a stall continue from now instead of replaying missed frames.
            self.next = (self.next + FRAME).max(now);
            self.frame(el);
        }
        if self.tween.is_some() && Instant::now() >= self.paint {
            self.paint_between()
        }
        el.set_control_flow(ControlFlow::WaitUntil(if self.tween.is_some() {
            self.next.min(self.paint)
        } else {
            self.next
        }));
    }
    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.engine.save_system();
        if self.opt.exit_after.is_some() {
            self.gaps.sort_by(f32::total_cmp);
            if let Some(n) = self.gaps.len().checked_sub(1) {
                eprintln!(
                    "while moving: {} pictures, apart by {:.2} ms in the middle, 5%: {:.2}, 95%: {:.2}, 99%: {:.2}, most {:.2}",
                    n + 1,
                    self.gaps[n / 2],
                    self.gaps[n / 20],
                    self.gaps[n * 19 / 20],
                    self.gaps[n * 99 / 100],
                    self.gaps[n]
                )
            }
            eprintln!(
                "{}: {} frames, {} presented ({} between, screen {} Hz), mean {:.3} ms, worst {:.1} ms, sounds {}, {}",
                self.view.as_ref().map_or("no window".into(), |v| v.name()),
                self.frames,
                self.view.as_ref().map_or(0, |v| v.presented),
                self.between,
                self.refresh.0,
                self.busy.as_secs_f64() * 1e3 / self.frames.max(1) as f64,
                self.worst.as_secs_f64() * 1e3,
                self.audio
                    .as_ref()
                    .map_or("off".into(), |a| a.active().to_string()),
                self.engine.status()
            );
        }
        if let Some(f) = &self.engine.fault
            && self.opt.exit_after.is_some()
        {
            eprintln!("script fault: {f}")
        }
    }
}

/// Shows a page in the browser.
#[cfg(windows)]
fn open(page: &str) {
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            w: isize,
            verb: *const u16,
            file: *const u16,
            args: *const u16,
            dir: *const u16,
            show: i32,
        ) -> isize;
    }
    let z = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (v, p) = (z("open"), z(page));
    // SAFETY: both strings are NUL terminated and outlive the call; the other pointers may be null.
    unsafe {
        ShellExecuteW(0, v.as_ptr(), p.as_ptr(), std::ptr::null(), std::ptr::null(), 1);
    }
}
#[cfg(not(windows))]
fn open(page: &str) {
    let _ = std::process::Command::new(if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    })
    .arg(page)
    .spawn();
}

/// What has to be said while there is no window.
fn error(m: &str) {
    message(m, true)
}
fn message(m: &str, bad: bool) {
    eprintln!("{m}");
    if cfg!(debug_assertions) {
        return;
    }
    rfd::MessageDialog::new()
        .set_level(if bad {
            rfd::MessageLevel::Error
        } else {
            rfd::MessageLevel::Info
        })
        .set_title("softpal-rs")
        .set_description(m)
        .show();
}

fn options() -> Result<Options, String> {
    let (mut game, mut save, mut fullscreen, mut exit_after, mut debug, mut gpu, mut scaler) =
        (None, None, false, None, false, None, None);
    let mut behind = false;
    let (mut todo, mut rate, mut sync) = (vec![], None, None);
    let mut a = std::env::args_os().skip(1);
    while let Some(v) = a.next() {
        match v.to_str() {
            Some("--save") => save = Some(PathBuf::from(a.next().ok_or("--save にはフォルダーが必要です")?)),
            Some("--fullscreen") => fullscreen = true,
            Some("--debug") => debug = true,
            Some("--size") => {
                let s = a
                    .next()
                    .and_then(|v| {
                        let (w, h) = v.to_str()?.split_once('x')?;
                        Some((w.parse().ok()?, h.parse().ok()?))
                    })
                    .ok_or("--size には 1280x720 のような大きさが必要です")?;
                force_size(s.0, s.1);
            }
            Some("--gpu") => {
                gpu = Some(Choice::parse(
                    a.next()
                        .ok_or("--gpu には auto、cpu、または GPU の名前が必要です")?
                        .to_str()
                        .unwrap_or("auto"),
                ))
            }
            Some("--scale") => {
                scaler = Some(
                    a.next()
                        .and_then(|v| view::parse_scaler(v.to_str()?))
                        .ok_or("--scale には bilinear か fsr が必要です")?,
                )
            }
            Some("--fps") => {
                rate = Some(
                    a.next()
                        .and_then(|v| Rate::parse(v.to_str()?))
                        .ok_or("--fps には auto か 60 以上の数が必要です")?,
                )
            }
            Some("--vsync") => {
                sync = Some(
                    a.next()
                        .and_then(|v| view::parse_switch(v.to_str()?))
                        .ok_or("--vsync には on か off が必要です")?,
                )
            }
            Some("--list-gpus") => {
                let v = softpal_gpu::list();
                message(
                    &if v.is_empty() {
                        "使えるGPUがありません(CPUで描画します)".into()
                    } else {
                        format!("使えるGPU (先頭が自動選択):\n{}", v.join("\n"))
                    },
                    false,
                );
                std::process::exit(0);
            }
            // For tests: MS:scaler, MS:painter, MS:screen, MS:fail or MS:X,Y (a click).
            Some("--do") => todo.push(
                a.next()
                    .and_then(|v| {
                        let (t, d) = v.to_str()?.split_once(':')?;
                        Some((t.parse().ok()?, d.to_string()))
                    })
                    .ok_or("--do には 3000:scaler のような指定が必要です")?,
            ),
            // For measuring: the window does not take the focus.
            Some("--behind") => behind = true,
            Some("--exit-after") => {
                exit_after = Some(
                    a.next()
                        .and_then(|v| v.to_str()?.parse().ok())
                        .ok_or("--exit-after にはミリ秒が必要です")?,
                )
            }
            _ => game = Some(PathBuf::from(v)),
        }
    }
    let is_game = |p: &Path| {
        std::fs::read_dir(p).is_ok_and(|d| {
            d.flatten().any(|e| {
                e.path()
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("pac"))
            })
        })
    };
    let game = game
        .or_else(|| {
            std::env::current_exe()
                .ok()?
                .parent()
                .map(Path::to_path_buf)
                .filter(|p| is_game(p))
        })
        .or_else(|| std::env::current_dir().ok().filter(|p| is_game(p)))
        .ok_or("ゲームのフォルダー(.pac ファイルがある場所)を引数に指定してください")?;
    Ok(Options {
        save: save.unwrap_or_else(|| game.join("save")),
        game,
        fullscreen,
        exit_after,
        behind,
        debug,
        gpu,
        scaler,
        rate,
        sync,
        todo,
    })
}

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
    if let Some(s) = opt.scaler {
        settings.scaler = s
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
