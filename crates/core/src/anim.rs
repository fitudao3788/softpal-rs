//! `.ANI` byte code: a list of `opcode, i32 args...` ending in a table of jump targets.
//! Several tracks can run side by side; their movements add up.

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Offset {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub alpha: f32,
    pub rot: f32,
    /// Change of the 16-bit red, green and blue offsets.
    pub color: [f32; 3],
    pub cell: Option<(i32, i32)>,
    pub rect: Option<[i32; 4]>,
    /// The position is a random one.
    pub rough: bool,
}
impl Offset {
    fn line(x: i32, y: i32) -> Self {
        Self {
            x: x as f32,
            y: y as f32,
            ..Default::default()
        }
    }
    pub fn add(&mut self, offset: &Offset, share: f32) {
        self.x += offset.x * share;
        self.y += offset.y * share;
        self.scale += offset.scale * share;
        self.alpha += offset.alpha * share;
        self.rot += offset.rot * share;
        self.rough |= offset.rough;
        for (a, b) in self.color.iter_mut().zip(offset.color) {
            *a += b * share
        }
    }
}

/// Movement on an ellipse: angles x, y (1/512 turns), radii x, y and how much each changes over time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orbit {
    pub at: [i32; 4],
    pub delta: [i32; 4],
}
impl Orbit {
    pub fn point(&self, k: f32) -> (f32, f32) {
        let v: [i32; 4] = std::array::from_fn(|i| self.at[i] + (self.delta[i] as f32 * k) as i32);
        let sin = |a: i32| ((a & 511) as f32 * std::f32::consts::TAU / 512.0).sin();
        (
            (v[2] as f32 * sin(v[0])).trunc(),
            (v[3] as f32 * sin(v[1] + 128)).trunc(),
        )
    }
}

#[derive(Clone, Debug)]
enum Path {
    Line(Offset),
    Orbit(Orbit, bool),
}
#[derive(Clone, Debug)]
struct Tween {
    path: Path,
    start: u64,
    dur: u32,
    ease: u8,
}
#[derive(Clone, Debug)]
struct Track {
    pc: usize,
    wait_until: u64,
}

#[derive(Clone, Debug)]
pub struct Anim {
    pub name: String,
    code: Vec<u8>,
    done: Offset,
    tweens: Vec<Tween>,
    /// The main track and up to eight that it started.
    tracks: [Option<Track>; 9],
    rng: u32,
    pub ended: bool,
}

/// Easing used by tweens and actions: 0 linear, 1 accelerate, 2 decelerate, 3 sine.
pub fn ease(kind: u8, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    match kind {
        1 => (-0.55 * (1.0 - t).log10()).min(1.0),
        2 => 1.0 - (-0.8 * t.log10()).min(1.0),
        3 => (t * std::f32::consts::FRAC_PI_2).sin(),
        _ => t,
    }
}
/// The same for the flags of a movement: 1 accelerate, 2 decelerate, 4 sine; 2 wins over 1 and 1 over 4.
fn flags(f: i32) -> u8 {
    if f & 2 != 0 {
        2
    } else if f & 1 != 0 {
        1
    } else if f & 4 != 0 {
        3
    } else {
        0
    }
}

