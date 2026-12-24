//! Shows the canvas in the window.
use super::*;

pub(super) struct Output {
    pub(super) surface: wgpu::Surface<'static>,
    pub(super) config: SurfaceConfiguration,
    pub(super) size: (u32, u32),
    pub(super) modes: Vec<PresentMode>,
}

impl Gpu {
    /// Connects to a window; on the thread that made it.
    pub fn attach(&mut self, window: SurfaceTarget<'static>, size: (u32, u32)) -> Result<(), String> {
        let surface = self.instance.create_surface(window).map_err(|e| e.to_string())?;
        if !self.adapter.is_surface_supported(&surface) {
            return Err(format!("{} はこのウィンドウに描画できません", self.name()));
        }
        let can = surface.get_capabilities(&self.adapter);
        let (formats, modes) = (can.formats, can.present_modes);
        let mut config = surface
            .get_default_config(&self.adapter, size.0.max(1), size.1.max(1))
            .ok_or("ウィンドウに描画できません")?;
        if let Some(f) = [TextureFormat::Bgra8Unorm, TextureFormat::Rgba8Unorm]
            .into_iter()
            .find(|f| formats.contains(f))
        {
            config.format = f
        }
        config.present_mode = PresentMode::Fifo;
        surface.configure(&self.device, &config);
        self.out = Some(Output {
            surface,
            config,
            size,
            modes,
        });
        self.check()
    }

    /// Whether the window can also be painted without waiting for the screen.
    pub fn hurries(&self) -> bool {
        self.out.as_ref().is_some_and(|o| {
            o.modes
                .iter()
                .any(|m| matches!(m, PresentMode::Immediate | PresentMode::Mailbox))
        })
    }

    /// Whether pictures wait for the screen, which keeps them whole. Without a choice they always do.
    pub fn synchronize(&mut self, on: bool) {
        let Some(o) = &mut self.out else { return };
        let mode = [PresentMode::Immediate, PresentMode::Mailbox]
            .into_iter()
            .find(|m| !on && o.modes.contains(m))
            .unwrap_or(PresentMode::Fifo);
        if std::mem::replace(&mut o.config.present_mode, mode) != mode {
            o.surface.configure(&self.device, &o.config)
        }
    }

    /// Every write costs a buffer of its own, so nothing is sent twice.
    pub(super) fn tell_screen(&mut self, i: usize, v: Vec<u8>) {
        if self.sent[i] != v {
            self.queue.write_buffer(&self.screens[i], 0, &v);
            self.sent[i] = v
        }
    }

    pub(super) fn fit(
        &mut self,
        (w, h): (u32, u32),
        place: Place,
        scaler: Scaler,
        sharp: f32,
        format: TextureFormat,
    ) -> bool {
        let srgb = format.remove_srgb_suffix() != format;
        let (x, y, pw, ph) = place;
        // It is made for enlarging; everything else stays plain.
        let fsr = scaler == Scaler::Fsr
            && pw > width()
            && ph > height()
            && pw.max(ph) <= self.device.limits().max_texture_dimension_2d;
        let uniform = |w: u32, h: u32, x: u32, y: u32, iw: u32, ih: u32| {
            floats(&[
                w as f32,
                h as f32,
                srgb as u32 as f32,
                sharp,
                iw as f32,
                ih as f32,
                x as f32,
                y as f32,
                pw as f32,
                ph as f32,
                0.0,
                0.0,
            ])
        };
        if fsr {
            if self
                .middle
                .as_ref()
                .is_none_or(|m| (m.0.width(), m.0.height()) != (pw, ph))
            {
                let t = texture(&self.device, pw, ph, CANVAS, TextureUsages::RENDER_ATTACHMENT);
                self.middle = Some((
                    t.clone(),
                    bind(&self.device, &self.layout, &self.screens[1], &t, &self.white),
                ));
            }
            self.tell_screen(0, uniform(pw, ph, 0, 0, width(), height()));
        } else {
            self.middle = None;
            self.tell_screen(0, uniform(w, h, x, y, width(), height()));
        }
        self.tell_screen(1, uniform(w, h, x, y, pw, ph));
        for i in if fsr { 1..3 } else { 0..1 } {
            if self.scale[i].is_none() {
                self.scale[i] = Some(self.maker.scale(i, format))
            }
        }
        fsr
    }

