//! What fingers do in a game that was made for a mouse.
use std::time::{Duration, Instant};
use winit::event::TouchPhase;

/// Lengths on the screen, in units that have the same size on every screen (1/160 inch).
const STILL: f64 = 12.0;
const NOTCH: f64 = 40.0;
const LONG: Duration = Duration::from_millis(500);

/// What the game gets to see.
#[derive(Debug, PartialEq)]
pub enum Act {
    /// The left button goes down or up where the finger is.
    Press(bool),
    Move,
    Click,
    RightClick,
    /// Upwards if positive, like a wheel.
    Wheel(i32),
}

/// What is under a finger that comes down.
#[derive(Clone, Copy, Default)]
pub struct Place {
    /// Buttons and sliders of the game follow the finger like they follow a mouse.
    /// `Some(false)`: the button is hidden until the pointer comes near.
    pub button: Option<bool>,
    /// Position in the list of past texts, which goes on as far as the finger moves.
    /// Anywhere else, and from its end at 0 onwards, one swipe counts once.
    pub list: Option<usize>,
}

#[derive(Default)]
enum State {
    /// No finger, or fingers that have nothing more to say.
    #[default]
    Idle,
    Button,
    /// Only shows what is hidden.
    Pointing,
    /// This may still become anything.
    Waiting(Instant),
    /// Skips as long as the finger stays.
    Holding,
    /// Where the last notch was.
    Swiping(f64),
    TwoFingers,
}

struct Finger {
    id: u64,
    start: (f64, f64),
}

#[derive(Default)]
pub struct Touch {
    fingers: Vec<Finger>,
    state: State,
}

impl Touch {
    /// Whether the text is skipped, which begins without any event.
    pub fn skipping(&mut self, now: Instant) -> bool {
        if let State::Waiting(since) = self.state
            && now.saturating_duration_since(since) >= LONG
        {
            self.state = State::Holding
        }
        matches!(self.state, State::Holding)
    }

    pub fn event(
        &mut self,
        (id, phase): (u64, TouchPhase),
        at: (f64, f64),
        place: Place,
        now: Instant,
    ) -> Option<Act> {
        match phase {
            TouchPhase::Started => self.down(Finger { id, start: at }, place, now),
            TouchPhase::Moved => self.moved(id, at, place),
            TouchPhase::Ended => self.up(id, true),
            TouchPhase::Cancelled => self.up(id, false),
        }
    }

    fn down(&mut self, finger: Finger, place: Place, now: Instant) -> Option<Act> {
        self.fingers.push(finger);
        let (state, act) = match (self.fingers.len(), &self.state) {
            (1, _) if place.button == Some(true) => (State::Button, Some(Act::Press(true))),
            (1, _) if place.button == Some(false) => (State::Pointing, Some(Act::Move)),
            (1, _) => (State::Waiting(now), Some(Act::Move)),
            (2, State::Waiting(_)) => (State::TwoFingers, None),
            // A finger more does not disturb the one on a button.
            (_, State::Button | State::Pointing) => return None,
            _ => (State::Idle, None),
        };
        self.state = state;
        act
    }

    fn moved(&mut self, id: u64, at: (f64, f64), place: Place) -> Option<Act> {
        let number = self.fingers.iter().position(|f| f.id == id)?;
        let start = self.fingers[number].start;
        let way = (at.0 - start.0, at.1 - start.1);
        match self.state {
            State::Button | State::Pointing if number == 0 => return Some(Act::Move),
            State::Waiting(_) if way.0.hypot(way.1) > STILL => {
                self.state = if way.1.abs() > way.0.abs() {
                    State::Swiping(start.1)
                } else {
                    State::Idle
                }
            }
            State::TwoFingers if way.0.hypot(way.1) > STILL => self.state = State::Idle,
            _ => {}
        }
        let State::Swiping(last) = self.state else {
            return None;
        };
        let notches = ((at.1 - last) / NOTCH).trunc();
        if notches == 0.0 {
            return None;
        }
        if place.list.is_some_and(|position| position > 0 || notches > 0.0) {
            self.state = State::Swiping(last + notches * NOTCH);
            return Some(Act::Wheel(notches as i32));
        }
        self.state = State::Idle;
        Some(Act::Wheel(notches.signum() as i32))
    }

