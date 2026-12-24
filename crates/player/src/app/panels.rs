//! The settings, questions and notices over the game.
use super::*;

impl App {
    pub(super) fn say(&mut self, m: &str) {
        self.ui.say(m)
    }

    /// Tells the rest of the player that a panel came or went.
    pub(super) fn settle(&mut self, el: &ActiveEventLoop) {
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

    pub(super) fn update_ui(&mut self) -> Vec<Act> {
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

    pub(super) fn act(&mut self, a: Act) {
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

    pub(super) fn next_scaler(&mut self) {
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

    pub(super) fn next_painter(&mut self) {
        let Some(v) = &self.view else { return };
        self.settings.choice = v.next(&self.settings.choice);
        self.settings.store();
        (self.broken, self.renew) = (false, true);
    }

    /// Asks before the window is closed, like the original.
    pub(super) fn ask_to_quit(&mut self, el: &ActiveEventLoop) {
        if self.view.is_none() || !self.ready {
            return el.exit();
        }
        self.ui.open(Panel::Quit);
    }
}
