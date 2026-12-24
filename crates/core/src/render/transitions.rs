//! Changes from one screen to the next, and effects of the whole screen.
use super::*;

/// Lays `from` over the frame with opacity `a` (0..=255).
pub(super) fn crossfade(from: &[u32], to: &mut [u32], alpha: u32) {
    // 255 has to cover completely.
    let a = alpha + (alpha >> 7);
    to.par_iter_mut()
        .zip(from)
        .with_min_len(16384)
        .for_each(|(d, &s)| {
            let rb = ((s & 0xff00ff) * a + (*d & 0xff00ff) * (256 - a)) >> 8 & 0xff00ff;
            let g = ((s & 0xff00) * a + (*d & 0xff00) * (256 - a)) >> 8 & 0xff00;
            *d = rb | g;
        });
}

/// The old picture remains in a box that shrinks to `size` (1.0 = everything). The box is cut from the middle
/// but drawn with its left margin as top margin too, like the original does.
pub(super) fn closing_box(from: &[u32], to: &mut [u32], size: f32) {
    let (sw, sh) = (width() as i32, height() as i32);
    let w = (sw as f32 * size) as i32;
    let h = w * sh / sw;
    let (x, y) = ((sw - w) >> 1, (sh - h) >> 1);
    for j in 0..h.min(sh - x) {
        let (s, d) = (((y + j) * sw + x) as usize, ((x + j) * sw + x) as usize);
        to[d..d + w as usize].copy_from_slice(&from[s..s + w as usize]);
    }
}

/// Shows `from` in blocks of `n` pixels, sampled without smoothing.
pub(super) fn mosaic(from: &[u32], to: &mut [u32], n: u32) {
    let (w, h, n) = (width() as usize, height() as usize, n.max(1) as usize);
    // The original shrinks the picture and enlarges it again in layers of 1/128 pixel.
    let at = |i: usize, len: usize| {
        let small = (len / n).max(1);
        ((i * (128 * small / len).max(1)) >> 7).min(small - 1) * n
    };
    let xs: Vec<usize> = (0..w).map(|x| at(x, w)).collect();
    to.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let src = &from[at(y, h) * w..][..w];
        for (d, &x) in row.iter_mut().zip(&xs) {
            *d = src[x]
        }
    });
}

/// One pass of the soft filter over a frame.
pub fn soften_frame(pixels: &mut [u32]) {
    let mut image = Image {
        width: width(),
        height: height(),
        bgra: pixels.iter().flat_map(|p| p.to_le_bytes()).collect(),
        ..Default::default()
    };
    soften(&mut image);
    for (d, s) in pixels.iter_mut().zip(image.bgra.as_chunks::<4>().0) {
        *d = u32::from_le_bytes(*s)
    }
}

/// Lets the whole frame ripple.
pub(super) fn ripple(out: &mut [u32], [t, x, y]: [f32; 3]) {
    let (w, h) = (width() as usize, height() as usize);
    let (src, dx, dy) = (
        out.to_vec(),
        crate::scene::ripple(h, t, x),
        crate::scene::ripple(w, t, y),
    );
    out.par_chunks_mut(w).enumerate().for_each(|(j, row)| {
        let sx = (dx[j] * w as f32).round() as i32;
        for (i, d) in row.iter_mut().enumerate() {
            let u = (i as i32 + sx).clamp(0, w as i32 - 1) as usize;
            let v = (j as i32 + (dy[i] * h as f32).round() as i32).clamp(0, h as i32 - 1) as usize;
            *d = src[v * w + u];
        }
    });
}

/// Rule transition: `mask` pixels below the falling threshold `th` still show the old frame.
pub(super) fn rule(from: &[u32], to: &mut [u32], mask: &Surface, threshold: u32) {
    let (mw, mh) = (mask.img.width as usize, mask.img.height as usize);
    if mw == 0 || mh == 0 {
        return;
    }
    let th = threshold.min(255) as i32;
    let (w, h) = (width() as usize, height() as usize);
    to.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let sy = y * mh / h;
        for (x, d) in row.iter_mut().enumerate() {
            let m = mask.img.bgra[(sy * mw + x * mw / w) * 4] as i32;
            let a = if m < th {
                255
            } else {
                ((th + 31).min(255) - m).clamp(0, 31) * 8
            };
            let s = from[y * w + x].to_le_bytes();
            blend(d, [s[0], s[1], s[2], a as u8], [255; 4], 0);
        }
    });
}
