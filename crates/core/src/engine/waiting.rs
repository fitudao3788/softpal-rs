//! What the script waits for, and what ends the wait.
use super::*;

impl Engine {
    pub(super) fn enter(&mut self, label: i32, kind: FrameKind) {
        if label == 0 {
            return;
        }
        if let Some(pc) = self.tables.label(label) {
            let b = std::mem::take(&mut self.state.block);
            self.state.vm.call(pc as usize / 4, kind, b);
        }
    }

    /// Ends the waiting that a handler interrupted. Choices, sounds and movies go on.
    pub(super) fn cancel_waits(&mut self) {
        let end = |b: &mut Block| {
            if matches!(
                b,
                Block::Time { .. } | Block::Click | Block::Text { .. } | Block::Action(_) | Block::Actions
            ) {
                *b = Block::None
            }
        };
        end(&mut self.state.block);
        self.state.vm.frames.iter_mut().for_each(|f| end(&mut f.block));
    }

    pub(super) fn advance(&self) -> bool {
        self.input.held & keys::ALT == 0 && self.input.click
            || self.input.wheel < 0
            || self.input.held & keys::ALT == 0 && self.input.keys & (keys::ENTER | keys::SPACE) != 0
    }

    pub(super) fn unblock(&mut self) -> bool {
        let reading = matches!(self.state.block, Block::Text { .. } | Block::Click);
        let free = self.unblocked();
        // The icon goes away with the text that was read.
        if free && reading {
            self.set_waiting(false)
        }
        free
    }

    pub(super) fn set_waiting(&mut self, on: bool) {
        let t = &mut self.state.text;
        (t.waiting, t.icon) = (on, on)
    }

    pub(super) fn unblocked(&mut self) -> bool {
        let now = self.state.now;
        let skip = self.skipping();
        let adv = self.advance();
        let free = match self.state.block.clone() {
            Block::None => true,
            Block::Time { until, skip: s } => now >= until || self.fast() || s && (adv || skip),
            Block::Actions => {
                if adv || skip {
                    (0..8)
                        .filter(|n| self.state.actions[*n].mode != 3)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .for_each(|n| self.finish_action(n))
                }
                self.state.actions.iter().all(|a| a.mode == 0 || a.mode == 3)
            }
            Block::Effect => {
                if self.fast() || self.input.click && self.effect.is_some_and(|f| f.click) {
                    self.effect = None
                }
                self.effect.is_none()
            }
            Block::Text { stop } => {
                let text_box = &mut self.state.text;
                if text_box.done_at.is_none() && (adv || skip || now >= text_box.start + text_box.dur as u64)
                {
                    text_box.done_at = Some(now);
                    (text_box.waiting, text_box.icon) = (stop, stop);
                    if self.input.click || self.input.keys & keys::ENTER != 0 {
                        self.state.icon_at = now
                    }
                    !stop || skip
                } else if let Some(d) = text_box.done_at {
                    let wait = self.system.config[AUTO_SPEED].max(0) as u64 * text_box.units() + 500;
                    !stop || adv || skip || self.auto && now >= d + wait && !self.sounding(Bus::Voice, -1)
                } else {
                    false
                }
            }
            Block::Click => {
                adv || skip
                    || self.auto
                        && !self.sounding(Bus::Voice, -1)
                        && self.state.text.done_at.is_none_or(|d| {
                            now >= d
                                + 500
                                + self.system.config[AUTO_SPEED].max(0) as u64 * self.state.text.units()
                        })
            }
            Block::Select => {
                self.state.choices_off = false;
                let (was, [over, leave, decide]) = (self.state.select_hover, self.state.select_proc);
                match self.choose() {
                    Some(l) => {
                        self.previous.clone_from(&self.snapshot);
                        if let Some(pc) = self.tables.label(l) {
                            self.state.vm.pc = pc as usize / 4
                        }
                        self.state.choices.clear();
                        // The script's own handler runs before the chosen branch.
                        self.state.block = Block::None;
                        self.enter(decide, FrameKind::Call);
                        self.notify(NOTICE_CHOICE, 1);
                        true
                    }
                    None => {
                        let new = self.state.select_hover;
                        if new != was {
                            if new.is_some() {
                                self.enter(over, FrameKind::Button)
                            }
                            if was.is_some() {
                                self.enter(leave, FrameKind::Button)
                            }
                        }
                        false
                    }
                }
            }
            Block::Action(n) => {
                if adv || skip {
                    self.finish_action(n)
                }
                self.state.actions[n].mode == 0
            }
            Block::Sound(b, c) => skip || adv || !self.sounding(b, c),
            Block::Sprite(i) => skip || adv || self.movies.get(&i).is_none_or(|m| m.ended),
            Block::Movie => {
                let end = adv || skip || self.movies.get(&-1).is_none_or(|m| m.ended);
                if end {
                    self.close_movie(-1)
                }
                end
            }
        };
        if free {
            self.state.block = Block::None
        }
        free
    }

    pub(super) fn choose(&mut self) -> Option<i32> {
        if self.state.select_lock {
            return None;
        }
        let src = self.source(self.state.select[0]);
        let (w, h) = src.and_then(|s| self.info(&s)).map_or((400, 48), |i| (i.2, i.3));
        let n = self.state.choices.len();
        // The arrow keys put the pointer on a choice.
        if self.input.keys & (keys::UP | keys::DOWN) != 0 && n > 0 {
            let k = (self.state.select_key + if self.input.keys & keys::UP != 0 { -1 } else { 1 })
                .clamp(0, n as i32 - 1);
            self.state.select_key = k;
            let c = &self.state.choices[k as usize];
            self.input.mouse = (c.x + w / 2, c.y + h / 2);
            self.events
                .push(Event::Pointer(self.input.mouse.0, self.input.mouse.1));
        }
        let (mx, my) = self.input.mouse;
        let hit = self
            .state
            .choices
            .iter()
            .position(|c| c.flags & 2 != 0 && mx >= c.x && mx < c.x + w && my >= c.y && my < c.y + h);
        self.state.select_hover = hit;
        let key = self.input.keys & (keys::ENTER | keys::SPACE) != 0;
        let i = if self.input.click || key { hit } else { None }?;
        self.ext.chosen = i as i32;
        Some(self.state.choices[i].label)
    }

    /// Top left corners of the choices that can currently be picked.
    pub fn choice_positions(&self) -> Vec<(i32, i32)> {
        if self.state.block != Block::Select {
            return vec![];
        }
        self.state
            .choices
            .iter()
            .filter(|c| c.flags & 2 != 0)
            .map(|c| (c.x, c.y))
            .collect()
    }
}
