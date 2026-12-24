//! The graphics card has to paint what the processor paints. Skipped where there is no card.
use softpal_core::{
    pgd::Image,
    render::{Frame, Layer, Pixels, Quad, Shared, Surface},
    scene::{height, width},
};
use softpal_gpu::{Gpu, Scaler};
use std::sync::Arc;

fn picture(w: u32, h: u32, alpha: bool, seed: u32) -> Shared<Surface> {
    let bgra = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            let v = (x * 255 / w) as u8;
            [
                v ^ seed as u8,
                (y * 255 / h) as u8,
                (x + y + seed) as u8,
                if alpha {
                    ((x * 7 + y * 3) % 300).min(255) as u8
                } else {
                    255
                },
            ]
        })
        .collect();
    Shared(Arc::new(Surface::new(Image {
        width: w,
        height: h,
        canvas: (w, h),
        alpha,
        bgra,
        ..Default::default()
    })))
}
fn quad(s: &Shared<Surface>, x: f32, y: f32) -> Quad {
    Quad {
        id: 0,
        fine: false,
        rect: [0, 0, s.img.width as i32, s.img.height as i32],
        surf: s.clone(),
        x,
        y,
        scale: 1.0,
        rot: 0.0,
        color: !0,
        blend: 0,
        wave: None,
    }
}
fn off(gpu: &mut Gpu, name: &str, layers: Vec<Layer>) {
    let f = Frame { layers };
    gpu.draw(&f).unwrap();
    let (a, b) = (gpu.read(None).unwrap(), f.pixels());
    let d: Vec<u32> = a
        .iter()
        .zip(b.iter())
        .map(|(a, b)| {
            (0..3)
                .map(|i| (a >> (8 * i) & 255).abs_diff(b >> (8 * i) & 255))
                .max()
                .unwrap()
        })
        .collect();
    let many = d.iter().filter(|d| **d > 2).count();
    println!(
        "{name}: up to {}, {many} pixels off by more than 2",
        d.iter().max().unwrap()
    );
    // Where a position falls right between two pixels both choices are fine.
    assert!(
        many < d.len() / 500,
        "{name}: {many} pixels differ, up to {}",
        d.iter().max().unwrap()
    );
}

