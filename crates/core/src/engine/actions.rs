//! Movements, fades and other changes over time.
use super::*;

impl Engine {
    pub(super) fn animate(&mut self) {
        let now = self.state.now;
        self.follow_voices();
        let duck = self.system.duck[0] != 0 && self.system.duck[2] != 0 && self.sounding(Bus::Voice, -1);
        if duck != self.ducked {
            self.ducked = duck;
            self.push_volumes()
        }
        self.fade_volumes();
        for sprite in self.state.sprites.values_mut() {
            sprite.act = Offset::default();
            let at = (sprite.x + sprite.ox, sprite.y + sprite.oy);
            if let Some(a) = &mut sprite.anim
                && !sprite.anim_pending
            {
                sprite.anim_off = a.update(now, at)
            }
            if sprite.wave.as_ref().is_some_and(|w| w.at(now).is_none()) {
                sprite.wave = None
            }
            if sprite
                .shake
                .as_ref()
                .is_some_and(|k| k.dur >= 0 && now >= k.start + k.dur as u64)
            {
                sprite.shake = None
            }
            if !sprite.closing
                && sprite
                    .trans
                    .as_ref()
                    .is_some_and(|t| now >= t.start + t.dur as u64)
            {
                sprite.trans = None
            }
        }
        self.state
            .sprites
            .retain(|_, s| !(s.closing && s.trans.as_ref().is_none_or(|t| now >= t.start + t.dur as u64)));
        if self
            .state
            .shake
            .as_ref()
            .is_some_and(|k| k.dur >= 0 && now >= k.start + k.dur as u64)
        {
            self.state.shake = None
        }
        if self.state.flash.is_some_and(|(_, s, d)| now >= s + d as u64) {
            self.state.flash = None
        }
        if self.state.raster.as_ref().is_some_and(|r| r.1.at(now).is_none()) {
            self.state.raster = None
        }
        for w in &mut self.state.weather {
            if w.as_ref().is_some_and(|w| w.over(now)) {
                *w = None
            }
        }
        for n in 0..8 {
            self.update_action(n)
        }
        self.follow_parents();
        let text_box = &self.state.text;
        let on = if !text_box.visible || text_box.body.is_empty() {
            0
        } else if self.skip {
            2
        } else if !text_box.icon {
            0
        } else if self.auto {
            3
        } else {
            1
        };
        for i in 1..=3 {
            let Some((src, visible)) = self
                .state
                .sprites
                .get(&(BASE_SLOT + i))
                .map(|s| (s.src.clone(), i == on))
            else {
                continue;
            };
            // The pictures of an icon lie side by side.
            let count = if visible {
                self.cache
                    .get(&self.assets, &src)
                    .map_or(1, |s| s.img.width as i32 / s.cell().0.max(1))
                    .max(1)
            } else {
                1
            };
            let frame =
                now.saturating_sub(self.state.icon_at) / self.state.icon_ms[i as usize - 1].max(1) as u64;
            let s = self.state.sprites.get_mut(&(BASE_SLOT + i)).unwrap();
            (s.visible, s.cell) = (visible, ((frame % count as u64) as i32, 0));
        }
    }

    pub(super) fn update_action(&mut self, index: usize) {
        let now = self.state.now;
        if self.state.actions[index].mode == 0 {
            return;
        }
        let running = self.state.actions[index].clone();
        let elapsed = now.saturating_sub(running.start);
        let mut end = 0u64;
        for (&line, secs) in &running.lines {
            let mut at = 0u64;
            for (i, section) in secs.iter().enumerate() {
                let (s0, s1) = (at, at + section.dur as u64);
                at = s1;
                if elapsed < s0 || running.done.contains(&(line, i)) {
                    continue;
                }
                if section.kind == 9 && !running.done.contains(&(line, 100 + i)) {
                    // Sounds start with their section.
                    self.state.actions[index].done.push((line, 100 + i));
                    if let Some((file, name, kind)) = self.state.loaded.get(&section.target).cloned() {
                        self.effect(
                            section.target,
                            file,
                            &name,
                            section.params[0] & 1 | if section.params[1] != 0 { 4 } else { 0 },
                            section.params[1],
                            kind,
                        )
                    }
                }
                if elapsed >= s1 {
                    self.apply(section, 1.0, true);
                    self.state.actions[index].done.push((line, i));
                } else {
                    self.apply(section, (elapsed - s0) as f32 / section.dur.max(1) as f32, false);
                }
            }
            end = end.max(at);
        }
        if elapsed >= end {
            let action = &mut self.state.actions[index];
            if running.mode == 3 && running.loops != 1 && end > 0 {
                (action.start, action.loops) = (
                    now,
                    if running.loops > 0 {
                        running.loops - 1
                    } else {
                        running.loops
                    },
                );
                action.done.clear();
            } else {
                *action = Action::default()
            }
        }
    }

    pub(super) fn finish_action(&mut self, n: usize) {
        let action = std::mem::take(&mut self.state.actions[n]);
        if action.mode == 0 {
            return;
        }
        for (&l, secs) in &action.lines {
            for (i, s) in secs.iter().enumerate() {
                if !action.done.contains(&(l, i)) {
                    self.apply(s, 1.0, true)
                }
            }
        }
    }

