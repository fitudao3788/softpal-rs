//! Fingers instead of a mouse and keys.
use super::*;
use crate::touch::{Act as Gesture, Place};
use winit::event::TouchPhase;

impl App {
    pub(super) fn touched(&mut self, t: winit::event::Touch) {
        let (Some(View { window: w, .. }), Some(engine)) = (&self.view, &self.engine) else {
            return;
        };
        let size = w.inner_size();
        let (x, y) = scale::to_canvas(t.location.x, t.location.y, size.width, size.height);
        let place = Place {
            button: engine
                .button_at((x, y))
                .filter(|_| t.phase == TouchPhase::Started),
            list: engine.history_position(),
        };
        let at = t.location.to_logical::<f64>(w.scale_factor());
        let gesture = self
            .touch
            .event((t.id, t.phase), at.into(), place, Instant::now());
        let Some(gesture) = gesture else { return };
        self.moved = Instant::now();
        match gesture {
            Gesture::Press(down) => {
                self.input.mouse = on_canvas((x, y));
                self.press(down)
            }
            Gesture::Move => self.input.mouse = on_canvas((x, y)),
            Gesture::Click => (self.input.click, self.input.released) = (true, true),
            Gesture::RightClick => self.right_click(),
            Gesture::Wheel(notches) => self.input.wheel += notches,
        }
    }

    /// The button or gesture of the system that leads back.
    pub(super) fn back(&mut self, el: &ActiveEventLoop) {
        match self.ui.panel() {
            None => self.ui.open(Panel::Leave),
            Some(Panel::Library) => el.exit(),
            Some(Panel::Message(_, true)) => self.act(Act::Quit),
            Some(_) => self.act(Act::Close),
        }
    }

    fn right_click(&mut self) {
        // The game ignores buttons while the pointer is elsewhere.
        self.input.mouse = on_canvas(self.input.mouse);
        self.other_button(MouseButton::Right, true);
        self.other_button(MouseButton::Right, false);
    }
}

/// The bars beside the picture belong to its edge.
fn on_canvas((x, y): (i32, i32)) -> (i32, i32) {
    (x.clamp(0, width() as i32 - 1), y.clamp(0, height() as i32 - 1))
}
