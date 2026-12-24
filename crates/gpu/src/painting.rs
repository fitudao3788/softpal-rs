//! Paints the picture of the game onto the canvas.
use super::*;

pub(super) type Inst = [[f32; 4]; 6];

/// 255 and more cover completely, as in the reference.
pub(super) fn strength(a: u32) -> f32 {
    ((a + (a >> 7)) as f32 / 256.0).min(1.0)
}

pub(super) fn quad(layer: &Quad) -> (Pipe, Inst) {
    let mode = if (2..=4).contains(&layer.blend) {
        layer.blend as u8
    } else {
        0
    };
    let c = layer.color;
    let color = [
        (c >> 16 & 255) as f32,
        (c >> 8 & 255) as f32,
        (c & 255) as f32,
        (c >> 24) as f32,
    ];
    let rect = layer.rect.map(|v| v as f32);
    let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
    if layer.straight() {
        let (x, y) = (layer.x.round(), layer.y.round());
        let solid = (c == !0 && layer.blend <= 1 && layer.surf.opaque) as u32 as f32;
        return (
            Pipe::Straight(mode),
            [
                [x, y, x + w, y + h],
                rect,
                [x, y, 0.0, 0.0],
                [0.0, 0.0, mode as f32, solid],
                color,
                [0.0; 4],
            ],
        );
    }
    let (sin, cos) = layer.rot.sin_cos();
    let (cx, cy) = (layer.x + w / 2.0, layer.y + h / 2.0);
    let (ex, ey) = (
        ((w / 2.0 * cos).abs() + (h / 2.0 * sin).abs()) * layer.scale,
        ((w / 2.0 * sin).abs() + (h / 2.0 * cos).abs()) * layer.scale,
    );
    let area = [
        (cx - ex).floor(),
        (cy - ey).floor(),
        (cx + ex).ceil(),
        (cy + ey).ceil(),
    ];
    let wave = layer.wave.map_or([0.0; 4], |v| [v[0], v[1], v[2], 1.0]);
    (
        Pipe::Turned(mode),
        [
            area,
            rect,
            [cx, cy, 1.0 / layer.scale, 0.0],
            [cos, sin, mode as f32, 0.0],
            color,
            wave,
        ],
    )
}

/// The pictures that a run of quads is painted with.
#[derive(PartialEq)]
enum Textures {
    None,
    Atlas,
    Held(usize),
    Pair(usize, usize),
}

/// The quads of a picture, and the runs of them that are painted alike.
#[derive(Default)]
struct Batches {
    quads: Vec<Inst>,
    runs: Vec<(Pipe, Textures, u32)>,
}

impl Batches {
    fn add(&mut self, pipe: Pipe, textures: Textures, quad: Inst) {
        self.quads.push(quad);
        match self.runs.last_mut() {
            Some(run) if run.0 == pipe && run.1 == textures && pipe != Pipe::Ripple => run.2 += 1,
            _ => self.runs.push((pipe, textures, 1)),
        }
    }
}

const UNUSED: [f32; 4] = [0.0; 4];

/// Red, green and blue as the shaders take them.
fn rgb(color: u32, alpha: f32) -> [f32; 4] {
    [
        (color >> 16 & 255) as f32,
        (color >> 8 & 255) as f32,
        (color & 255) as f32,
        alpha,
    ]
}

impl Gpu {
    pub(super) fn need(&mut self, pipe: Pipe) {
        self.pipes.extend(self.coming.try_iter());
        if !self.pipes.contains_key(&pipe) {
            let made = self.maker.scene(pipe);
            self.pipes.insert(pipe, made);
        }
    }

    /// Paints a picture. After an error the caller should go on with the processor.
    pub fn draw(&mut self, frame: &Frame) -> Result<(), String> {
        self.check()?;
        // A picture that was never shown still reads the buffers that are written below.
        self.flush();
        self.clock += 1;
        self.tidy();
        self.glyphs(frame)?;
        let batches = self.gather(frame)?;
        let enc = self.paint(batches)?;
        self.open = Some(enc);
        self.check()
    }

