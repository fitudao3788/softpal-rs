//! Commands of the effects of the whole screen.
use super::*;

impl Engine {
    pub(super) fn effect_command(&mut self, function: u8) {
        let now = self.state.now;
        match function {
            // effect_stop
            0 => {
                let [m, fade] = self.args();
                let fade = if self.skipping() { 0 } else { fade };
                self.stop_weather(m, fade);
                if m & 1 == 0 {
                    return;
                }
                // A fading shake behaves like a finite one that starts now.
                self.state.shake = self.state.shake.take().filter(|_| fade > 0).map(|s| Shake {
                    start: now,
                    dur: fade,
                    ..s
                });
            }
            // shake
            1 => {
                let [kind, amp, dur, _] = self.args();
                if dur != -1 && (!self.effects() || self.skipping()) {
                    return;
                }
                self.state.shake = Some(Shake {
                    kind,
                    amp,
                    start: now,
                    dur,
                });
                if dur != -1 {
                    self.state.block = Block::Time {
                        until: now + dur.max(0) as u64,
                        skip: true,
                    }
                }
            }
            // flush
            2 => {
                let [r, g, b, d] = self.args();
                if !self.effects() || self.skipping() {
                    self.yielded = true;
                    return;
                }
                self.state.flash = Some((
                    (r as u32 & 255) << 16 | (g as u32 & 255) << 8 | b as u32 & 255,
                    now,
                    d.max(1) as u32,
                ));
                self.state.block = Block::Time {
                    until: now + d.max(0) as u64,
                    skip: true,
                };
            }
            // snow
            3 => self.start_weather(false),
            // sakura
            4 => self.start_weather(true),
            // raster
            5 => {
                let words = self.args();
                self.state.raster = Some((
                    words,
                    Wave {
                        x: words[1],
                        y: words[2],
                        period: words[3].max(1) as u32,
                        start: now,
                        end: None,
                    },
                ))
            }
            _ => self.unknown_command(0x10, function),
        }
    }

    pub(super) fn raster_command(&mut self, function: u8) {
        let now = self.state.now;
        match function {
            // fx_effect_cls
            0 => {
                let [i] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.wave = None
                }
            }
            // fx_raster_stop
            1 => {
                let [i, fade] = self.args();
                let fade = if self.skipping() { 0 } else { fade.max(0) as u32 };
                if let Some(w) = self.state.sprites.get_mut(&i).and_then(|s| s.wave.as_mut()) {
                    w.end = Some((now, fade))
                }
            }
            // fx_effect_wait
            2 => {
                let [i] = self.args();
                let until = self
                    .state
                    .sprites
                    .get(&i)
                    .and_then(|s| s.wave.as_ref())
                    .map(|w| w.end.map_or(w.start + w.period as u64, |e| e.0 + e.1 as u64));
                if let Some(until) = until.filter(|u| *u > now) {
                    self.state.block = Block::Time { until, skip: true }
                }
            }
            // fx_raster_start
            3 => {
                let [i, x, y, ms] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.wave = Some(Wave {
                        x,
                        y,
                        period: ms.max(1) as u32,
                        start: now,
                        end: None,
                    })
                }
            }
            _ => self.unknown_command(0x13, function),
        }
    }
}
