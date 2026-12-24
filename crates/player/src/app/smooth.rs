//! Pictures between two steps of the game.
use super::*;

impl App {
    /// Shows the picture if it changed, with the debug view and messages on top.
    pub(super) fn show(&mut self) {
        let mut shown = self.engine.as_mut().map_or_else(Default::default, |e| e.frame());
        let dark = matches!(
            self.ui.panel(),
            Some(Panel::Quit | Panel::Leave | Panel::Message(..))
        );
        if dark || self.debug.page.is_some() {
            let mut frame = (*shown).clone();
            if let (Some(p), Some(engine)) = (self.debug.page, &mut self.engine) {
                self.debug.lines = engine.draw_inspect(&mut frame, p, self.debug.top)
            }
            if dark {
                frame.layers.push(Layer::Dim(1))
            }
            shown = Arc::new(frame);
        }
        let fast = self.rate().is_some();
        match &self.shown {
            Some(s) if Arc::ptr_eq(s, &shown) || **s == *shown => {
                self.motion = Motion::default();
                self.dirty |= self.tween.take().is_some();
            }
            old => {
                self.tween = old
                    .as_ref()
                    .filter(|_| fast)
                    .and_then(|o| self.motion.between(o, &shown));
                (self.shown, self.dirty) = (Some(shown), true);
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
    pub(super) fn rate(&mut self) -> Option<u32> {
        let view = self.view.as_ref()?;
        // The window may have moved to another screen.
        if self
            .refresh
            .1
            .is_none_or(|t| t.elapsed() > Duration::from_secs(1))
        {
            let most = match self.settings.rate {
                Rate::Screen => u32::MAX,
                Rate::Most(n) => n,
            };
            let system = self.library.as_ref().and_then(|l| l.system.refresh(most));
            self.refresh = (system.unwrap_or_else(|| view.refresh()), Some(Instant::now()))
        }
        self.settings
            .rate
            .on(self.refresh.0)
            .filter(|_| view.enlarges_well())
    }

    /// Shows a picture between the last two steps.
    pub(super) fn paint_between(&mut self) {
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

    pub(super) fn next_rate(&mut self) {
        self.settings.rate = if self.settings.rate == ORIGINAL {
            Rate::Screen
        } else {
            ORIGINAL
        };
        self.settings.store();
        self.refresh.1 = None;
    }
}
