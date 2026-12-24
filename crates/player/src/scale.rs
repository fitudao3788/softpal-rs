//! Letterboxed bilinear scaling from the game's screen to the window.
use rayon::prelude::*;
use softpal_core::scene::{height, width};

fn canvas() -> (usize, usize) {
    (width() as usize, height() as usize)
}

/// Picture rectangle inside a window: x, y, w, h.
pub fn fit(w: u32, h: u32) -> (u32, u32, u32, u32) {
    let ((sw, sh), w, h) = (canvas(), w.max(1) as u64, h.max(1) as u64);
    let (pw, ph) = if w * sh as u64 <= h * sw as u64 {
        (w, (w * sh as u64 / sw as u64).max(1))
    } else {
        ((h * sw as u64 / sh as u64).max(1), h)
    };
    (((w - pw) / 2) as u32, ((h - ph) / 2) as u32, pw as u32, ph as u32)
}
/// The size with the proportions of the canvas, keeping the width or else the height.
pub fn proportional((w, h): (u32, u32), by_height: bool) -> (u32, u32) {
    let (sw, sh) = (width(), height());
    if by_height {
        ((h * sw / sh).max(1), h)
    } else {
        (w, (w * sh / sw).max(1))
    }
}
/// Window position to canvas position; may lie outside of the canvas.
pub fn to_canvas(x: f64, y: f64, w: u32, h: u32) -> (i32, i32) {
    let ((sw, sh), (ox, oy, pw, ph)) = (canvas(), fit(w, h));
    (
        ((x - ox as f64) * sw as f64 / pw as f64).floor() as i32,
        ((y - oy as f64) * sh as f64 / ph as f64).floor() as i32,
    )
}
/// Blend of two XRGB pixels, `t` in 0..=256.
#[inline(always)]
fn mix(a: u32, b: u32, t: u32) -> u32 {
    let s = 256 - t;
    let rb = ((a & 0xff00ff) * s + (b & 0xff00ff) * t) >> 8 & 0xff00ff;
    let g = ((a & 0xff00) * s + (b & 0xff00) * t) >> 8 & 0xff00;
    rb | g
}
/// Source index, next index and weight for every destination column or row.
fn axis(n: u32, src: usize) -> Vec<(u32, u32, u32)> {
    (0..n as usize)
        .map(|i| {
            let p = (((i as f64 + 0.5) * src as f64 / n as f64 - 0.5).clamp(0.0, (src - 1) as f64) * 256.0)
                as usize;
            (
                (p >> 8) as u32,
                ((p >> 8) + 1).min(src - 1) as u32,
                (p & 255) as u32,
            )
        })
        .collect()
}
pub fn blit(src: &[u32], dst: &mut [u32], w: u32, h: u32) {
    let ((sw, sh), (ox, oy, pw, ph)) = (canvas(), fit(w, h));
    if (pw as usize, ph as usize) == (sw, sh) {
        dst.par_chunks_exact_mut(w as usize)
            .enumerate()
            .for_each(|(y, d)| {
                d.fill(0);
                if let Some(y) = y.checked_sub(oy as usize)
                    && y < sh
                {
                    d[ox as usize..ox as usize + sw].copy_from_slice(&src[y * sw..(y + 1) * sw])
                }
            });
        return;
    }
    let (ax, ay) = (axis(pw, sw), axis(ph, sh));
    dst.par_chunks_exact_mut(w as usize)
        .enumerate()
        .for_each(|(y, dest)| {
            dest.fill(0);
            let Some(&(y0, y1, ty)) = y.checked_sub(oy as usize).and_then(|y| ay.get(y)) else {
                return;
            };
            let (r0, r1) = (&src[y0 as usize * sw..][..sw], &src[y1 as usize * sw..][..sw]);
            let mut row = vec![0u32; sw];
            for ((o, a), b) in row.iter_mut().zip(r0).zip(r1) {
                *o = mix(*a, *b, ty)
            }
            for (o, &(x0, x1, tx)) in dest[ox as usize..].iter_mut().zip(&ax) {
                *o = mix(row[x0 as usize], row[x1 as usize], tx)
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn letterbox_and_mouse() {
        assert_eq!(fit(1280, 720), (0, 0, 1280, 720));
        assert_eq!(fit(1000, 1000), (0, 219, 1000, 562));
        assert_eq!(fit(4000, 720), (1360, 0, 1280, 720));
        assert_eq!(to_canvas(1360.0, 10.0, 4000, 720), (0, 10));
        assert_eq!(to_canvas(1919.0, 1079.0, 1920, 1080), (1279, 719));
        fit(0, 0);
        assert_eq!(
            (proportional((1000, 900), false), proportional((1000, 900), true)),
            ((1000, 562), (1600, 900))
        );
    }
    #[test]
    fn flat_color_survives_any_size() {
        let (sw, sh) = canvas();
        let src = vec![0x0012_3456; sw * sh];
        for (w, h) in [
            (1280u32, 720u32),
            (640, 360),
            (1920, 1080),
            (333, 777),
            (1, 1),
            (1500, 720),
        ] {
            let mut d = vec![1; (w * h) as usize];
            blit(&src, &mut d, w, h);
            let (x, y, pw, ph) = fit(w, h);
            for j in 0..h {
                for i in 0..w {
                    let inside = i >= x && i < x + pw && j >= y && j < y + ph;
                    assert_eq!(
                        d[(j * w + i) as usize],
                        if inside { 0x0012_3456 } else { 0 },
                        "{w}x{h} at {i},{j}"
                    );
                }
            }
        }
    }
}