    fn up(&mut self, id: u64, on_purpose: bool) -> Option<Act> {
        let number = self.fingers.iter().position(|f| f.id == id)?;
        self.fingers.remove(number);
        let act = match self.state {
            State::Button if number == 0 => Some(Act::Press(false)),
            State::Waiting(_) if on_purpose => Some(Act::Click),
            // The first finger that leaves decides.
            State::TwoFingers if on_purpose => Some(Act::RightClick),
            State::Button | State::Pointing if number != 0 => return None,
            _ => None,
        };
        self.state = State::Idle;
        act
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TouchPhase::{Cancelled, Ended, Moved, Started};

    const TEXT: Place = Place {
        button: None,
        list: None,
    };
    const BUTTON: Place = Place {
        button: Some(true),
        ..TEXT
    };
    const HIDDEN: Place = Place {
        button: Some(false),
        ..TEXT
    };
    const LIST: Place = Place {
        list: Some(9),
        ..TEXT
    };
    const LIST_END: Place = Place {
        list: Some(0),
        ..TEXT
    };

    /// Finger, phase and height for every step. Returns what came of it.
    fn play(place: Place, steps: &[(u64, TouchPhase, f64)]) -> Vec<Act> {
        let (mut touch, now) = (Touch::default(), Instant::now());
        steps
            .iter()
            .filter_map(|(id, phase, y)| touch.event((*id, *phase), (100.0, *y), place, now))
            .collect()
    }

    #[test]
    fn a_tap_clicks_when_the_finger_leaves() {
        let tap = [(1, Started, 100.0), (1, Moved, 104.0), (1, Ended, 104.0)];
        assert_eq!(play(TEXT, &tap), [Act::Move, Act::Click]);
        assert_eq!(
            play(TEXT, &[(1, Started, 100.0), (1, Cancelled, 100.0)]),
            [Act::Move]
        );
    }

    #[test]
    fn a_button_is_held_at_once_and_follows() {
        let drag = [
            (1, Started, 100.0),
            (1, Moved, 180.0),
            (2, Started, 300.0),
            (2, Ended, 300.0),
            (1, Ended, 180.0),
        ];
        assert_eq!(
            play(BUTTON, &drag),
            [Act::Press(true), Act::Move, Act::Press(false)]
        );
    }

    #[test]
    fn a_hidden_button_only_appears() {
        let tap = [(1, Started, 100.0), (1, Moved, 180.0), (1, Ended, 180.0)];
        assert_eq!(play(HIDDEN, &tap), [Act::Move, Act::Move]);
    }

    #[test]
    fn two_fingers_click_the_other_button_once() {
        let tap = [
            (1, Started, 100.0),
            (2, Started, 200.0),
            (1, Ended, 100.0),
            (2, Ended, 200.0),
        ];
        assert_eq!(play(TEXT, &tap), [Act::Move, Act::RightClick]);
        let moved = [
            (1, Started, 100.0),
            (2, Started, 200.0),
            (2, Moved, 260.0),
            (2, Ended, 260.0),
            (1, Ended, 100.0),
        ];
        assert_eq!(play(TEXT, &moved), [Act::Move]);
    }

    #[test]
    fn a_swipe_turns_the_wheel() {
        let up = [
            (1, Started, 500.0),
            (1, Moved, 455.0),
            (1, Moved, 300.0),
            (1, Ended, 300.0),
        ];
        assert_eq!(play(TEXT, &up), [Act::Move, Act::Wheel(-1)]);
        assert_eq!(play(LIST, &up), [Act::Move, Act::Wheel(-1), Act::Wheel(-4)]);
        assert_eq!(play(LIST_END, &up), [Act::Move, Act::Wheel(-1)]);
        let down = [(1, Started, 100.0), (1, Moved, 190.0), (1, Ended, 190.0)];
        assert_eq!(play(LIST, &down), [Act::Move, Act::Wheel(2)]);
    }

    #[test]
    fn a_long_touch_skips_until_the_finger_leaves() {
        let (mut touch, now) = (Touch::default(), Instant::now());
        touch.event((1, Started), (0.0, 0.0), TEXT, now);
        assert!(!touch.skipping(now + LONG / 2));
        assert!(touch.skipping(now + LONG));
        touch.event((1, Moved), (90.0, 90.0), TEXT, now);
        assert!(touch.skipping(now + LONG));
        assert_eq!(touch.event((1, Ended), (90.0, 90.0), TEXT, now), None);
        assert!(!touch.skipping(now + 2 * LONG));
    }
}
