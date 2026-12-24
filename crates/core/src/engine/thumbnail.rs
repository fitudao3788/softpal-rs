//! Small pictures of the screen for the saves.
use super::*;

impl Engine {
    // ---- saves ----------------------------------------------------------------------------
    pub(super) fn thumbnail(&self) -> Vec<u8> {
        let file = self
            .state
            .thumb_file
            .as_ref()
            .and_then(|n| self.assets.find(n, &["PGD", "TGA", "BMP"]))
            .and_then(|(_, d)| crate::pgd::decode_any(d, &|b| self.assets.get(b)).ok())
            .filter(|i| i.width > 0 && i.height > 0);
        if let Some(image) = file {
            let px: Vec<u32> = image
                .bgra
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0]))
                .collect();
            return self.shrink(&px, image.width as usize, image.height as usize);
        }
        self.shrink(&self.last_pixels(), width() as usize, height() as usize)
    }

    /// Box filter to the size of the thumbnails.
    pub(super) fn shrink(&self, pixels: &[u32], from_w: usize, from_h: usize) -> Vec<u8> {
        let (w, h) = (self.state.thumb.0 as usize, self.state.thumb.1 as usize);
        let mut bytes = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let x0 = (x * from_w / w).min(from_w - 1);
                let x1 = ((x + 1) * from_w / w).max(x0 + 1);
                let y0 = (y * from_h / h).min(from_h - 1);
                let y1 = ((y + 1) * from_h / h).max(y0 + 1);
                let (mut s, mut n) = ([0u32; 3], 0);
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        let p = pixels[sy * from_w + sx];
                        for (c, s) in s.iter_mut().enumerate() {
                            *s += p >> (8 * c) & 255
                        }
                        n += 1;
                    }
                }
                bytes.extend([
                    (s[0] / n.max(1)) as u8,
                    (s[1] / n.max(1)) as u8,
                    (s[2] / n.max(1)) as u8,
                    255,
                ]);
            }
        }
        if self.state.mosaic != 0 || self.system.config[1] != 0 {
            mosaic(&mut bytes, w, h, 6)
        }
        bytes
    }

    /// Creates or extends a sprite with a small text label, as used by the save list.
    pub(super) fn label(&mut self, i: i32, text: Vec<u8>, x: i32, y: i32, (w, h): (u32, u32)) {
        if !(0..128).contains(&i) {
            return;
        }
        let ((size, color, edge), font) = (self.state.save_font, self.state.save_type);
        let src = Source::Text {
            text,
            size: size.clamp(6, 100) as u32,
            color,
            edge,
            effect: self.state.save_effect,
            font,
            width: w,
            height: h,
        };
        self.stamp(i, src, x, y, w, h);
    }

    pub(super) fn stamp(&mut self, i: i32, src: Source, x: i32, y: i32, w: u32, h: u32) {
        if let Some(sprite) = self.state.sprites.get_mut(&i) {
            let base = std::mem::replace(&mut sprite.src, Source::Solid(1, 1, 0));
            sprite.src = push_op(
                base,
                Op {
                    kind: OpKind::Copy,
                    src,
                    dx: x,
                    dy: y,
                    w: w as i32,
                    h: h as i32,
                    sx: 0,
                    sy: 0,
                },
            );
        } else {
            let mut s = Sprite::new(src, 0, SPRITE_Z + self.state.priority - i);
            (s.x, s.y) = (x, y);
            self.state.sprites.insert(i, s);
            self.state.queue.push((i, true));
        }
    }
}
