//! Turns the triangles of the user interface into one small picture, the same for every painter.
use egui::{
    Color32, ColorImage, Pos2, TextureId,
    epaint::{ClippedPrimitive, Primitive, Vertex},
};
use softpal_gpu::Overlay;
use std::collections::HashMap;

/// `scale` is the number of pixels per point, `(w, h)` the size of the window.
pub fn paint(
    list: &[ClippedPrimitive],
    textures: &HashMap<TextureId, ColorImage>,
    scale: f32,
    (w, h): (u32, u32),
) -> Option<Overlay> {
    let meshes: Vec<_> = list
        .iter()
        .filter_map(|c| {
            let Primitive::Mesh(m) = &c.primitive else {
                return None;
            };
            let clip = (c.clip_rect * scale).round();
            let area = (m.calc_bounds() * scale).intersect(clip);
            let area = [
                area.min.x.floor().max(0.0),
                area.min.y.floor().max(0.0),
                area.max.x.ceil().min(w as f32),
                area.max.y.ceil().min(h as f32),
            ]
            .map(|v| v as i32);
            (area[0] < area[2] && area[1] < area[3]).then(|| (m, area, textures.get(&m.texture_id)))
        })
        .collect();
    let all = meshes
        .iter()
        .map(|m| m.1)
        .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])?;
    let (ow, oh) = ((all[2] - all[0]) as usize, (all[3] - all[1]) as usize);
    let mut pixels = vec![Color32::TRANSPARENT; ow * oh];
    for (m, area, tex) in meshes {
        let Some(tex) = tex else { continue };
        for t in m.indices.as_chunks::<3>().0 {
            triangle(t.map(|i| m.vertices[i as usize]), tex, scale, area, |x, y, c| {
                let d = &mut pixels[(y - all[1]) as usize * ow + (x - all[0]) as usize];
                *d = d.blend(c);
            });
        }
    }
    Some(Overlay {
        at: (all[0] as u32, all[1] as u32),
        size: (ow as u32, oh as u32),
        px: pixels.iter().flat_map(|c| c.to_array()).collect(),
    })
}

/// Calls `put` once for every pixel whose centre is inside. Neighbours never share a pixel.
fn triangle(
    mut v: [Vertex; 3],
    tex: &ColorImage,
    scale: f32,
    area: [i32; 4],
    mut put: impl FnMut(i32, i32, Color32),
) {
    let fix = |p: Pos2| {
        (
            (p.x * scale * 256.0).round() as i64,
            (p.y * scale * 256.0).round() as i64,
        )
    };
    let cross =
        |a: (i64, i64), b: (i64, i64), p: (i64, i64)| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
    let mut corners = v.map(|v| fix(v.pos));
    let mut size = cross(corners[0], corners[1], corners[2]);
    if size == 0 {
        return;
    }
    if size < 0 {
        v.swap(1, 2);
        corners.swap(1, 2);
        size = -size
    }
    let edges = [
        (corners[1], corners[2]),
        (corners[2], corners[0]),
        (corners[0], corners[1]),
    ];
    // Pixels right on an edge belong to the triangle below or to the right of it.
    let own = edges.map(|(a, b)| {
        if b.1 < a.1 || a.1 == b.1 && b.0 > a.0 {
            0
        } else {
            1
        }
    });
    let range = |f: fn(&(i64, i64)) -> i64, lo: i32, hi: i32| {
        let (a, b) = (
            corners.iter().map(f).min().unwrap(),
            corners.iter().map(f).max().unwrap(),
        );
        ((a >> 8) as i32).max(lo)..((b >> 8) as i32 + 1).min(hi)
    };
    let flat =
        v[0].color == v[1].color && v[1].color == v[2].color && v[0].uv == v[1].uv && v[1].uv == v[2].uv;
    let one = flat.then(|| tint(v[0].color.to_array().map(f32::from), sample(tex, v[0].uv)));
    for y in range(|p| p.1, area[1], area[3]) {
        for x in range(|p| p.0, area[0], area[2]) {
            let at = ((x as i64) * 256 + 128, (y as i64) * 256 + 128);
            let e: [i64; 3] = std::array::from_fn(|i| cross(edges[i].0, edges[i].1, at));
            if (0..3).any(|i| e[i] < own[i]) {
                continue;
            }
            let color = one.unwrap_or_else(|| {
                let k = e.map(|e| e as f32 / size as f32);
                let mix = |f: &dyn Fn(&Vertex) -> f32| (0..3).map(|i| f(&v[i]) * k[i]).sum::<f32>();
                tint(
                    std::array::from_fn(|i| mix(&|v| v.color.to_array()[i] as f32)),
                    sample(tex, Pos2::new(mix(&|v| v.uv.x), mix(&|v| v.uv.y))),
                )
            });
            if color != Color32::TRANSPARENT {
                put(x, y, color)
            }
        }
    }
}
fn tint(c: [f32; 4], t: [f32; 4]) -> Color32 {
    let v: [u8; 4] = std::array::from_fn(|i| (c[i] * t[i] / 255.0 + 0.5) as u8);
    Color32::from_rgba_premultiplied(v[0], v[1], v[2], v[3])
}
fn sample(t: &ColorImage, uv: Pos2) -> [f32; 4] {
    let [w, h] = t.resolution();
    let (x, y) = (uv.x * w as f32 - 0.5, uv.y * h as f32 - 0.5);
    let (fx, fy) = (x - x.floor(), y - y.floor());
    let at = |x: f32, y: f32| {
        t.pixels()[(y.max(0.0) as usize).min(h - 1) * w + (x.max(0.0) as usize).min(w - 1)].to_array()
    };
    let (x, y) = (x.floor(), y.floor());
    let c = [
        (at(x, y), (1.0 - fx) * (1.0 - fy)),
        (at(x + 1.0, y), fx * (1.0 - fy)),
        (at(x, y + 1.0), (1.0 - fx) * fy),
        (at(x + 1.0, y + 1.0), fx * fy),
    ];
    std::array::from_fn(|i| c.iter().map(|(p, k)| p[i] as f32 * k).sum())
}

