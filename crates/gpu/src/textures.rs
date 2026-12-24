//! Pictures and glyphs kept on the card.
use super::*;

pub(super) const ATLAS: u32 = 2048;

/// Pictures nobody used for this many frames make room when there are too many.
pub(super) const KEEP: u64 = 120;

pub(super) struct Held {
    pub(super) tex: Texture,
    pub(super) bind: BindGroup,
    pub(super) alive: Box<dyn Fn() -> bool + Send>,
    pub(super) used: u64,
    pub(super) size: (u32, u32),
}

/// Glyphs side by side in one texture.
pub(super) struct Atlas {
    pub(super) tex: Texture,
    pub(super) bind: BindGroup,
    pub(super) map: HashMap<usize, (Weak<Mask>, u32, u32)>,
    pub(super) x: u32,
    pub(super) y: u32,
    pub(super) row: u32,
}

pub(super) fn texture(
    device: &Device,
    width: u32,
    height: u32,
    format: TextureFormat,
    more: TextureUsages,
) -> Texture {
    device.create_texture(&TextureDescriptor {
        label: None,
        size: Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | more,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

pub(super) fn bind(
    device: &Device,
    layout: &BindGroupLayout,
    screen: &Buffer,
    texture: &Texture,
    second: &TextureView,
) -> BindGroup {
    device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: screen.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::TextureView(&texture.create_view(&Default::default())),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::TextureView(second),
            },
        ],
    })
}

impl Gpu {
    /// Makes a texture from BGRX pixels or finds the one made before.
    pub(super) fn hold<T: Send + Sync + 'static>(
        &mut self,
        what: &Shared<T>,
        (w, h): (u32, u32),
        pixels: &[u8],
    ) -> Result<usize, String> {
        let key = Arc::as_ptr(&what.0) as *const u8 as usize;
        if let Some(e) = self.held.get_mut(&key).filter(|known| (known.alive)()) {
            e.used = self.clock;
            return Ok(key);
        }
        if w.max(h) > self.device.limits().max_texture_dimension_2d
            || pixels.len() != (w * h * 4) as usize
            || pixels.is_empty()
        {
            return Err(format!("{w}x{h} の画像をGPUで扱えません"));
        }
        let weak = Arc::downgrade(&what.0);
        let alive = Box::new(move || weak.strong_count() > 0);
        let mut held = match self.spare.iter().position(|s| s.size == (w, h)) {
            Some(i) => self.spare.swap_remove(i),
            None => {
                let tex = texture(&self.device, w, h, CANVAS, TextureUsages::empty());
                Held {
                    bind: bind(&self.device, &self.layout, &self.screen, &tex, &self.white),
                    tex,
                    alive: Box::new(|| true),
                    used: 0,
                    size: (w, h),
                }
            }
        };
        (held.alive, held.used) = (alive, self.clock);
        self.upload(&held.tex, (0, 0), (w, h), 4, pixels);
        self.held.insert(key, held);
        Ok(key)
    }

    pub(super) fn pixels(&mut self, p: &Shared<Vec<u32>>) -> Result<usize, String> {
        let key = Arc::as_ptr(&p.0) as *const u8 as usize;
        let known = self.held.get(&key).is_some_and(|e| (e.alive)());
        let px: Vec<u8> = if known {
            vec![]
        } else {
            p.iter().flat_map(|v| v.to_le_bytes()).collect()
        };
        self.hold(p, (width(), height()), &px)
    }

    pub(super) fn surface(&mut self, s: &Shared<Surface>) -> Result<usize, String> {
        self.hold(s, (s.img.width, s.img.height), &s.img.bgra)
    }

    pub(super) fn upload(
        &self,
        tex: &Texture,
        (x, y): (u32, u32),
        (w, h): (u32, u32),
        bytes: u32,
        pixels: &[u8],
    ) {
        self.queue.write_texture(
            TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: Origin3d { x, y, z: 0 },
                aspect: TextureAspect::All,
            },
            pixels,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * bytes),
                rows_per_image: Some(h),
            },
            Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Forgets textures whose picture is gone. A few are kept because movies need a new one all the time.
    pub(super) fn tidy(&mut self) {
        let gone: Vec<usize> = self
            .held
            .iter()
            .filter(|(_, e)| !(e.alive)())
            .map(|(k, _)| *k)
            .collect();
        for k in gone {
            let e = self.held.remove(&k).unwrap();
            self.spare.push(e)
        }
        self.spare.truncate(4);
        let bytes: u64 = self
            .held
            .values()
            .map(|e| e.size.0 as u64 * e.size.1 as u64 * 4)
            .sum();
        if bytes > 256 << 20 {
            let c = self.clock;
            self.held.retain(|_, e| e.used + KEEP > c)
        }
    }

    /// Puts all glyphs of the picture into the atlas, which starts over once it is full.
    pub(super) fn glyphs(&mut self, frame: &Frame) -> Result<(), String> {
        for again in [false, true] {
            if again {
                let atlas = &mut self.atlas;
                atlas.map.clear();
                (atlas.x, atlas.y, atlas.row) = (0, 0, 0)
            }
            let all = frame
                .layers
                .iter()
                .filter_map(|l| {
                    if let Layer::Text { glyphs, .. } = l {
                        Some(glyphs)
                    } else {
                        None
                    }
                })
                .flatten();
            if all.into_iter().all(|g| self.glyph(&g.mask)) {
                return Ok(());
            }
        }
        Err("文字が多すぎます".into())
    }

    pub(super) fn glyph(&mut self, mask: &Shared<Mask>) -> bool {
        let key = Arc::as_ptr(&mask.0) as usize;
        if self.atlas.map.get(&key).is_some_and(|e| e.0.strong_count() > 0) {
            return true;
        }
        let (w, h) = (mask.w as u32, mask.h as u32);
        let atlas = &mut self.atlas;
        if atlas.x + w > ATLAS {
            (atlas.x, atlas.y, atlas.row) = (0, atlas.y + atlas.row, 0)
        }
        if w > ATLAS || atlas.y + h > ATLAS {
            return false;
        }
        let at = (atlas.x, atlas.y);
        (atlas.x, atlas.row) = (atlas.x + w, atlas.row.max(h));
        atlas.map.insert(key, (Arc::downgrade(&mask.0), at.0, at.1));
        self.upload(&self.atlas.tex, at, (w, h), 1, &mask.alpha);
        true
    }
}
