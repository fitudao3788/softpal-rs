//! Buttons and what they do under the pointer.
use super::*;

impl Engine {
    /// The pointer counts as gone from the buttons of a group.
    pub(super) fn leave_button(&mut self, g: i32) {
        let Some(gr) = self.state.groups.get_mut(g as usize) else {
            return;
        };
        let Some(i) = gr.entered.take() else { return };
        gr.offmouse = i;
        let l = gr.buttons.get(&i).map_or(0, |b| b.leave);
        self.enter(l, FrameKind::Button);
    }

    pub(super) fn button_visible(&self, g: usize, i: i32) -> Option<[i32; 4]> {
        let sprite = self
            .state
            .sprites
            .get(&(BTN_SLOT + g as i32 * 128 + i))
            .filter(|s| s.visible)?;
        let (w, h) = self.cell_size(sprite)?;
        let (x, y) = (
            sprite.x + sprite.ox + (sprite.act.x + sprite.anim_off.x) as i32,
            sprite.y + sprite.oy + (sprite.act.y + sprite.anim_off.y) as i32,
        );
        Some([x, y, x + w, y + h])
    }

    /// The button of a group under the pointer. A disabled one covers those behind it.
    pub(super) fn pointed(&self, group: usize) -> Option<i32> {
        self.button_of(group, self.input.mouse)
    }

    /// Whether there is a button at this place, and whether it can be seen.
    /// Some appear only when the pointer comes near.
    pub fn button_at(&self, at: (i32, i32)) -> Option<bool> {
        let hit = |number: usize| {
            let group = &self.state.groups[number];
            let i = self.button_of(number, at).filter(|_| group.active)?;
            let sprite = &self.state.sprites[&(BTN_SLOT + number as i32 * 128 + i)];
            let alpha = (sprite.color >> 24) as f32 + sprite.act.alpha + sprite.anim_off.alpha;
            (group.buttons[&i].flags & 3 != 0).then_some(alpha >= 128.0 || group.hover == Some(i))
        };
        (0..self.state.groups.len())
            .filter_map(hit)
            .reduce(|seen, other| seen || other)
    }

    fn button_of(&self, group: usize, (mx, my): (i32, i32)) -> Option<i32> {
        if mx < 0 || my < 0 {
            return None;
        }
        let hits = self.state.groups[group].buttons.iter().filter(|(i, _)| {
            self.button_visible(group, **i)
                .is_some_and(|r| mx >= r[0] && my >= r[1] && mx < r[2] && my < r[3])
        });
        hits.min_by_key(|(i, _)| self.state.sprites[&(BTN_SLOT + group as i32 * 128 + **i)].z)
            .filter(|(_, b)| b.enabled)
            .map(|(i, _)| *i)
    }

    /// Takes the reactions of all buttons. Returns true if shortcuts have to wait.
    pub(super) fn buttons(&mut self) -> bool {
        // Handlers to run; the last one runs first.
        let (mut handlers, mut busy) = (vec![], false);
        for number in 0..self.state.groups.len() {
            let now = self.state.now;
            let current = &self.state.groups[number];
            // A locked group does not notice the cursor leaving either.
            if !current.active || current.lock_until.is_some_and(|t| now < t) {
                continue;
            }
            let mut done = None;
            if let Some((i, sound)) = current.down {
                // A pressed button acts when its sound has ended.
                match sound {
                    None => self.press(number, i),
                    Some(t) if now >= t => {
                        done = Some(i);
                        self.state.groups[number].down = None
                    }
                    _ => {}
                }
            } else {
                let hit = self.pointed(number);
                let gr = &mut self.state.groups[number];
                let new = std::mem::replace(&mut gr.hover, hit) != hit;
                for (i, b) in gr.buttons.iter_mut().filter(|(_, b)| b.enabled) {
                    b.look = (hit == Some(*i)) as i32
                }
                if let Some(i) = hit {
                    let again = gr.buttons[&i].flags & 3 == 2 && self.ext.repeat & keys::LEFT_BUTTON != 0;
                    if self.input.click && gr.buttons[&i].flags & 3 != 0 || again {
                        self.press(number, i)
                    } else if new {
                        // Several of these may sound at once.
                        let (se, ch) = (gr.sounds[0], HOVER_SOUND + number as i32 * 8);
                        let ch = (ch..ch + 5).find(|c| !self.sounding(Bus::Se, *c)).unwrap_or(ch);
                        self.play(Bus::Se, ch, &self.name(se), Playing::default(), 0);
                    }
                }
            }
            if self.state.groups[number].down.is_some() {
                // Nothing else gets to see the keys meanwhile.
                busy = true;
                (
                    self.input.click,
                    self.input.right,
                    self.input.keys,
                    self.input.held,
                    self.input.ctrl,
                ) = (false, false, 0, 0, false);
                continue;
            }
            let hurry = self.skipping() || self.advance();
            let group = &mut self.state.groups[number];
            if let Some(i) = done {
                busy = true;
                let click = group.buttons.get(&i).map_or(0, |b| b.click);
                if click != 0 {
                    group.pushed = i;
                    handlers.push(click);
                    if !hurry {
                        self.state.locked = now + 100
                    }
                    // A click also counts as leaving the button, which happens first.
                    if let Some(h) = group.entered.take() {
                        group.offmouse = h;
                        if let Some(b) = group.buttons.get(&h) {
                            handlers.push(b.leave)
                        }
                    }
                }
            } else if let Some(h) = group.entered {
                // Going from one button straight to another leaves the first one now and enters the second one next time.
                if group.hover != Some(h) {
                    if let Some(b) = group.buttons.get(&h) {
                        handlers.push(b.leave)
                    }
                    (group.offmouse, group.entered) = (h, None);
                    if group.hover.is_none() && !hurry {
                        self.state.locked = now + 50
                    }
                }
            } else if let Some(h) = group.hover
                && group.buttons[&h].over != 0
            {
                handlers.push(group.buttons[&h].over);
                (group.onmouse, group.entered) = (h, Some(h));
                if !hurry {
                    self.state.locked = now + 50
                }
            }
        }
        for l in handlers {
            self.enter(l, FrameKind::Button)
        }
        busy
    }

