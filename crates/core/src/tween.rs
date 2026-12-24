//! Pictures between two pictures of the game, for screens that show more than 60 per second.
//! The game itself knows nothing of this: only what both pictures have in common moves on evenly,
//! everything else stays as it was until the later picture is due.
use crate::render::{Frame, Layer, Quad};
use std::{collections::HashMap, sync::Arc};

/// How far x, y, scale and turn may change at once if they did not change like that before.
/// Anything beyond is a jump, such as the start of the next round of a loop.
const JUMP: [f32; 4] = [16.0, 16.0, 0.1, 0.35];
/// The same for opacity and colours.
const FLASH: u32 = 64;

/// What the pictures did at last, to tell movements from jumps.
#[derive(Default)]
pub struct Motion(HashMap<i64, [f32; 4]>);

enum Change {
    Quad {
        by: [f32; 4],
        color: u32,
        wave: Option<[f32; 3]>,
    },
    /// The soft edge of a text or the progress of an effect.
    Number(i32),
    Size(f32),
    Ripple([f32; 3]),
}

pub struct Tween {
    from: Arc<Frame>,
    changes: Vec<(usize, Change)>,
}

fn place(q: &Quad) -> [f32; 4] {
    [q.x, q.y, q.scale, q.rot]
}
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|i| mix(a[i], b[i], t))
}
fn whole(a: i32, b: i32, t: f32) -> i32 {
    mix(a as f32, b as f32, t).round() as i32
}

impl Motion {
    /// The way from `a` to `b`, the pictures of two successive steps. `None` if nothing moves evenly.
    pub fn between(&mut self, previous: &Arc<Frame>, next: &Frame) -> Option<Tween> {
        let quads: HashMap<i64, &Quad> = next
            .layers
            .iter()
            .filter_map(|l| {
                if let Layer::Quad(q) = l {
                    (q.id != 0).then_some((q.id, q))
                } else {
                    None
                }
            })
            .collect();
        let before = std::mem::take(&mut self.0);
        let mut texts = next.layers.iter().filter(|l| matches!(l, Layer::Text { .. }));
        let mut changes = vec![];
        for (i, layer) in previous.layers.iter().enumerate() {
            let same = || {
                next.layers
                    .iter()
                    .find(|m| std::mem::discriminant(*m) == std::mem::discriminant(layer))
            };
            let change = match layer {
                Layer::Quad(earlier) => quads.get(&earlier.id).and_then(|quad| {
                    let (from, to) = (place(earlier), place(quad));
                    let by: [f32; 4] = std::array::from_fn(|i| to[i] - from[i]);
                    if by != [0.0; 4] {
                        self.0.insert(earlier.id, by);
                    }
                    let old = before.get(&earlier.id).copied().unwrap_or_default();
                    let jump =
                        (0..4).any(|i| by[i] != 0.0 && (by[i] - old[i]).abs() > JUMP[i].max(old[i].abs()));
                    if earlier.surf != quad.surf
                        || earlier.blend != quad.blend
                        || jump
                        || [0, 8, 16, 24]
                            .iter()
                            .any(|s| (earlier.color >> s & 255).abs_diff(quad.color >> s & 255) > FLASH)
                    {
                        return None;
                    }
                    // The phase of a ripple starts over now and then.
                    let wave = earlier
                        .wave
                        .zip(quad.wave)
                        .filter(|(a, b)| a != b && b[0] >= a[0])
                        .map(|w| w.1);
                    (by != [0.0; 4] || earlier.color != quad.color || wave.is_some()).then_some(
                        Change::Quad {
                            by,
                            color: quad.color,
                            wave,
                        },
                    )
                }),
                Layer::Text { glyphs, reveal, .. } => match (reveal, texts.next()) {
                    (
                        Some(r),
                        Some(Layer::Text {
                            glyphs: g,
                            reveal: Some(s),
                            ..
                        }),
                    ) if g == glyphs && s.at > r.at => Some(Change::Number(s.at)),
                    _ => None,
                },
                Layer::Fade(p, x) => match same() {
                    Some(Layer::Fade(q, y)) if p == q && x != y => Some(Change::Number(*y as i32)),
                    _ => None,
                },
                Layer::Rule(p, m, x) => match same() {
                    Some(Layer::Rule(q, n, y)) if p == q && m == n && x != y => {
                        Some(Change::Number(*y as i32))
                    }
                    _ => None,
                },
                Layer::Fill(p, x) => match same() {
                    Some(Layer::Fill(q, y)) if p == q && x != y => Some(Change::Number(*y as i32)),
                    _ => None,
                },
                Layer::ClosingBox(p, x) => match same() {
                    Some(Layer::ClosingBox(q, y)) if p == q && x != y => Some(Change::Size(*y)),
                    _ => None,
                },
                Layer::Ripple(x) => match same() {
                    Some(Layer::Ripple(y)) if x != y && y[0] >= x[0] => Some(Change::Ripple(*y)),
                    _ => None,
                },
                Layer::Box(..) | Layer::Dim(_) | Layer::Mosaic(..) => None,
            };
            changes.extend(change.map(|c| (i, c)));
        }
        (!changes.is_empty()).then(|| Tween {
            from: previous.clone(),
            changes,
        })
    }
}