    fn gather(&mut self, frame: &Frame) -> Result<Batches, String> {
        let (w, h) = (width() as f32, height() as f32);
        let all = [0.0, 0.0, w, h];
        let mut batches = Batches::default();
        for layer in &frame.layers {
            match layer {
                Layer::Quad(q) => {
                    let (p, i) = quad(q);
                    batches.add(p, Textures::Held(self.surface(&q.surf)?), i)
                }
                Layer::Text {
                    glyphs,
                    alpha,
                    reveal,
                } => self.gather_text(&mut batches, glyphs, *alpha, reveal.as_ref())?,
                Layer::Box(r, c) => {
                    if r[2] > r[0] && r[3] > r[1] {
                        batches.add(
                            Pipe::Plain,
                            Textures::None,
                            [r.map(|v| v as f32), UNUSED, UNUSED, UNUSED, rgb(*c, 1.0), UNUSED],
                        )
                    }
                }
                Layer::Dim(n) => batches.add(
                    Pipe::Plain,
                    Textures::None,
                    [
                        all,
                        UNUSED,
                        UNUSED,
                        UNUSED,
                        [0.0, 0.0, 0.0, 1.0 - 0.5f32.powi(*n as i32)],
                        UNUSED,
                    ],
                ),
                Layer::Fill(c, t) => batches.add(
                    Pipe::Plain,
                    Textures::None,
                    [
                        all,
                        UNUSED,
                        UNUSED,
                        UNUSED,
                        rgb(*c, strength(256 - t.min(&256))),
                        UNUSED,
                    ],
                ),
                Layer::Ripple(p) => batches.add(
                    Pipe::Ripple,
                    Textures::None,
                    [all, UNUSED, [p[0], p[1], p[2], 0.0], UNUSED, UNUSED, UNUSED],
                ),
                Layer::Fade(from, a) => {
                    let k = self.pixels(from)?;
                    batches.add(
                        Pipe::Straight(0),
                        Textures::Held(k),
                        [
                            all,
                            all,
                            UNUSED,
                            [0.0, 0.0, 0.0, 1.0],
                            [255.0, 255.0, 255.0, strength(*a) * 255.0],
                            UNUSED,
                        ],
                    )
                }
                Layer::ClosingBox(from, size) => {
                    // Cut from the middle, drawn with the left margin as top margin.
                    let (sw, sh) = (width() as i32, height() as i32);
                    let box_w = (sw as f32 * size) as i32;
                    let box_h = box_w * sh / sw;
                    let (x, y) = ((sw - box_w) >> 1, (sh - box_h) >> 1);
                    let cut_h = box_h.min(sh - x);
                    let k = self.pixels(from)?;
                    let r = |v: [i32; 4]| v.map(|v| v as f32);
                    if box_w > 0 && cut_h > 0 {
                        batches.add(
                            Pipe::Straight(0),
                            Textures::Held(k),
                            [
                                r([x, x, x + box_w, x + cut_h]),
                                r([x, y, x + box_w, y + cut_h]),
                                r([x, x, 0, 0]),
                                [0.0, 0.0, 0.0, 1.0],
                                [255.0; 4],
                                UNUSED,
                            ],
                        )
                    }
                }
                Layer::Mosaic(from, n) => {
                    let k = self.pixels(from)?;
                    batches.add(
                        Pipe::Mosaic,
                        Textures::Held(k),
                        [
                            all,
                            UNUSED,
                            [(*n).max(1) as f32, 0.0, 0.0, 0.0],
                            UNUSED,
                            UNUSED,
                            UNUSED,
                        ],
                    )
                }
                Layer::Rule(from, mask, th) => {
                    let k = (self.pixels(from)?, self.surface(mask)?);
                    batches.add(
                        Pipe::Rule,
                        Textures::Pair(k.0, k.1),
                        [
                            all,
                            UNUSED,
                            [(*th).min(255) as f32, 0.0, 0.0, 0.0],
                            UNUSED,
                            UNUSED,
                            UNUSED,
                        ],
                    )
                }
            }
        }
        Ok(batches)
    }

    fn gather_text(
        &self,
        batches: &mut Batches,
        glyphs: &[Glyph],
        alpha: u32,
        reveal: Option<&Reveal>,
    ) -> Result<(), String> {
        let (b, c) = reveal.map_or((UNUSED, UNUSED), |r| {
            (
                [r.step as f32, 1.0, 0.0, 0.0],
                [r.x as f32, r.y as f32, r.width as f32, r.at as f32],
            )
        });
        for glyph in glyphs {
            let &(_, u, v) = self
                .atlas
                .map
                .get(&(Arc::as_ptr(&glyph.mask.0) as usize))
                .ok_or("文字がありません")?;
            let (x, y, u, v, gw, gh) = (
                glyph.x as f32,
                glyph.y as f32,
                u as f32,
                v as f32,
                glyph.mask.w as f32,
                glyph.mask.h as f32,
            );
            batches.add(
                Pipe::Glyph,
                Textures::Atlas,
                [
                    [x, y, x + gw, y + gh],
                    [u, v, u + gw, v + gh],
                    [x, y, 0.0, 0.0],
                    b,
                    rgb(glyph.color, alpha as f32),
                    c,
                ],
            );
        }
        Ok(())
    }

