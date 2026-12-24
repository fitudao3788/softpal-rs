//! The running player: hands input to the game and its pictures and sounds to the system.
use super::*;

mod panels;
mod session;
mod smooth;
mod touch;
mod window;

pub(super) const FRAME: Duration = Duration::from_nanos(16_666_667);

/// Debug view: page and first line, `None` while closed.
#[derive(Default)]
pub(super) struct Debug {
    pub(super) page: Option<usize>,
    pub(super) top: usize,
    pub(super) lines: usize,
    pub(super) last: usize,
    pub(super) paused: bool,
    pub(super) step: bool,
}

pub(super) struct App {
    /// The running game. Without one there is the list of games.
    pub(super) engine: Option<Engine>,
    /// Its place in the list.
    pub(super) game: String,
    pub(super) library: Option<Library>,
    /// The user is choosing a folder with games.
    pub(super) chosen: Option<Receiver<Option<String>>>,
    pub(super) audio: Option<audio::Audio>,
    pub(super) opt: Options,
    pub(super) title: String,
    pub(super) context: Context<OwnedDisplayHandle>,
    pub(super) view: Option<View>,
    pub(super) settings: Settings,
    /// The graphics card failed, so the processor paints for the rest of the session.
    pub(super) broken: bool,
    /// The window has to be made anew for something else to paint it.
    pub(super) renew: bool,
    pub(super) ready: bool,
    pub(super) ui: Ui,
    pub(super) touch: Touch,
    /// Names of the cards, and where they come from while the processor paints.
    pub(super) cards: Vec<String>,
    pub(super) listing: Option<Receiver<Vec<String>>>,
    pub(super) pointer: Option<(Option<String>, i32, i32)>,
    /// Text of the title bar.
    pub(super) caption: String,
    pub(super) shown: Option<Arc<Frame>>,
    /// The window needs the picture even if it did not change.
    pub(super) dirty: bool,
    pub(super) motion: Motion,
    /// The way to the shown picture while something moves. It arrives one step late.
    pub(super) tween: Option<Tween>,
    /// Rate of the screen and when that was looked up.
    pub(super) refresh: (u32, Option<Instant>),
    /// When the last step was and how long after the one before.
    pub(super) step: (Instant, Duration),
    /// When the next picture between two steps is due.
    pub(super) paint: Instant,
    pub(super) between: u64,
    /// For tests: when the last picture came and the time between two while something moves, in ms.
    pub(super) came: Option<Instant>,
    pub(super) gaps: Vec<f32>,
    pub(super) input: Input,
    pub(super) mods: ModifiersState,
    pub(super) scroll: f64,
    /// Game time, which stands still while paused.
    pub(super) clock: Duration,
    pub(super) ticked: Instant,
    pub(super) debug: Debug,
    pub(super) typing: bool,
    /// Without the focus the game goes on but gets no input.
    pub(super) active: bool,
    /// How long the game stood still behind a panel.
    pub(super) rested: Duration,
    /// The panel is there and the game knows.
    pub(super) resting: bool,
    pub(super) quit: bool,
    /// The game is over.
    pub(super) ended: bool,
    /// Steps that the game may take behind a panel.
    pub(super) nudge: u32,
    /// Whether the full screen was asked for, until the game answers.
    pub(super) wish: Option<bool>,
    /// For tests, which send events while the real pointer is elsewhere.
    pub(super) stay: bool,
    /// Last window size, when it changed and what was asked for because of its proportions.
    pub(super) size: PhysicalSize<u32>,
    pub(super) sized: Option<Instant>,
    pub(super) wanted: PhysicalSize<u32>,
    pub(super) next: Instant,
    pub(super) moved: Instant,
    pub(super) frames: u64,
    pub(super) busy: Duration,
    pub(super) worst: Duration,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.view.is_some() {
            return;
        }
        self.open_window(el);
        (self.ready, self.ticked) = (false, Instant::now());
        if let Some(a) = &mut self.audio {
            a.rest(false)
        }
    }
    /// The system takes the window away, and maybe the whole player soon after.
    fn suspended(&mut self, _: &ActiveEventLoop) {
        (self.view, self.tween) = (None, None);
        self.release_all();
        if let Some(a) = &mut self.audio {
            a.rest(true)
        }
        self.keep_place();
        if let Some(engine) = &mut self.engine {
            engine.save_system()
        }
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
                    self.other_button(button, state == ElementState::Pressed)
                }
                _ => {}
            },
            WindowEvent::Touch(t) => self.touched(t),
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
            WindowEvent::KeyboardInput { event, .. }
                if MOBILE && event.logical_key == Key::Named(NamedKey::BrowserBack) =>
            {
                self.back(el)
            }
            WindowEvent::KeyboardInput { event, .. } => self.key_pressed(event, resting),
            _ => {}
        }
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.view.is_none() {
            return el.set_control_flow(ControlFlow::Wait);
        }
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
        if let Some(engine) = &mut self.engine {
            engine.save_system()
        }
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
                self.engine.as_ref().map_or("no game".into(), |e| e.status())
            );
        }
        if let Some(f) = self.engine.as_ref().and_then(|e| e.fault.as_ref())
            && self.opt.exit_after.is_some()
        {
            eprintln!("script fault: {f}")
        }
    }
}

