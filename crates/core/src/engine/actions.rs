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
        for s in self.state.sprites.values_mut() {
            s.act = Offset::default();
            let at = (s.x + s.ox, s.y + s.oy);
            if let Some(a) = &mut s.anim
                && !s.anim_pending
            {
                s.anim_off = a.update(now, at)
            }
            if s.wave.as_ref().is_some_and(|w| w.at(now).is_none()) {
                s.wave = None
            }
            if s.shake
                .as_ref()
                .is_some_and(|k| k.dur >= 0 && now >= k.start + k.dur as u64)
            {
                s.shake = None
            }
            if !s.closing && s.trans.as_ref().is_some_and(|t| now >= t.start + t.dur as u64) {
                s.trans = None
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
        let t = &self.state.text;
        let on = if !t.visible || t.body.is_empty() {
            0
        } else if self.skip {
            2
        } else if !t.icon {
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

    pub(super) fn update_action(&mut self, n: usize) {
        let now = self.state.now;
        if self.state.actions[n].mode == 0 {
            return;
        }
        let a = self.state.actions[n].clone();
        let t = now.saturating_sub(a.start);
        let mut end = 0u64;
        for (&line, secs) in &a.lines {
            let mut at = 0u64;
            for (i, s) in secs.iter().enumerate() {
                let (s0, s1) = (at, at + s.dur as u64);
                at = s1;
                if t < s0 || a.done.contains(&(line, i)) {
                    continue;
                }
                if s.kind == 9 && !a.done.contains(&(line, 100 + i)) {
                    // Sounds start with their section.
                    self.state.actions[n].done.push((line, 100 + i));
                    if let Some((file, name, kind)) = self.state.loaded.get(&s.target).cloned() {
                        self.effect(
                            s.target,
                            file,
                            &name,
                            s.p[0] & 1 | if s.p[1] != 0 { 4 } else { 0 },
                            s.p[1],
                            kind,
                        )
                    }
                }
                if t >= s1 {
                    self.apply(s, 1.0, true);
                    self.state.actions[n].done.push((line, i));
                } else {
                    self.apply(s, (t - s0) as f32 / s.dur.max(1) as f32, false);
                }
            }
            end = end.max(at);
        }
        if t >= end {
            let ac = &mut self.state.actions[n];
            if a.mode == 3 && a.loops != 1 && end > 0 {
                (ac.start, ac.loops) = (now, if a.loops > 0 { a.loops - 1 } else { a.loops });
                ac.done.clear();
            } else {
                *ac = Action::default()
            }
        }
    }

    pub(super) fn finish_action(&mut self, n: usize) {
        let a = std::mem::take(&mut self.state.actions[n]);
        if a.mode == 0 {
            return;
        }
        for (&l, secs) in &a.lines {
            for (i, s) in secs.iter().enumerate() {
                if !a.done.contains(&(l, i)) {
                    self.apply(s, 1.0, true)
                }
            }
        }
    }

    pub(super) fn apply(&mut self, s: &Section, t: f32, commit: bool) {
        let p = s.p;
        let jitter = (self.random() % 2001) as f32 / 1000.0 - 1.0;
        let jitter2 = (self.random() % 2001) as f32 / 1000.0 - 1.0;
        if s.kind == 9 {
            return;
        }
        let slot = self.slot(s.target);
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
        let Some(sp) = self.state.sprites.get_mut(&slot) else {
            return;
        };
        let mut o = Offset::default();
        let k = match s.kind {
            6 => ease(p[1] as u8, t),
            7 => ease(2, t),
            8 => ease(1, t),
            13 | 14 | 16 => ease(p[0] as u8, t),
            18 | 19 => ease(p[9] as u8, t),
            15 => ease(3, t),
            _ => t,
        };
        match s.kind {
            0 | 7 | 8 | 15 => (o.x, o.y) = (p[0] as f32 * k, p[1] as f32 * k),
            1 if !commit => {
                let a = p[1] as f32 * (1.0 - t);
                o.rough = true;
                if p[0] != 0 {
                    o.x = a * jitter
                }
                if p[0] != 1 {
                    o.y = a * jitter2
                }
            }
            2 => o.alpha = p[0] as f32 * k,
            4 => o.rot = p[2] as f32 * k,
            5 => o.scale = p[0] as f32 / 100.0 * k,
            6 => o.x = (Self::pos_x(p[0], width) - sp.x) as f32 * k,
            10 => {
                // One pixel per interval in a straight line.
                let (x, y) = (p[0] as f32, p[1] as f32);
                let len = x.hypot(y);
                if len > 0.0 {
                    let d = (t * s.dur as f32 / p[2].max(1) as f32).floor().min(len) / len;
                    (o.x, o.y) = ((x * d).trunc(), (y * d).trunc())
                }
            }
            11 => {
                sp.cell = (p[0], p[1]);
                sp.rect = None;
                return;
            }
            12 => {
                sp.rect = Some([p[0], p[1], p[0].saturating_add(p[2]), p[1].saturating_add(p[3])]);
                return;
            }
            16 => {
                let r = sp.rect.unwrap_or([
                    sp.cell.0 * whole.0,
                    sp.cell.1 * whole.1,
                    (sp.cell.0 + 1) * whole.0,
                    (sp.cell.1 + 1) * whole.1,
                ]);
                let r = std::array::from_fn(|i| r[i] + (p[1 + i] as f32 * k).round() as i32);
                if commit {
                    sp.rect = Some(r)
                } else {
                    sp.act.rect = Some(r)
                }
                return;
            }
            17 => {
                for (o, p) in o.color.iter_mut().zip(p) {
                    *o = p as f32 * k
                }
            }
            18 | 19 => {
                let c = crate::anim::Orbit {
                    at: [p[0], p[1], p[2], p[3]],
                    delta: [p[4], p[5], p[6], p[7]],
                };
                if !commit || s.kind == 18 {
                    (o.x, o.y) = c.point(k)
                }
            }
            13 => o.scale = p[1] as f32 / 100.0 * k,
            14 => o.rot = p[3] as f32 * k,
            _ => return,
        }
        if commit {
            sp.x += o.x.round() as i32;
            sp.y += o.y.round() as i32;
            sp.scale += o.scale;
            sp.rot[2] += o.rot as i32;
            let a = ((sp.color >> 24) as f32 + o.alpha).round().clamp(0.0, 255.0) as u32;
            sp.color = tinted(sp.color & 0xff_ffff | a << 24, o.color);
        } else {
            sp.act.add(&o, 1.0)
        }
    }

    pub(super) fn add_section(&mut self, kind: u8, n: usize) {
        let line = self.state.vm.pop();
        let target = if kind == 3 { 0 } else { self.state.vm.pop() };
        let mut p = [0; 10];
        p.iter_mut().take(n).for_each(|p| *p = self.state.vm.pop());
        let dur = self.state.vm.pop().max(1) as u32;
        if kind >= 18 {
            p[9] = self.state.vm.pop()
        }
        let cur = self.state.action_cur;
        if (0..32).contains(&line) {
            self.state.actions[cur]
                .lines
                .entry(line)
                .or_default()
                .push(Section { kind, target, p, dur })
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
        let a = &mut self.state.actions[n];
        if a.mode != 0 {
            return;
        }
        (a.mode, a.start, a.loops) = (mode, now, if mode == 3 { time } else { 0 });
        a.done.clear();
        if instant && mode != 3 {
            self.finish_action(n)
        } else if mode == 2 {
            self.state.block = Block::Action(n)
        }
    }
}