    pub(super) fn apply(&mut self, section: &Section, time: f32, commit: bool) {
        let params = section.params;
        let jitter = (self.random() % 2001) as f32 / 1000.0 - 1.0;
        let jitter2 = (self.random() % 2001) as f32 / 1000.0 - 1.0;
        if section.kind == 9 {
            return;
        }
        let slot = self.slot(section.target);
        let whole = self
            .state
            .sprites
            .get(&slot)
            .and_then(|s| self.cache.peek(&s.src))
            .map_or((0, 0), |f| f.cell());
        let width = self
            .state
            .sprites
            .get(&slot)
            .and_then(|s| self.cell_size(s))
            .map_or(0, |c| c.0);
        let Some(sprite) = self.state.sprites.get_mut(&slot) else {
            return;
        };
        let mut offset = Offset::default();
        let progress = match section.kind {
            6 => ease(params[1] as u8, time),
            7 => ease(2, time),
            8 => ease(1, time),
            13 | 14 | 16 => ease(params[0] as u8, time),
            18 | 19 => ease(params[9] as u8, time),
            15 => ease(3, time),
            _ => time,
        };
        match section.kind {
            0 | 7 | 8 | 15 => {
                (offset.x, offset.y) = (params[0] as f32 * progress, params[1] as f32 * progress)
            }
            1 if !commit => {
                let strength = params[1] as f32 * (1.0 - time);
                offset.rough = true;
                if params[0] != 0 {
                    offset.x = strength * jitter
                }
                if params[0] != 1 {
                    offset.y = strength * jitter2
                }
            }
            2 => offset.alpha = params[0] as f32 * progress,
            4 => offset.rot = params[2] as f32 * progress,
            5 => offset.scale = params[0] as f32 / 100.0 * progress,
            6 => offset.x = (Self::pos_x(params[0], width) - sprite.x) as f32 * progress,
            10 => {
                // One pixel per interval in a straight line.
                let (x, y) = (params[0] as f32, params[1] as f32);
                let len = x.hypot(y);
                if len > 0.0 {
                    let d = (time * section.dur as f32 / params[2].max(1) as f32)
                        .floor()
                        .min(len)
                        / len;
                    (offset.x, offset.y) = ((x * d).trunc(), (y * d).trunc())
                }
            }
            11 => {
                sprite.cell = (params[0], params[1]);
                sprite.rect = None;
                return;
            }
            12 => {
                sprite.rect = Some([
                    params[0],
                    params[1],
                    params[0].saturating_add(params[2]),
                    params[1].saturating_add(params[3]),
                ]);
                return;
            }
            16 => {
                let from = sprite.rect.unwrap_or([
                    sprite.cell.0 * whole.0,
                    sprite.cell.1 * whole.1,
                    (sprite.cell.0 + 1) * whole.0,
                    (sprite.cell.1 + 1) * whole.1,
                ]);
                let rect =
                    std::array::from_fn(|i| from[i] + (params[1 + i] as f32 * progress).round() as i32);
                if commit {
                    sprite.rect = Some(rect)
                } else {
                    sprite.act.rect = Some(rect)
                }
                return;
            }
            17 => {
                for (o, p) in offset.color.iter_mut().zip(params) {
                    *o = p as f32 * progress
                }
            }
            18 | 19 => {
                let orbit = crate::anim::Orbit {
                    at: [params[0], params[1], params[2], params[3]],
                    delta: [params[4], params[5], params[6], params[7]],
                };
                if !commit || section.kind == 18 {
                    (offset.x, offset.y) = orbit.point(progress)
                }
            }
            13 => offset.scale = params[1] as f32 / 100.0 * progress,
            14 => offset.rot = params[3] as f32 * progress,
            _ => return,
        }
        if commit {
            sprite.x += offset.x.round() as i32;
            sprite.y += offset.y.round() as i32;
            sprite.scale += offset.scale;
            sprite.rot[2] += offset.rot as i32;
            let a = ((sprite.color >> 24) as f32 + offset.alpha)
                .round()
                .clamp(0.0, 255.0) as u32;
            sprite.color = tinted(sprite.color & 0xff_ffff | a << 24, offset.color);
        } else {
            sprite.act.add(&offset, 1.0)
        }
    }

    pub(super) fn add_section(&mut self, kind: u8, n: usize) {
        let line = self.state.vm.pop();
        let target = if kind == 3 { 0 } else { self.state.vm.pop() };
        let mut params = [0; 10];
        params.iter_mut().take(n).for_each(|p| *p = self.state.vm.pop());
        let dur = self.state.vm.pop().max(1) as u32;
        if kind >= 18 {
            params[9] = self.state.vm.pop()
        }
        let cur = self.state.action_cur;
        if (0..32).contains(&line) {
            self.state.actions[cur]
                .lines
                .entry(line)
                .or_default()
                .push(Section {
                    kind,
                    target,
                    params,
                    dur,
                })
        }
    }

    pub(super) fn action_index(&self, n: i32) -> Option<usize> {
        if n == -1 {
            Some(self.state.action_cur)
        } else {
            usize::try_from(n).ok().filter(|&n| n < 8)
        }
    }

    pub(super) fn start_action(&mut self, mode: u8) {
        let [n, time] = self.args();
        let Some(n) = self.action_index(n) else { return };
        let (now, instant) = (self.state.now, !self.effects() || self.fast());
        let action = &mut self.state.actions[n];
        if action.mode != 0 {
            return;
        }
        (action.mode, action.start, action.loops) = (mode, now, if mode == 3 { time } else { 0 });
        action.done.clear();
        if instant && mode != 3 {
            self.finish_action(n)
        } else if mode == 2 {
            self.state.block = Block::Action(n)
        }
    }
}