impl Anim {
    pub fn new(name: String, code: Vec<u8>, now: u64) -> Self {
        let mut tracks = [const { None }; 9];
        tracks[0] = Some(Track {
            pc: 0,
            wait_until: now,
        });
        Self {
            name,
            code,
            tracks,
            done: Offset::default(),
            tweens: vec![],
            rng: now as u32 ^ 0x9e37_79b9,
            ended: false,
        }
    }
    pub fn restart(&mut self, now: u64) {
        *self = Self::new(
            std::mem::take(&mut self.name),
            std::mem::take(&mut self.code),
            now,
        );
    }
    /// Jump targets are counted from the end of the file.
    fn label(&self, n: i32) -> usize {
        let e = self.code.len() as i64 - 12 - n as i64 * 4;
        usize::try_from(e)
            .ok()
            .and_then(|e| self.code.get(e..e + 4))
            .map_or(usize::MAX, |b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
    }
    /// `at` is the position the sprite has without the animation.
    pub fn update(&mut self, now: u64, at: (i32, i32)) -> Offset {
        // Tracks started by others run in the same update.
        for _ in 0..2 {
            for i in 0..9 {
                let Some(t) = self.tracks[i].take() else { continue };
                if let Some(t) = self.track(t, now, at) {
                    self.tracks[i] = Some(t)
                }
            }
        }
        self.ended = self.tracks.iter().all(Option::is_none);
        self.settle(now);
        let mut offset = self.done.clone();
        for t in &self.tweens {
            let k = ease(t.ease, (now.saturating_sub(t.start)) as f32 / t.dur.max(1) as f32);
            match &t.path {
                Path::Line(d) => offset.add(d, k),
                Path::Orbit(c, _) => {
                    let (x, y) = c.point(k);
                    offset.x += x;
                    offset.y += y
                }
            }
        }
        offset
    }
    fn track(&mut self, mut running: Track, now: u64, at: (i32, i32)) -> Option<Track> {
        let mut budget = 256;
        while now >= running.wait_until {
            budget -= 1;
            if budget == 0 {
                return None;
            }
            let op = *self.code.get(running.pc)?;
            running.pc += 1;
            if let Some((offset, ease)) = self.movement(op, &mut running, at) {
                let dur = self.number(&mut running).max(0) as u32;
                self.tweens.push(Tween {
                    path: Path::Line(offset),
                    start: running.wait_until,
                    dur,
                    ease,
                });
            } else {
                self.control(op, &mut running, now)?
            }
        }
        Some(running)
    }
    /// The next argument.
    fn number(&self, running: &mut Track) -> i32 {
        let bytes = self.code.get(running.pc..running.pc + 4);
        running.pc += 4;
        bytes.map_or(0, |b| i32::from_le_bytes(b.try_into().unwrap()))
    }
    /// Where a plain movement leads, and its easing.
    fn movement(&self, op: u8, running: &mut Track, at: (i32, i32)) -> Option<(Offset, u8)> {
        Some(match op {
            0x00 | 0x0e | 0x0f | 0x12 => {
                let d = Offset::line(self.number(running), self.number(running));
                self.number(running);
                (
                    d,
                    [0, 1, 2, 3][match op {
                        0 => 0,
                        0xe => 1,
                        0xf => 2,
                        _ => 3,
                    }],
                )
            }
            0x02 => (
                Offset {
                    scale: self.number(running) as f32 / 100.0,
                    ..Default::default()
                },
                0,
            ),
            0x03 => (
                Offset {
                    alpha: self.number(running) as f32,
                    ..Default::default()
                },
                0,
            ),
            0x04 => {
                self.number(running);
                self.number(running);
                (
                    Offset {
                        rot: self.number(running) as f32,
                        ..Default::default()
                    },
                    0,
                )
            }
            0x11 => {
                let easing = flags(self.number(running));
                let d = Offset::line(
                    self.number(running).wrapping_sub(at.0),
                    self.number(running).wrapping_sub(at.1),
                );
                self.number(running);
                (d, easing)
            }
            _ => return None,
        })
    }
    /// Everything else. `None` ends the track.
    fn control(&mut self, op: u8, running: &mut Track, now: u64) -> Option<()> {
        let start = running.wait_until;
        match op {
            0x13 | 0xfc | 0xfd => {}
            0xfe | 0x01 => {
                let wait = self.number(running);
                // Negative waits hold the current pose until the sprite is replaced.
                if wait < 0 {
                    return None;
                }
                running.wait_until += wait as u64;
            }
            0x07 => {
                let d = Offset::line(self.number(running), self.number(running));
                self.number(running);
                self.done.add(&d, 1.0);
            }
            0x08 => {
                let (a, b) = (self.number(running), self.number(running));
                self.rng = self.rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                running.wait_until +=
                    (a.max(0) as u64) + (self.rng >> 8) as u64 % (b.saturating_sub(a)).max(1) as u64;
            }
            0x0a => {
                let l = self.number(running);
                running.pc = self.label(l);
                self.settle(now);
            }
            0x0b => {
                let (i, l) = (self.number(running), self.number(running));
                if (0..8).contains(&i) {
                    self.tracks[i as usize + 1] = Some(Track {
                        pc: self.label(l),
                        wait_until: start,
                    })
                }
            }
            0x0c => {
                self.done.cell = Some((self.number(running), self.number(running)));
                self.done.rect = None;
            }
            0x0d => {
                let (x, y, w, h) = (
                    self.number(running),
                    self.number(running),
                    self.number(running),
                    self.number(running),
                );
                self.done.rect = Some([x, y, x.saturating_add(w), y.saturating_add(h)]);
            }
            0x14 => {
                // One pixel per interval, and nothing else until the end is reached.
                let (x, y, ms) = (self.number(running), self.number(running), self.number(running));
                let dur = ((x as f32).hypot(y as f32) * ms.max(0) as f32) as u32;
                self.tweens.push(Tween {
                    path: Path::Line(Offset::line(x, y)),
                    start,
                    dur,
                    ease: 0,
                });
                running.wait_until += dur as u64;
            }
            0x15 | 0x16 => {
                let orbit = Orbit {
                    at: std::array::from_fn(|_| self.number(running)),
                    delta: std::array::from_fn(|_| self.number(running)),
                };
                let dur = self.number(running).max(1) as u32;
                self.tweens.push(Tween {
                    path: Path::Orbit(orbit, op == 0x15),
                    start,
                    dur,
                    ease: 0,
                });
            }
            _ => return None, // 0xFF, and codes the original does not know either
        }
        Some(())
    }
    fn settle(&mut self, now: u64) {
        let Self { tweens, done, .. } = self;
        tweens.retain(|t| {
            let fin = now >= t.start + t.dur as u64;
            if fin {
                match &t.path {
                    Path::Line(d) => done.add(d, 1.0),
                    Path::Orbit(c, stay) => {
                        if *stay {
                            let (x, y) = c.point(1.0);
                            done.x += x;
                            done.y += y
                        }
                    }
                }
            }
            !fin
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn code(ops: &[(u8, &[i32])], labels: &[u32]) -> Vec<u8> {
        let mut c = vec![0xfc, 0x13, 0xfd];
        for (o, a) in ops {
            c.push(*o);
            a.iter().for_each(|v| c.extend(v.to_le_bytes()))
        }
        c.push(0xff);
        labels.iter().rev().for_each(|l| c.extend(l.to_le_bytes()));
        c.extend([0; 8]);
        c
    }
    #[test]
    fn fade_in() {
        let mut a = Anim::new("T".into(), code(&[(3, &[255, 300]), (0xfe, &[300])], &[]), 0);
        assert_eq!(a.update(0, (0, 0)).alpha, 0.0);
        assert!((a.update(150, (0, 0)).alpha - 127.5).abs() < 0.01);
        assert_eq!(a.update(400, (0, 0)).alpha, 255.0);
        assert!(a.ended);
    }
    #[test]
    fn tracks_and_targets() {
        // The second track starts at the instruction behind the end marker of the first one.
        let ops: &[(u8, &[i32])] = &[
            (0x0b, &[0, 0]),
            (0x11, &[0, 30, 40, 0, 100]),
            (0xfe, &[100]),
            (0xff, &[]),
            (0x14, &[0, 10, 10]),
            (0x0d, &[1, 2, 3, 4]),
        ];
        let at = 3 + 9 + 21 + 5 + 1;
        let mut a = Anim::new("T".into(), code(ops, &[at]), 0);
        a.update(0, (10, 20));
        let o = a.update(50, (10, 20));
        assert_eq!((o.x, o.y, o.rect), (10.0, 15.0, None));
        let o = a.update(100, (10, 20));
        assert_eq!((o.x, o.y, o.rect), (20.0, 30.0, Some([1, 2, 4, 6])));
        assert!(a.ended);
    }
    #[test]
    fn easing() {
        for k in 0..4 {
            assert_eq!((ease(k, 0.0), ease(k, 1.0)), (0.0, 1.0))
        }
        assert!(ease(1, 0.5) < 0.2 && ease(2, 0.5) > 0.7);
        let o = Orbit {
            at: [0, 0, 10, 20],
            delta: [128, 0, 0, 0],
        };
        assert_eq!((o.point(0.0), o.point(1.0)), ((0.0, 20.0), (10.0, 20.0)));
    }
    #[test]
    fn garbage_terminates() {
        for b in 0..=255u8 {
            let mut a = Anim::new("T".into(), vec![b; 40], 0);
            a.update(1_000_000, (0, 0));
        }
    }
}
