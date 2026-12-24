//! The window of the player.
use super::*;

impl App {
    /// Makes the window, or makes it anew in the same place.
    pub(super) fn open_window(&mut self, el: &ActiveEventLoop) {
        let old = self.view.take().map(|view| {
            (
                view.window.inner_size(),
                view.window.outer_position().ok(),
                view.window.fullscreen().is_some(),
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

    pub(super) fn set_cursor(&mut self, el: &ActiveEventLoop, name: Option<String>, x: i32, y: i32) {
        let Some(View { window: w, .. }) = &self.view else {
            return;
        };
        let Some(n) = name else {
            return w.set_cursor(winit::window::CursorIcon::Default);
        };
        let Some(engine) = &mut self.engine else { return };
        let c = engine
            .assets
            .find(&n, &["ANI", "CUR"])
            .and_then(|(_, d)| cursor::parse(d));
        let hot = |v: i32, max: u32| v.clamp(0, max as i32 - 1) as u16;
        match c.map(|cursor| {
            CustomCursor::from_rgba(
                cursor.rgba,
                cursor.width as u16,
                cursor.height as u16,
                hot(x, cursor.width),
                hot(y, cursor.height),
            )
        }) {
            Some(Ok(s)) => w.set_cursor(el.create_custom_cursor(s)),
            _ => engine.report(format!("pointer {n} not usable")),
        }
    }

    pub(super) fn toggle_screen(&mut self) {
        let full = self
            .view
            .as_ref()
            .is_some_and(|v| v.window.fullscreen().is_some());
        self.opt.fullscreen = false;
        let Some(engine) = &mut self.engine else {
            return self.set_fullscreen(!full);
        };
        engine.toggle_screen(full);
        (self.nudge, self.wish) = (3, Some(!full));
    }

    /// A window that was resized by hand gets the proportions of the game's screen.
    pub(super) fn keep_proportions(&mut self) {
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
    pub(super) fn measure(&mut self) {
        let Some(View { window: w, .. }) = &self.view else {
            return;
        };
        let m = w
            .current_monitor()
            .map_or((1920, 1080), |m| (m.size().width as i32, m.size().height as i32));
        let Some(engine) = &mut self.engine else { return };
        engine.set_desktop(m, w.outer_position().map_or((0, 0), |p| (p.x, p.y)));
    }

    pub(super) fn present(&mut self) {
        if let Some(f) = self.shown.clone() {
            self.present_that(f)
        }
    }

    pub(super) fn present_that(&mut self, f: Arc<Frame>) {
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

    pub(super) fn set_fullscreen(&mut self, on: bool) {
        if let Some(View { window: w, .. }) = &self.view {
            w.set_fullscreen(on.then_some(Fullscreen::Borderless(None)))
        }
        self.dirty = true;
    }
}
