//! The keys as the game knows them.
use super::*;

pub(super) fn key_bit(key: KeyCode) -> u32 {
    match key {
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
            F.iter().position(|f| *f == key).map_or(0, |i| keys::F1 << i)
        }
    }
}