#[test]
fn paints_like_the_processor() {
    let Ok(mut gpu) = Gpu::new(None, 0) else { return };
    let (back, front, mask) = (
        picture(width(), height(), false, 0),
        picture(300, 200, true, 90),
        picture(width(), height(), false, 17),
    );
    let base = Layer::Quad(quad(&back, 0.0, 0.0));
    let old: Pixels = Frame {
        layers: vec![
            Layer::Quad(quad(&mask, 0.0, 0.0)),
            Layer::Quad(quad(&front, 500.0, 300.0)),
        ],
    }
    .pixels();
    for blend in [0, 1, 2, 3, 4] {
        for (n, color) in [("opaque", !0), ("tinted", 0x90ff_8040)] {
            let q = Quad {
                blend,
                color,
                ..quad(&front, 100.0, 50.0)
            };
            off(
                &mut gpu,
                &format!("{n} {blend}"),
                vec![
                    base.clone(),
                    Layer::Quad(q.clone()),
                    Layer::Quad(Quad {
                        x: -30.0,
                        y: 650.0,
                        ..q.clone()
                    }),
                ],
            );
            off(
                &mut gpu,
                &format!("turned {n} {blend}"),
                vec![
                    base.clone(),
                    Layer::Quad(Quad {
                        scale: 1.7,
                        rot: 0.6,
                        ..q.clone()
                    }),
                    Layer::Quad(Quad {
                        x: 800.0,
                        scale: 0.4,
                        ..q
                    }),
                ],
            );
        }
    }
    off(
        &mut gpu,
        "fine",
        vec![
            base.clone(),
            Layer::Quad(Quad {
                fine: true,
                ..quad(&front, 100.3, 50.7)
            }),
            Layer::Quad(Quad {
                fine: true,
                blend: 2,
                color: 0x90ff_80ff,
                ..quad(&front, -30.4, 600.2)
            }),
        ],
    );
    off(
        &mut gpu,
        "part",
        vec![
            base.clone(),
            Layer::Quad(Quad {
                rect: [40, 30, 200, 150],
                ..quad(&front, 640.4, 100.6)
            }),
        ],
    );
    off(
        &mut gpu,
        "wave",
        vec![
            base.clone(),
            Layer::Quad(Quad {
                wave: Some([0.3, 0.2, 0.1]),
                ..quad(&front, 400.0, 300.0)
            }),
        ],
    );
    off(
        &mut gpu,
        "ripple",
        vec![
            base.clone(),
            Layer::Ripple([0.4, 0.15, 0.25]),
            Layer::Quad(quad(&front, 10.0, 10.0)),
            Layer::Ripple([0.1, 0.3, 0.0]),
        ],
    );
    off(
        &mut gpu,
        "box, dim, fill",
        vec![
            base.clone(),
            Layer::Box([-5, 20, 400, 90], 0x20_80f0),
            Layer::Dim(1),
            Layer::Fill(0xff_c020, 100),
            Layer::Dim(2),
        ],
    );
    for v in [1, 60, 128, 200, 255] {
        off(
            &mut gpu,
            &format!("fade {v}"),
            vec![base.clone(), Layer::Fade(old.clone(), v)],
        );
        off(
            &mut gpu,
            &format!("rule {v}"),
            vec![base.clone(), Layer::Rule(old.clone(), mask.clone(), v)],
        );
        off(
            &mut gpu,
            &format!("closing box {v}"),
            vec![base.clone(), Layer::ClosingBox(old.clone(), v as f32 / 255.0)],
        );
        off(
            &mut gpu,
            &format!("mosaic {v}"),
            vec![base.clone(), Layer::Mosaic(old.clone(), v / 2 + 1)],
        );
    }
}

#[test]
fn enlarging_keeps_flat_colours_and_the_place() {
    let Ok(mut gpu) = Gpu::new(None, 0) else { return };
    let (w, h) = (width(), height());
    gpu.draw(&Frame {
        layers: vec![
            Layer::Box([0, 0, w as i32, h as i32], 0x12_3456),
            Layer::Box([w as i32 / 2, 0, w as i32, h as i32], 0xf0_e0d0),
        ],
    })
    .unwrap();
    for s in [Scaler::Bilinear, Scaler::Fsr] {
        for (tw, th) in [(w, h), (w * 2, h * 2), (w * 3 / 2, h * 3 / 2), (w / 2, h / 2)] {
            let p = gpu.read(Some((tw, th, s, 0.8))).unwrap();
            for (x, want) in [
                (0, 0x12_3456),
                (tw / 4, 0x12_3456),
                (tw * 3 / 4, 0xf0_e0d0),
                (tw - 1, 0xf0_e0d0),
            ] {
                let got = p[(th / 2 * tw + x) as usize];
                assert!(
                    (0..3).all(|i| (got >> (8 * i) & 255u32).abs_diff(want >> (8 * i) & 255) <= 1),
                    "{s:?} {tw}x{th} at {x}: {got:06x}"
                );
            }
        }
    }
}

/// Pictures without anything in them, and some that are replaced before anybody looks.
#[test]
fn empty_pictures_and_skipped_ones() {
    let Ok(mut gpu) = Gpu::new(None, 0) else { return };
    let all = |c| Frame {
        layers: vec![Layer::Box([0, 0, width() as i32, height() as i32], c)],
    };
    for c in [0x10_2030, 0x40_5060, 0x70_8090] {
        off(&mut gpu, "full", all(c).layers);
        off(&mut gpu, "empty", vec![]);
        off(&mut gpu, "empty again", vec![]);
        for _ in 0..5 {
            gpu.draw(&all(0xff_ffff)).unwrap()
        }
        off(&mut gpu, "after skipped ones", all(c).layers);
    }
}