    fn paint(&mut self, batches: Batches) -> Result<CommandEncoder, String> {
        let Batches { quads, runs } = batches;
        for run in &runs {
            self.need(run.0)
        }
        let bytes: Vec<u8> = quads
            .iter()
            .flatten()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        if !bytes.is_empty() {
            self.instances(&bytes)?
        }
        let pairs: Vec<Option<BindGroup>> = runs
            .iter()
            .map(|r| {
                if let Textures::Pair(a, b) = r.1 {
                    Some(bind(
                        &self.device,
                        &self.layout,
                        &self.screen,
                        &self.held[&a].tex,
                        &self.held[&b].tex.create_view(&Default::default()),
                    ))
                } else {
                    None
                }
            })
            .collect();

        let mut enc = self.device.create_command_encoder(&Default::default());
        let (mut at, mut i, mut load) = (0, 0, LoadOp::Clear(Color::BLACK));
        // A ripple needs what was painted so far, so it begins a new pass.
        loop {
            if i > 0
                && let Some((Pipe::Ripple, ..)) = runs.get(i)
            {
                enc.copy_texture_to_texture(
                    self.canvas.as_image_copy(),
                    self.scratch.as_image_copy(),
                    self.canvas.size(),
                );
            }
            let mut pass = begin(&mut enc, &self.canvas_view, load);
            // Nothing at all is painted without them.
            if let Some(b) = &self.insts {
                pass.set_vertex_buffer(0, b.slice(..))
            }
            let first = i;
            while let Some((pipe, t, n)) = runs.get(i) {
                if *pipe == Pipe::Ripple && i > first {
                    break;
                }
                pass.set_pipeline(&self.pipes[pipe]);
                pass.set_bind_group(
                    0,
                    match t {
                        Textures::None => &self.scratch_bind,
                        Textures::Atlas => &self.atlas.bind,
                        Textures::Held(k) => &self.held[k].bind,
                        Textures::Pair(..) => pairs[i].as_ref().unwrap(),
                    },
                    &[],
                );
                pass.draw(0..4, at..at + n);
                (at, i) = (at + n, i + 1);
            }
            load = LoadOp::Load;
            if i >= runs.len() {
                break;
            }
        }
        Ok(enc)
    }

    /// Hands over what the picture is made of.
    pub(super) fn instances(&mut self, bytes: &[u8]) -> Result<(), String> {
        let size = bytes.len() as u64;
        let make = |usage, mapped_at_creation| {
            self.device.create_buffer(&BufferDescriptor {
                label: None,
                size: size.next_power_of_two().max(4096),
                usage: BufferUsages::VERTEX | usage,
                mapped_at_creation,
            })
        };
        if self.direct {
            // Buffers come back once the card has read them; those that became too small are dropped.
            let buffer = self
                .writable
                .1
                .try_iter()
                .find(|b| b.size() >= size)
                .unwrap_or_else(|| make(BufferUsages::MAP_WRITE, true));
            buffer
                .slice(..size)
                .get_mapped_range_mut()
                .map_err(|e| e.to_string())?
                .copy_from_slice(bytes);
            buffer.unmap();
            self.insts = Some(buffer);
        } else {
            if self.insts.as_ref().is_none_or(|b| b.size() < size) {
                self.insts = Some(make(BufferUsages::COPY_DST, false))
            }
            self.queue.write_buffer(self.insts.as_ref().unwrap(), 0, bytes);
        }
        Ok(())
    }

    /// After the commands were handed over: the buffer they read is wanted back.
    pub(super) fn recycle(&mut self) {
        if !self.direct {
            return;
        }
        let Some(b) = self.insts.take() else { return };
        let back = self.writable.0.clone();
        b.clone().slice(..).map_async(MapMode::Write, move |r| {
            if r.is_ok() {
                let _ = back.send(b);
            }
        });
    }

    pub(super) fn flush(&mut self) {
        if let Some(e) = self.open.take() {
            self.queue.submit([e.finish()]);
            self.recycle()
        }
    }
}