    pub(super) fn press(&mut self, g: usize, i: i32) {
        let (se, ch) = (self.state.groups[g].sounds[1], HOVER_SOUND + g as i32 * 8 + 5);
        self.stop(Bus::Se, ch, 0);
        self.play(Bus::Se, ch, &self.name(se), Playing::default(), 0);
        let end = self.state.sounds.get(&(Bus::Se, ch)).map_or(0, |p| p.until);
        let current = &mut self.state.groups[g];
        current.down = Some((i, Some(end)));
        if let Some(b) = current.buttons.get_mut(&i).filter(|b| b.enabled) {
            b.look = 2
        }
    }

    /// Brings the look of the buttons up to date with what the script just did.
    pub(super) fn dress_buttons(&mut self) {
        for (k, on) in [(0, self.skip), (2, self.auto)] {
            if let Some((g, i)) = self.state.linked[k]
                && let Some(b) = self.state.groups.get_mut(g).and_then(|g| g.buttons.get_mut(&i))
            {
                b.toggle = on as i32
            }
        }
        // The plate behind the speaker's name, which replays the voice if there is one.
        if self.state.text.visible {
            let (named, voiced) = (
                !self.state.text.name.is_empty(),
                !self.state.text.voice.is_empty(),
            );
            if let Some((g, i)) = self.state.linked[3]
                && let Some(sprite) = self.button(g as i32, i)
            {
                sprite.visible = named
            }
            if let Some((g, i)) = self.state.linked[1] {
                if !named {
                    if let Some(s) = self.button(g as i32, i) {
                        s.visible = false
                    }
                } else if let Some(b) = self.state.groups[g].buttons.get_mut(&i) {
                    (b.enabled, b.toggle) = (voiced, !voiced as i32)
                }
            }
        }
        for number in 0..self.state.groups.len() {
            for (&i, b) in &self.state.groups[number].buttons {
                if let Some(s) = self.state.sprites.get_mut(&(BTN_SLOT + number as i32 * 128 + i)) {
                    s.cell.1 = b.toggle * 3 + b.look
                }
            }
        }
    }

    /// Script-defined shortcuts. Slots have a fixed meaning in the original runtime.
    /// Runs the handler of a shortcut. Returns true if there was one.
    pub(super) fn system_buttons(&mut self) -> bool {
        let i = &self.input;
        let key = |b: u32| i.keys >> b & 1 != 0;
        let pressed = |slot: i32| match slot {
            0 => i.right,
            1 => i.wheel > 0,
            2 => i.wheel < 0,
            3 => i.click,
            4..=15 => key(slot as u32 + 7),   // F1..=F12
            16 => key(0),                     // Esc
            17..=20 => key(slot as u32 - 10), // up, down, left, right
            _ => false,
        };
        // Not while another key is held down.
        if self.ext.on != 0 {
            return false;
        }
        let hit = self
            .state
            .sys_btn
            .iter()
            .find(|(k, v)| v.1 && pressed(**k))
            .map(|(_, v)| v.0);
        let Some(l) = hit.filter(|l| *l != 0) else {
            return false;
        };
        if !(self.skipping() || self.advance()) {
            self.state.locked = self.state.now + 50
        }
        self.enter(l, FrameKind::Button);
        true
    }

    pub fn button_list(&self) -> Vec<String> {
        let mut lines = vec![];
        for (number, group) in self.state.groups.iter().enumerate().filter(|g| g.1.active) {
            for (i, button) in &group.buttons {
                let n = self
                    .state
                    .sprites
                    .get(&(BTN_SLOT + number as i32 * 128 + i))
                    .map(|s| &s.src);
                lines.push(format!(
                    "{number}/{i} at={:?} rect={:?} enabled={} toggle={} look={} lock={:?} {n:?}",
                    self.state
                        .sprites
                        .get(&(BTN_SLOT + number as i32 * 128 + i))
                        .map(|s| (s.x, s.y, s.color >> 24, s.visible)),
                    self.button_visible(number, *i),
                    button.enabled,
                    button.toggle,
                    button.look,
                    group.lock_until
                ));
            }
        }
        lines
    }

    pub(super) fn button(&mut self, g: i32, i: i32) -> Option<&mut Sprite> {
        self.state.sprites.get_mut(&(BTN_SLOT + g * 128 + i))
    }

    pub(super) fn group_ids(&self, g: i32) -> Vec<i32> {
        self.state
            .groups
            .get(g as usize)
            .map_or(vec![], |g| g.buttons.keys().copied().collect())
    }

    pub(super) fn release_button(&mut self, g: i32, i: i32) {
        self.remove(BTN_SLOT + g * 128 + i);
        if let Some(group) = self.state.groups.get_mut(g as usize) {
            group.buttons.remove(&i);
            if group.hover == Some(i) {
                group.hover = None
            }
            if group.entered == Some(i) {
                group.entered = None
            }
        }
    }

    pub(super) fn release_group(&mut self, g: i32, all: bool) {
        for i in self.group_ids(g) {
            self.release_button(g, i)
        }
        if all && let Some(gr) = self.state.groups.get_mut(g as usize) {
            *gr = Group::default()
        }
    }
}
