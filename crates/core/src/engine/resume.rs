//! Going on where the player was stopped, without a save that the user made.
use super::*;
use crate::save::SaveFile;

/// Milliseconds of the script's time.
const STEP: u64 = 50;
const BETWEEN_CLICKS: u64 = 500;
const LONGEST_START: u64 = 180_000;

impl Engine {
    /// The last place that could be saved, if the game has come that far.
    pub fn place(&self) -> Option<Vec<u8>> {
        let save = self.snapshot.as_ref()?;
        let work = self.snapshot_work.iter().flat_map(|v| v.to_le_bytes());
        Some(work.chain(save.to_bytes()).collect())
    }

    /// Goes to such a place right after the start. Returns the time that went by for the script, in ms.
    pub fn go_to(&mut self, place: &[u8]) -> Result<u64, String> {
        let (work, save) = place
            .split_at_checked(self.state.vm.work_mem().len() * 4)
            .and_then(|(work, save)| Some((work.as_chunks::<4>().0, SaveFile::parse(save)?)))
            .ok_or("保存した位置を読めません")?;
        // The script gets ready for loading on its way to its first menu.
        let now = self.hurry_to_menu().ok_or("メニューまで進めません")?;
        self.events
            .retain(|e| !matches!(e, Event::Play { .. } | Event::MovieAudio(..)));
        // Scripts note in the shared memory that they are in the menu.
        for (now, then) in self.state.vm.work_mem_mut().iter_mut().zip(work) {
            *now = i32::from_le_bytes(*then)
        }
        self.go_on_from(&save);
        Ok(now)
    }

    fn hurry_to_menu(&mut self) -> Option<u64> {
        let corner = (width() as i32 - 1, 0);
        let mut since = None;
        for now in (self.state.now..self.state.now + LONGEST_START).step_by(STEP as usize) {
            let input = Input {
                mouse: corner,
                click: now % BETWEEN_CLICKS < STEP && self.button_at(corner).is_none(),
                ..Default::default()
            };
            self.tick(now, input);
            if self.finished() || self.fault.is_some() {
                return None;
            }
            // It may still be on its way in.
            since = since
                .filter(|_| self.shows_menu())
                .or(self.shows_menu().then_some(now));
            if since.is_some_and(|t| now >= t + BETWEEN_CLICKS) {
                return Some(now);
            }
        }
        None
    }

    fn shows_menu(&self) -> bool {
        self.effect.is_none()
            && self.state.groups.iter().enumerate().any(|(number, group)| {
                group.active
                    && group
                        .buttons
                        .iter()
                        .any(|(i, button)| button.enabled && self.button_visible(number, *i).is_some())
            })
    }
}