impl Tween {
    /// The picture at `t`, 0 being the earlier and 1 the later one.
    pub fn at(&self, share: f32) -> Frame {
        let mut frame = (*self.from).clone();
        for (i, c) in &self.changes {
            match (&mut frame.layers[*i], c) {
                (Layer::Quad(quad), Change::Quad { by, color, wave }) => {
                    if *by != [0.0; 4] {
                        (quad.x, quad.y, quad.scale, quad.rot) = (
                            quad.x + by[0] * share,
                            quad.y + by[1] * share,
                            quad.scale + by[2] * share,
                            quad.rot + by[3] * share,
                        );
                        quad.fine = true;
                    }
                    quad.color = [24, 16, 8, 0].iter().fold(0, |o, s| {
                        o | (whole((quad.color >> s & 255) as i32, (color >> s & 255) as i32, share) as u32)
                            << s
                    });
                    if let (Some(a), Some(b)) = (&mut quad.wave, wave) {
                        *a = mix3(*a, *b, share)
                    }
                }
                (Layer::Text { reveal: Some(r), .. }, Change::Number(n)) => r.at = whole(r.at, *n, share),
                (Layer::Fade(_, x) | Layer::Rule(_, _, x) | Layer::Fill(_, x), Change::Number(n)) => {
                    *x = whole(*x as i32, *n, share) as u32
                }
                (Layer::ClosingBox(_, x), Change::Size(n)) => *x = mix(*x, *n, share),
                (Layer::Ripple(x), Change::Ripple(n)) => *x = mix3(*x, *n, share),
                _ => {}
            }
        }
        frame
    }
    /// The longest way that a picture goes, in pixels.
    pub fn longest(&self) -> (f32, i64) {
        self.changes
            .iter()
            .map(|(i, c)| match (c, &self.from.layers[*i]) {
                (Change::Quad { by, .. }, Layer::Quad(q)) => (by[0].hypot(by[1]), q.id),
                _ => (0.0, 0),
            })
            .fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        pgd::Image,
        render::{Shared, Surface},
    };
    fn pic() -> Shared<Surface> {
        Shared(Arc::new(Surface::new(Image {
            width: 8,
            height: 8,
            canvas: (8, 8),
            alpha: true,
            bgra: vec![200; 256],
            ..Default::default()
        })))
    }
    fn frame(s: &Shared<Surface>, id: i64, x: f32, color: u32) -> Arc<Frame> {
        Arc::new(Frame {
            layers: vec![Layer::Quad(Quad {
                id,
                fine: false,
                surf: s.clone(),
                rect: [0, 0, 8, 8],
                x,
                y: 5.0,
                scale: 1.0,
                rot: 0.0,
                color,
                blend: 0,
                wave: None,
            })],
        })
    }
    fn x(f: &Frame) -> (f32, bool, u32) {
        let Layer::Quad(q) = &f.layers[0] else { panic!() };
        (q.x, q.fine, q.color)
    }
    #[test]
    fn movements_go_on_evenly() {
        let (s, mut m) = (pic(), Motion::default());
        let t = m
            .between(&frame(&s, 1, 10.0, !0), &frame(&s, 1, 13.0, !0))
            .unwrap();
        assert_eq!((x(&t.at(0.5)), t.longest()), ((11.5, true, !0), (3.0, 1)));
        // What only fades stays at whole pixels.
        let t = m
            .between(&frame(&s, 1, 13.0, 0x00ff_ffff), &frame(&s, 1, 13.0, 0x32ff_ffff))
            .unwrap();
        assert_eq!(x(&t.at(0.5)), (13.0, false, 0x19ff_ffff));
        assert!(
            m.between(&frame(&s, 1, 13.0, !0), &frame(&s, 1, 13.0, !0))
                .is_none()
        );
    }
    #[test]
    fn jumps_stay_jumps() {
        let (s, mut m) = (pic(), Motion::default());
        assert!(
            m.between(&frame(&s, 1, 0.0, !0), &frame(&s, 1, 0.0, 0x20ff_ffff))
                .is_none()
        );
        // A loop: evenly to the right and back at once.
        assert!(
            m.between(&frame(&s, 1, 0.0, !0), &frame(&s, 1, 10.0, !0))
                .is_some()
        );
        assert!(
            m.between(&frame(&s, 1, 10.0, !0), &frame(&s, 1, 30.0, !0))
                .is_some()
        );
        assert!(
            m.between(&frame(&s, 1, 30.0, !0), &frame(&s, 1, 0.0, !0))
                .is_none()
        );
        // Something fast is a jump only once.
        let mut m = Motion::default();
        assert!(
            m.between(&frame(&s, 1, 0.0, !0), &frame(&s, 1, 100.0, !0))
                .is_none()
        );
        assert!(
            m.between(&frame(&s, 1, 100.0, !0), &frame(&s, 1, 190.0, !0))
                .is_some()
        );
        // Other pictures and those without a name do not move.
        assert!(
            Motion::default()
                .between(&frame(&s, 1, 0.0, !0), &frame(&pic(), 1, 2.0, !0))
                .is_none()
        );
        assert!(
            Motion::default()
                .between(&frame(&s, 0, 0.0, !0), &frame(&s, 0, 2.0, !0))
                .is_none()
        );
    }
}
