//! Falling snow and petals. Positions are a function of time, so nothing has to be simulated.
use super::*;

#[derive(Clone)]
pub(super) struct Weather {
    petals: bool,
    args: [i32; 4],
    src: Option<Source>,
    start: u64,
    end: Option<(u64, u32)>,
}

fn hash(a: u64, b: u64, c: u64) -> i32 {
    let mut x = a.wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ b.wrapping_mul(0xbf58_476d_1ce4_e5b9)
        ^ c.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    x = x.wrapping_mul(0xd6e8_feb8_6659_fd93);
    (x >> 33) as i32
}

/// Where flake `i` is after `t` ms: layer (2 is the nearest), x, y and scale.
fn flake(petals: bool, i: u64, t: u64, wind: i32, (w, h): (i32, i32), size: i32) -> (i32, f32, f32, f32) {
    let layer = (i % 3) as i32;
    let y0 = -(hash(i, 0, 1) % (h * 2) + size);
    let y1 = h + size;
    let dur = if petals {
        (y1 - y0) * 10 - layer * 1024
    } else {
        let a = 512 - wind.abs();
        (a / 51 + 1) * (y1 - y0) - a * layer
    }
    .max(500) as u64;
    let x1 = hash(i, 1 + t / dur, 2) % (w * 3 / 2) - w / 4;
    let progress = (t % dur) as f32 / dur as f32;
    let x = (x1 - wind) as f32 + wind as f32 * progress;
    let sway = ((hash(i, 0, 3) as u64 + t / 16) % 512) as f32 * std::f32::consts::TAU / 512.0;
    (
        layer,
        x + 50.0 * sway.sin(),
        y0 as f32 + (y1 - y0) as f32 * progress,
        if petals {
            1.0 - (2 - layer) as f32 * 0.25
        } else {
            1.0
        },
    )
}

impl Weather {
    /// The order in save files: file, type, count, wind.
    pub fn words(&self) -> [i32; 4] {
        self.args
    }
    pub fn from_words(kind: usize, args: [i32; 4], now: u64) -> Self {
        Self {
            petals: kind == 1,
            args,
            src: None,
            start: now,
            end: None,
        }
    }
    pub fn ending(&self) -> bool {
        self.end.is_some()
    }
    pub fn over(&self, now: u64) -> bool {
        self.end.is_some_and(|(s, d)| now >= s + d as u64)
    }
}

impl Engine {
    pub(super) fn start_weather(&mut self, petals: bool) {
        let [file, kind, wind, count] = self.args();
        let wind = if wind == 0 { 1 } else { wind.clamp(-512, 512) };
        let count = count.clamp(1, if petals { 127 } else { 255 });
        self.mark(file);
        self.state.weather[petals as usize] = Some(Weather::from_words(
            petals as usize,
            [file, kind, count, wind],
            self.state.now,
        ));
    }
    /// Bits: 1 shake, 4 snow, 8 petals, 16 ripple.
    pub(super) fn stop_weather(&mut self, mask: i32, fade: i32) {
        let end = Some((self.state.now, fade.max(0) as u32));
        for (i, bit) in [4, 8].into_iter().enumerate() {
            if mask & bit != 0
                && let Some(w) = &mut self.state.weather[i]
            {
                w.end = end
            }
        }
        if mask & 16 != 0
            && let Some(r) = &mut self.state.raster
        {
            r.1.end = end
        }
    }
    /// Pictures of all flakes with their depth, far ones first.
    pub(super) fn flakes(&mut self) -> Vec<(i32, Draw)> {
        let now = self.state.now;
        let mut out = vec![];
        for side in 0..2 {
            let Some(mut w) = self.state.weather[side].clone() else {
                continue;
            };
            if w.src.is_none() {
                w.src = self.source(w.args[0]);
                self.state.weather[side].as_mut().unwrap().src.clone_from(&w.src);
            }
            let Some(src) = w.src else { continue };
            let Some((cell, sheet)) = self
                .cache
                .get(&self.assets, &src)
                .map(|s| (s.cell(), (s.img.width as i32, s.img.height as i32)))
            else {
                continue;
            };
            let (cols, rows) = ((sheet.0 / cell.0.max(1)).max(1), (sheet.1 / cell.1.max(1)).max(1));
            let alpha = w
                .end
                .map_or(1.0, |(s, d)| 1.0 - now.saturating_sub(s) as f32 / d.max(1) as f32)
                .clamp(0.0, 1.0);
            for i in 0..w.args[2] as u64 {
                let elapsed = now.saturating_sub(w.start);
                let (layer, x, y, scale) = flake(
                    w.petals,
                    i,
                    elapsed,
                    w.args[3],
                    (width() as i32, height() as i32),
                    cell.1,
                );
                if y <= -cell.1 as f32 {
                    continue;
                }
                let frame = if w.petals {
                    (
                        (elapsed / (50 + hash(i, 0, 4) % 50) as u64) as i32 % cols,
                        layer % rows,
                    )
                } else {
                    (layer % cols, 0)
                };
                let z = if w.petals {
                    (500 - layer) * 10
                } else {
                    (499 - layer) * 10
                };
                out.push((
                    z,
                    Draw {
                        id: -1 - (side as i64 * 1000 + i as i64),
                        scale,
                        cell: frame,
                        color: 0xff_ffff | ((alpha * 255.0) as u32) << 24,
                        ..Draw::image(src.clone(), x, y)
                    },
                ));
            }
        }
        out.sort_by_key(|f| -f.0);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flakes_cross_the_screen() {
        for petals in [false, true] {
            for i in 0..100 {
                for wind in [-512, 1, 300] {
                    let at = |t| flake(petals, i, t, wind, (1280, 720), 32);
                    assert!(at(0).2 <= -32.0);
                    let ys: Vec<f32> = (0..400).map(|t| at(t * 100).2).collect();
                    assert!(
                        ys.iter().any(|y| *y > 600.0) && ys.iter().all(|y| *y <= 752.0),
                        "{petals} {i} {wind}"
                    );
                }
            }
        }
    }
}
