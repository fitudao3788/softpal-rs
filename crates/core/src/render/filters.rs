//! Filters for single pictures.
use super::*;

/// Tone curves sampled from the original look-up table (level, r, g, b).
pub(super) const SEPIA: [(u32, [u32; 3]); 9] = [
    (0, [12, 0, 0]),
    (32, [68, 39, 20]),
    (64, [112, 77, 47]),
    (96, [148, 113, 77]),
    (128, [177, 146, 109]),
    (160, [201, 176, 143]),
    (192, [221, 204, 180]),
    (224, [239, 230, 218]),
    (255, [255, 255, 255]),
];

pub(super) fn filter(mut image: Image, kind: u8) -> Image {
    match kind {
        1 | 2 => image
            .bgra
            .par_chunks_exact_mut(4)
            .with_min_len(4096)
            .for_each(|p| {
                let luma = (p[0] as u32 + p[1] as u32 * 6 + p[2] as u32 * 3) / 10;
                let c = if kind == 2 {
                    [luma; 3]
                } else {
                    let k = SEPIA.windows(2).position(|w| luma <= w[1].0).unwrap_or(7);
                    let ((l0, a), (l1, b)) = (SEPIA[k], SEPIA[k + 1]);
                    std::array::from_fn(|c| (a[c] * (l1 - luma) + b[c] * (luma - l0)) / (l1 - l0))
                };
                (p[0], p[1], p[2]) = (c[2] as u8, c[1] as u8, c[0] as u8);
            }),
        3 => soften(&mut image),
        4 => image
            .bgra
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .filter(|p| p[3] != 0)
            .for_each(|p| (0..3).for_each(|c| p[c] = !p[c])),
        5..=12 => {
            for _ in 0..2 {
                box_blur(&mut image, (kind - 4) as usize)
            }
        }
        _ => {}
    }
    image
}

/// Each pixel counts as much as its four neighbours together; the opacity stays.
pub(super) fn soften(i: &mut Image) {
    let (w, h, src) = (i.width as usize, i.height as usize, i.bgra.clone());
    i.bgra
        .par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let at = |x: usize, y: usize, c: usize| src[(y.min(h - 1) * w + x.min(w - 1)) * 4 + c] as u32;
                for (c, value) in p[..3].iter_mut().enumerate() {
                    *value = ((at(x, y, c) * 4
                        + at(x.saturating_sub(1), y, c)
                        + at(x + 1, y, c)
                        + at(x, y.saturating_sub(1), c)
                        + at(x, y + 1, c))
                        >> 3) as u8
                }
            }
        });
}

/// Separable box blur on premultiplied colour.
pub(super) fn box_blur(image: &mut Image, radius: usize) {
    let (w, h) = (image.width as usize, image.height as usize);
    let src: Vec<[u32; 4]> = image
        .bgra
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            let a = p[3] as u32;
            [p[0] as u32 * a, p[1] as u32 * a, p[2] as u32 * a, a]
        })
        .collect();
    let line = |get: &dyn Fn(usize) -> [u32; 4], n: usize, out: &mut dyn FnMut(usize, [u32; 4])| {
        let mut s = [0u32; 4];
        let at = |k: isize| get(k.clamp(0, n as isize - 1) as usize);
        for k in -(radius as isize)..=radius as isize {
            let v = at(k);
            (0..4).for_each(|c| s[c] += v[c])
        }
        for x in 0..n {
            out(x, s.map(|v| v / (2 * radius as u32 + 1)));
            let (a, b) = (
                at(x as isize + radius as isize + 1),
                at(x as isize - radius as isize),
            );
            (0..4).for_each(|c| s[c] = s[c] + a[c] - b[c]);
        }
    };
    let mut mid = vec![[0u32; 4]; w * h];
    mid.par_chunks_mut(w)
        .enumerate()
        .for_each(|(y, row)| line(&|x| src[y * w + x], w, &mut |x, v| row[x] = v));
    let cols: Vec<Vec<[u32; 4]>> = (0..w)
        .into_par_iter()
        .map(|x| {
            let mut c = vec![[0; 4]; h];
            line(&|y| mid[y * w + x], h, &mut |y, v| c[y] = v);
            c
        })
        .collect();
    image.bgra.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let v = cols[x][y];
            if v[3] > 0 {
                (0..3).for_each(|c| p[c] = (v[c] / v[3]).min(255) as u8)
            }
            p[3] = v[3] as u8;
        }
    });
}