    pub(super) fn enlarge(&self, enc: &mut CommandEncoder, to: &TextureView, fsr: bool) {
        let mut one = |view: &TextureView, p: usize, b: &BindGroup| {
            let mut r = begin(enc, view, LoadOp::Clear(Color::BLACK));
            r.set_pipeline(self.scale[p].as_ref().unwrap());
            r.set_bind_group(0, b, &[]);
            r.draw(0..4, 0..1)
        };
        match &self.middle {
            Some((t, b)) if fsr => {
                one(&t.create_view(&Default::default()), 1, &self.canvas_bind);
                one(to, 2, b)
            }
            _ => one(to, 0, &self.canvas_bind),
        }
    }

    pub(super) fn cover(
        &mut self,
        enc: &mut CommandEncoder,
        to: &TextureView,
        overlay: &Shared<Overlay>,
        (w, h): (u32, u32),
        format: TextureFormat,
    ) -> Result<(), String> {
        // Nothing else does this while the game stands still.
        self.tidy();
        let key = self.hold(overlay, overlay.size, &overlay.px)?;
        let srgb = format.remove_srgb_suffix() != format;
        let values = [
            w as f32,
            h as f32,
            srgb as u32 as f32,
            0.0,
            overlay.size.0 as f32,
            overlay.size.1 as f32,
            overlay.at.0 as f32,
            overlay.at.1 as f32,
            overlay.size.0 as f32,
            overlay.size.1 as f32,
            0.0,
            0.0,
        ];
        self.tell_screen(2, floats(&values));
        if self.scale[3].is_none() {
            self.scale[3] = Some(self.maker.scale(3, format))
        }
        let bound = bind(
            &self.device,
            &self.layout,
            &self.screens[2],
            &self.held[&key].tex,
            &self.white,
        );
        let mut r = begin(enc, to, LoadOp::Load);
        r.set_pipeline(self.scale[3].as_ref().unwrap());
        r.set_bind_group(0, &bound, &[]);
        r.draw(0..4, 0..1);
        Ok(())
    }

    /// Shows the painted picture, with `top` over it. `sharp` is 0..=1. False means that the window was not ready.
    pub fn present(
        &mut self,
        size: (u32, u32),
        place: Place,
        scaler: Scaler,
        sharp: f32,
        top: Option<&Shared<Overlay>>,
    ) -> Result<bool, String> {
        self.check()?;
        if size.0 == 0 || size.1 == 0 {
            return Ok(true);
        }
        let Some(o) = &mut self.out else {
            return Err("ウィンドウがありません".into());
        };
        if o.size != size {
            (o.size, o.config.width, o.config.height) = (size, size.0, size.1);
            o.surface.configure(&self.device, &o.config);
        }
        let mut got = o.surface.get_current_texture();
        if matches!(got, CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Lost) {
            o.surface.configure(&self.device, &o.config);
            got = o.surface.get_current_texture();
        }
        let target = match got {
            CurrentSurfaceTexture::Success(t) | CurrentSurfaceTexture::Suboptimal(t) => t,
            CurrentSurfaceTexture::Timeout
            | CurrentSurfaceTexture::Occluded
            | CurrentSurfaceTexture::Outdated => return self.check().map(|_| false),
            CurrentSurfaceTexture::Lost | CurrentSurfaceTexture::Validation => {
                return Err("ウィンドウに描画できなくなりました".into());
            }
        };
        let format = o.config.format;
        // A new overlay may take over a texture that the painted picture still needs: uploads come before all commands not handed over yet.
        if top.is_some_and(|o| {
            !self
                .held
                .get(&(Arc::as_ptr(&o.0) as *const u8 as usize))
                .is_some_and(|e| (e.alive)())
        }) {
            self.flush()
        }
        let fsr = self.fit(size, place, scaler, sharp, format);
        let mut enc = self
            .open
            .take()
            .unwrap_or_else(|| self.device.create_command_encoder(&Default::default()));
        let view = target.texture.create_view(&Default::default());
        self.enlarge(&mut enc, &view, fsr);
        if let Some(o) = top {
            self.cover(&mut enc, &view, o, size, format)?
        }
        self.queue.submit([enc.finish()]);
        self.recycle();
        self.queue.present(target);
        self.check().map(|_| true)
    }
}