impl App {
    /// `resting`: the game waits while a panel is open.
    fn key_pressed(&mut self, event: KeyEvent, resting: bool) {
        if self.typing && !resting {
            if event.logical_key == Key::Named(NamedKey::Backspace) {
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

    fn other_button(&mut self, button: MouseButton, down: bool) {
        let bit = if button == MouseButton::Right {
            keys::RIGHT_BUTTON
        } else {
            keys::MIDDLE_BUTTON
        };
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

    pub(super) fn frame(&mut self, el: &ActiveEventLoop) {
        let started = Instant::now();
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
                self.ticked = started;
                return;
            }
            Err(e) => {
                error(&format!("画面を用意できません: {e}"));
                return el.exit();
            }
        }
        let passed = started - std::mem::replace(&mut self.ticked, started);
        self.run_todo(el);
        self.settle(el);
        if self.ended {
            return self.leave(el);
        }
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
            if self.nudge > 0
                && let Some(engine) = &mut self.engine
            {
                self.nudge -= 1;
                engine.tick(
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
        self.step = (started, passed);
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
        input.ctrl |= self.touch.skipping(started);
        if !self.active {
            input = Input {
                mouse: (-1, -1),
                ..Default::default()
            }
        }
        let Some(engine) = &mut self.engine else { return };
        engine.debug = self.opt.debug;
        engine.tick(now, input);
        self.take_events(el);
        if let Some(audio) = &mut self.audio {
            audio.update()
        }
        let Some(engine) = &self.engine else { return };
        if let Some(f) = &engine.fault
            && self.opt.exit_after.is_none()
        {
            let message = format!("スクリプトの実行を続けられません: {f}");
            eprintln!("{message}");
            self.ui.open(Panel::Message(message, true));
        } else if engine.finished() {
            self.ended = true;
            return;
        }
        self.show();
        self.keep_proportions();
        if let Some(View { window: w, .. }) = &self.view {
            let hide = self
                .engine
                .as_ref()
                .and_then(|e| e.cursor_timeout())
                .is_some_and(|s| self.moved.elapsed() > s);
            w.set_cursor_visible(!hide);
        }
        self.frames += 1;
        self.busy += started.elapsed();
        self.worst = self.worst.max(started.elapsed());
    }

    /// Does what the game asked for.
    pub(super) fn take_events(&mut self, el: &ActiveEventLoop) {
        let Some(engine) = &mut self.engine else { return };
        let events = std::mem::take(&mut engine.events);
        for event in events {
            match event {
                // A script that did not know the state of the window switches the wrong way, so it is told once more.
                Event::Fullscreen(on) if self.wish.take().is_some_and(|w| w != on) => {
                    if let Some(engine) = &mut self.engine {
                        engine.toggle_screen(on)
                    }
                    self.nudge = 3
                }
                Event::Fullscreen(on) => self.set_fullscreen(on || self.opt.fullscreen),
                Event::Quit => self.ended = true,
                Event::Resize(w, h) => {
                    if let Some(v) = &self.view {
                        let _ = v.window.request_inner_size(LogicalSize::new(w, h));
                    }
                }
                Event::Title(title) => {
                    let caption = if title.is_empty() {
                        self.title.clone()
                    } else {
                        format!("{} - {title}", self.title)
                    };
                    self.set_caption(caption)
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
                Event::TextInput(field) => {
                    self.typing = field.is_some();
                    let Some(View { window: w, .. }) = &self.view else {
                        continue;
                    };
                    w.set_ime_allowed(self.typing);
                    if let Some([x, y, rw, rh]) = field {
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
                    if let (Some(audio), Some(engine)) = (&mut self.audio, &self.engine) {
                        audio.handle(e, &engine.assets)
                    }
                }
            }
        }
    }

    pub(super) fn run_todo(&mut self, el: &ActiveEventLoop) {
        let now = (self.clock + self.rested).as_millis() as u64;
        while let Some(i) = self.opt.todo.iter().position(|d| d.0 <= now) {
            match self.opt.todo.remove(i).1.as_str() {
                "scaler" => self.next_scaler(),
                "painter" => self.next_painter(),
                "screen" => self.toggle_screen(),
                "smooth" => self.next_rate(),
                "quit" => self.ask_to_quit(el),
                "end" => self.ended = true,
                // The game that was not played for the longest time.
                "play" => {
                    let library = self.library.as_ref();
                    if let Some(place) = library.and_then(|l| l.games.last()).map(|g| g.place.clone()) {
                        self.play(&place)
                    }
                }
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

    /// Keys of the debug view. Returns false for all others.
    pub(super) fn debug_key(&mut self, key: KeyCode) -> bool {
        let (d, n) = (&mut self.debug, PAGES.len());
        match key {
            KeyCode::Insert => {
                d.page = if d.page.is_some() { None } else { Some(d.last) };
                self.dirty = true
            }
            KeyCode::Home | KeyCode::End if d.page.is_some() => {
                d.last = (d.last + if key == KeyCode::End { 1 } else { n - 1 }) % n;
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
                if let Some(engine) = &mut self.engine {
                    engine.trace = !engine.trace;
                    eprintln!("trace {}", engine.trace)
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn release_all(&mut self) {
        self.touch = Touch::default();
        self.input = Input {
            mouse: (-1, -1),
            ..Default::default()
        }
    }

    pub(super) fn pointer(&mut self, p: PhysicalPosition<f64>) {
        if let Some(View { window: w, .. }) = &self.view {
            let s = w.inner_size();
            self.input.mouse = scale::to_canvas(p.x, p.y, s.width, s.height);
        }
        self.moved = Instant::now();
    }

    pub(super) fn press(&mut self, down: bool) {
        self.input.click |= down;
        self.input.released |= !down;
        self.input.mouse_down = down;
    }
}