/// Puts the picture on XRGB pixels of a window that is `w` wide.
pub fn blend(o: &Overlay, dst: &mut [u32], w: u32) {
    for (y, row) in o.px.chunks_exact(o.size.0 as usize * 4).enumerate() {
        let at = (o.at.1 as usize + y) * w as usize + o.at.0 as usize;
        let Some(d) = dst.get_mut(at..at + o.size.0 as usize) else {
            return;
        };
        for (d, s) in d.iter_mut().zip(row.as_chunks::<4>().0) {
            let k = 255 - s[3] as u32;
            let ch = |v: u8, shift: u32| (v as u32 + ((*d >> shift & 255) * k + 127) / 255).min(255) << shift;
            *d = ch(s[0], 16) | ch(s[1], 8) | ch(s[2], 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Rect, epaint::Mesh, pos2};
    #[test]
    fn neighbours_meet_without_gap_or_overlap() {
        // Half transparent, so that both a gap and an overlap would show.
        let c = Color32::from_rgba_premultiplied(100, 50, 0, 128);
        let mut m = Mesh::default();
        for i in 0..=8 {
            for y in [3.3, 41.7] {
                m.colored_vertex(pos2(2.6 + i as f32 * 5.37, y), c)
            }
        }
        for i in 0..8u32 {
            m.add_triangle(i * 2, i * 2 + 1, i * 2 + 2);
            m.add_triangle(i * 2 + 2, i * 2 + 1, i * 2 + 3)
        }
        let textures = HashMap::from([(TextureId::default(), ColorImage::filled([1, 1], Color32::WHITE))]);
        let list = [ClippedPrimitive {
            clip_rect: Rect::EVERYTHING,
            primitive: Primitive::Mesh(m),
        }];
        let o = paint(&list, &textures, 1.0, (100, 30)).unwrap();
        assert_eq!((o.at, o.size), ((2, 3), (44, 27)));
        let full =
            o.px.as_chunks::<4>()
                .0
                .iter()
                .filter(|p| **p == [100, 50, 0, 128])
                .count();
        assert!(
            o.px.as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [100, 50, 0, 128] || *p == [0; 4])
                && full == 43 * 27,
            "{full}"
        );
        let mut dst = vec![0x0000_00ff; 100 * 30];
        blend(&o, &mut dst, 100);
        assert_eq!((dst[0], dst[10 * 100 + 10]), (0xff, 100 << 16 | 50 << 8 | 127));
    }
}
