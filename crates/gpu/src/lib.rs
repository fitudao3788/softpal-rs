//! Paints pictures with a graphics card and brings them to the window.
use softpal_core::{
    render::{Frame, Layer, Mask, Quad, Shared, Surface},
    scene::{height, width},
};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, Weak,
        mpsc::{Receiver, Sender, channel},
    },
};
use wgpu::*;

/// How a picture is brought to the size of the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scaler {
    #[default]
    Bilinear,
    /// AMD FidelityFX Super Resolution 1.0
    Fsr,
}
/// A picture on top of everything, in pixels of the window: red, green, blue, opacity, already multiplied with it.
pub struct Overlay {
    pub at: (u32, u32),
    pub size: (u32, u32),
    pub px: Vec<u8>,
}
/// Where the picture goes in the window: x, y, width, height.
pub type Place = (u32, u32, u32, u32);

const CANVAS: TextureFormat = TextureFormat::Rgba8Unorm;
const ATLAS: u32 = 2048;
/// Pictures nobody used for this many frames make room when there are too many.
const KEEP: u64 = 120;

type Inst = [[f32; 4]; 6];
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Pipe {
    Straight(u8),
    Turned(u8),
    Glyph,
    Plain,
    Ripple,
    Mosaic,
    Rule,
}

struct Held {
    tex: Texture,
    bind: BindGroup,
    alive: Box<dyn Fn() -> bool + Send>,
    used: u64,
    size: (u32, u32),
}
/// Glyphs side by side in one texture.
struct Atlas {
    tex: Texture,
    bind: BindGroup,
    map: HashMap<usize, (Weak<Mask>, u32, u32)>,
    x: u32,
    y: u32,
    row: u32,
}

struct Output {
    surface: wgpu::Surface<'static>,
    config: SurfaceConfiguration,
    size: (u32, u32),
    modes: Vec<PresentMode>,
}

pub struct Gpu {
    pub info: AdapterInfo,
    /// Names of all usable cards; the first one is used unless told otherwise.
    pub cards: Vec<String>,
    instance: Instance,
    adapter: Adapter,
    device: Device,
    queue: Queue,
    layout: BindGroupLayout,
    /// What has not been needed yet is made in the background.
    pipes: HashMap<Pipe, RenderPipeline>,
    coming: Receiver<(Pipe, RenderPipeline)>,
    maker: Maker,
    scale: [Option<RenderPipeline>; 4],
    screen: Buffer,
    screens: [Buffer; 3],
    /// What the picture is made of that was not handed over yet, and buffers that can be written again.
    insts: Option<Buffer>,
    writable: (Sender<Buffer>, Receiver<Buffer>),
    /// The card reads what the program writes, without a copy in between.
    direct: bool,
    white: TextureView,
    canvas: Texture,
    canvas_view: TextureView,
    scratch: Texture,
    scratch_bind: BindGroup,
    /// The enlarged picture before it is sharpened.
    middle: Option<(Texture, BindGroup)>,
    held: HashMap<usize, Held>,
    spare: Vec<Held>,
    atlas: Atlas,
    clock: u64,
    out: Option<Output>,
    /// The commands of the painted picture, not handed to the card yet: with those that show it they cost only one submission.
    open: Option<CommandEncoder>,
    /// What `screens` hold.
    sent: [Vec<u8>; 3],
    /// For enlarging the canvas.
    canvas_bind: BindGroup,
    trouble: Arc<Mutex<Option<String>>>,
}

/// The interfaces to try, one after the other: each costs time at the start. On Windows the first one lists the card of
/// the main screen first, which is the frugal one in most notebooks.
const BACKENDS: [Backends; 2] = [
    Backends::DX12.union(Backends::METAL),
    Backends::VULKAN.union(Backends::GL),
];

/// Graphics cards, best first, without programs that only pretend to be one.
fn adapters() -> Option<(Instance, Vec<Adapter>)> {
    BACKENDS
        .into_iter()
        .filter(|b| Instance::enabled_backend_features().intersects(*b))
        .find_map(|backends| {
            let instance = Instance::new(InstanceDescriptor {
                backends,
                ..InstanceDescriptor::new_without_display_handle()
            });
            let mut v: Vec<Adapter> = pollster::block_on(instance.enumerate_adapters(backends))
                .into_iter()
                .filter(|a| a.get_info().device_type != DeviceType::Cpu)
                .collect();
            v.sort_by_key(|a| a.get_info().backend == Backend::Gl);
            let mut seen: Vec<String> = vec![];
            v.retain(|a| {
                let n = short(&a.get_info().name);
                let new = !seen.contains(&n);
                if new {
                    seen.push(n)
                }
                new
            });
            (!v.is_empty()).then_some((instance, v))
        })
}
/// The name can carry the interface behind a slash.
fn short(n: &str) -> String {
    n.split('/').next().unwrap_or(n).trim().to_string()
}

/// Names of the usable graphics cards.
pub fn list() -> Vec<String> {
    adapters().map_or(vec![], |a| {
        a.1.iter().map(|a| short(&a.get_info().name)).collect()
    })
}

/// Makes the programs of the card.
#[derive(Clone)]
struct Maker {
    device: Device,
    layout: PipelineLayout,
    scene: ShaderModule,
    scale: ShaderModule,
}
impl Maker {
    fn new(device: &Device, layout: &BindGroupLayout) -> Self {
        Self {
            layout: device.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            }),
            scene: device.create_shader_module(include_wgsl!("scene.wgsl")),
            scale: device.create_shader_module(include_wgsl!("scale.wgsl")),
            device: device.clone(),
        }
    }
    fn make(
        &self,
        module: &ShaderModule,
        vs: &str,
        fs: &str,
        format: TextureFormat,
        blend: Option<BlendState>,
        buffers: &[Option<VertexBufferLayout>],
    ) -> RenderPipeline {
        self.device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some(fs),
            layout: Some(&self.layout),
            vertex: VertexState {
                module,
                entry_point: Some(vs),
                compilation_options: Default::default(),
                buffers,
            },
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(FragmentState {
                module,
                entry_point: Some(fs),
                compilation_options: Default::default(),
                targets: &[Some(ColorTargetState {
                    format,
                    blend,
                    write_mask: ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }
    fn scene(&self, p: Pipe) -> RenderPipeline {
        use BlendFactor::*;
        let c = |src_factor, dst_factor, operation| BlendComponent {
            src_factor,
            dst_factor,
            operation,
        };
        let (name, mode) = match p {
            Pipe::Straight(m) => ("straight", m),
            Pipe::Turned(m) => ("turned", m),
            Pipe::Glyph => ("glyph", 0),
            Pipe::Plain => ("plain", 0),
            Pipe::Ripple => ("ripple", 0),
            Pipe::Mosaic => ("mosaic", 0),
            Pipe::Rule => ("rule", 0),
        };
        let color = match mode {
            2 => c(One, One, BlendOperation::Add),
            3 => c(One, One, BlendOperation::ReverseSubtract),
            4 => c(Zero, Src, BlendOperation::Add),
            _ => c(SrcAlpha, OneMinusSrcAlpha, BlendOperation::Add),
        };
        let blend = BlendState {
            color,
            alpha: c(Zero, One, BlendOperation::Add),
        };
        let attributes = vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4];
        self.make(
            &self.scene,
            "corner",
            name,
            CANVAS,
            Some(blend),
            &[Some(VertexBufferLayout {
                array_stride: 96,
                step_mode: VertexStepMode::Instance,
                attributes: &attributes,
            })],
        )
    }
    fn scale(&self, i: usize, format: TextureFormat) -> RenderPipeline {
        let over = BlendComponent {
            src_factor: BlendFactor::One,
            dst_factor: BlendFactor::OneMinusSrcAlpha,
            operation: BlendOperation::Add,
        };
        self.make(
            &self.scale,
            "whole",
            ["bilinear", "easu", "rcas", "overlay"][i],
            if i == 1 { CANVAS } else { format },
            (i == 3).then_some(BlendState {
                color: over,
                alpha: over,
            }),
            &[],
        )
    }
}

impl Gpu {
    /// `wish` is the name of a card or a part of it; without one, or if it is not there, the `n`th card is used.
    /// This may run on any thread. The window comes later.
    pub fn new(wish: Option<&str>, n: usize) -> Result<Self, String> {
        let (instance, mut all) = adapters().ok_or("使えるGPUがありません")?;
        let cards: Vec<String> = all.iter().map(|a| short(&a.get_info().name)).collect();
        let at = wish
            .and_then(|n| {
                cards
                    .iter()
                    .position(|c| c.to_lowercase().contains(&n.to_lowercase()))
            })
            .unwrap_or(n);
        if at >= all.len() {
            return Err("使えるGPUがありません".into());
        }
        let adapter = all.swap_remove(at);
        let max = adapter.limits().max_texture_dimension_2d;
        if max < width().max(height()).max(ATLAS) {
            return Err(format!("GPUが扱える画像の大きさ({max})が足りません"));
        }
        let limits = Limits {
            max_texture_dimension_2d: max,
            ..Limits::downlevel_webgl2_defaults()
        }
        .using_alignment(adapter.limits());
        let (device, queue) = pollster::block_on(adapter.request_device(&DeviceDescriptor {
            required_features: adapter.features() & Features::MAPPABLE_PRIMARY_BUFFERS,
            required_limits: limits,
            memory_hints: MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let trouble = Arc::new(Mutex::new(None));
        let t = trouble.clone();
        device.on_uncaptured_error(Arc::new(move |e: Error| {
            t.lock().unwrap().get_or_insert(e.to_string());
        }));
        let t = trouble.clone();
        device.set_device_lost_callback(move |r, m| {
            if r != DeviceLostReason::Destroyed {
                t.lock()
                    .unwrap()
                    .get_or_insert(format!("GPUとの接続が切れました: {m}"));
            }
        });

        let tex = |binding| BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::FRAGMENT,
            count: None,
            ty: BindingType::Texture {
                sample_type: TextureSampleType::Float { filterable: false },
                view_dimension: TextureViewDimension::D2,
                multisampled: false,
            },
        };
        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX_FRAGMENT,
                    count: None,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                },
                tex(1),
                tex(2),
            ],
        });
        let maker = Maker::new(&device, &layout);
        let pipes = [Pipe::Straight(0), Pipe::Glyph]
            .map(|p| (p, maker.scene(p)))
            .into();
        let (send, coming) = channel();
        let m = maker.clone();
        std::thread::spawn(move || {
            for p in [
                Pipe::Plain,
                Pipe::Turned(0),
                Pipe::Rule,
                Pipe::Straight(2),
                Pipe::Mosaic,
                Pipe::Ripple,
            ] {
                if send.send((p, m.scene(p))).is_err() {
                    return;
                }
            }
        });

        let buffer = |size, usage| {
            device.create_buffer(&BufferDescriptor {
                label: None,
                size,
                usage: usage | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let screen = buffer(48, BufferUsages::UNIFORM);
        let screens = [(); 3].map(|_| buffer(48, BufferUsages::UNIFORM));
        let direct = device.features().contains(Features::MAPPABLE_PRIMARY_BUFFERS);
        let (w, h) = (width(), height());
        queue.write_buffer(
            &screen,
            0,
            &floats(&[
                w as f32, h as f32, 0.0, 0.0, w as f32, h as f32, 0.0, 0.0, w as f32, h as f32, 0.0, 0.0,
            ]),
        );
        let white = texture(&device, 1, 1, CANVAS, TextureUsages::empty()).create_view(&Default::default());
        let canvas = texture(
            &device,
            w,
            h,
            CANVAS,
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        );
        let scratch = texture(&device, w, h, CANVAS, TextureUsages::empty());
        let bind = |t: &Texture| bind(&device, &layout, &screen, t, &white);
        let atlas = texture(
            &device,
            ATLAS,
            ATLAS,
            TextureFormat::R8Unorm,
            TextureUsages::empty(),
        );
        let atlas = Atlas {
            bind: bind(&atlas),
            tex: atlas,
            map: HashMap::new(),
            x: 0,
            y: 0,
            row: 0,
        };
        let g = Self {
            info: adapter.get_info(),
            cards,
            instance,
            adapter,
            pipes,
            coming,
            maker,
            scale: [const { None }; 4],
            canvas_bind: self::bind(&device, &layout, &screens[0], &canvas, &white),
            screens,
            insts: None,
            writable: channel(),
            direct,
            canvas_view: canvas.create_view(&Default::default()),
            scratch_bind: bind(&scratch),
            scratch,
            middle: None,
            held: HashMap::new(),
            spare: vec![],
            atlas,
            clock: 0,
            out: None,
            open: None,
            sent: Default::default(),
            trouble,
            device,
            queue,
            layout,
            screen,
            white,
            canvas,
        };
        g.check().map(|_| g)
    }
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
    fn need(&mut self, p: Pipe) {
        self.pipes.extend(self.coming.try_iter());
        if !self.pipes.contains_key(&p) {
            let made = self.maker.scene(p);
            self.pipes.insert(p, made);
        }
    }
    pub fn name(&self) -> String {
        short(&self.info.name)
    }

    /// Mistakes and lost cards are reported late, so this has to be asked.
    fn check(&self) -> Result<(), String> {
        self.trouble.lock().unwrap().clone().map_or(Ok(()), Err)
    }

    /// Makes a texture from BGRX pixels or finds the one made before.
    fn hold<T: Send + Sync + 'static>(
        &mut self,
        what: &Shared<T>,
        (w, h): (u32, u32),
        px: &[u8],
    ) -> Result<usize, String> {
        let key = Arc::as_ptr(&what.0) as *const u8 as usize;
        if let Some(e) = self.held.get_mut(&key).filter(|e| (e.alive)()) {
            e.used = self.clock;
            return Ok(key);
        }
        if w.max(h) > self.device.limits().max_texture_dimension_2d
            || px.len() != (w * h * 4) as usize
            || px.is_empty()
        {
            return Err(format!("{w}x{h} の画像をGPUで扱えません"));
        }
        let weak = Arc::downgrade(&what.0);
        let alive = Box::new(move || weak.strong_count() > 0);
        let mut e = match self.spare.iter().position(|s| s.size == (w, h)) {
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
        (e.alive, e.used) = (alive, self.clock);
        self.upload(&e.tex, (0, 0), (w, h), 4, px);
        self.held.insert(key, e);
        Ok(key)
    }
    fn pixels(&mut self, p: &Shared<Vec<u32>>) -> Result<usize, String> {
        let key = Arc::as_ptr(&p.0) as *const u8 as usize;
        let known = self.held.get(&key).is_some_and(|e| (e.alive)());
        let px: Vec<u8> = if known {
            vec![]
        } else {
            p.iter().flat_map(|v| v.to_le_bytes()).collect()
        };
        self.hold(p, (width(), height()), &px)
    }
    fn surface(&mut self, s: &Shared<Surface>) -> Result<usize, String> {
        self.hold(s, (s.img.width, s.img.height), &s.img.bgra)
    }
    fn upload(&self, tex: &Texture, (x, y): (u32, u32), (w, h): (u32, u32), bytes: u32, px: &[u8]) {
        self.queue.write_texture(
            TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: Origin3d { x, y, z: 0 },
                aspect: TextureAspect::All,
            },
            px,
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
    fn tidy(&mut self) {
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
    fn glyphs(&mut self, f: &Frame) -> Result<(), String> {
        for again in [false, true] {
            if again {
                let a = &mut self.atlas;
                a.map.clear();
                (a.x, a.y, a.row) = (0, 0, 0)
            }
            let all = f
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
    fn glyph(&mut self, m: &Shared<Mask>) -> bool {
        let key = Arc::as_ptr(&m.0) as usize;
        if self.atlas.map.get(&key).is_some_and(|e| e.0.strong_count() > 0) {
            return true;
        }
        let (w, h) = (m.w as u32, m.h as u32);
        let a = &mut self.atlas;
        if a.x + w > ATLAS {
            (a.x, a.y, a.row) = (0, a.y + a.row, 0)
        }
        if w > ATLAS || a.y + h > ATLAS {
            return false;
        }
        let at = (a.x, a.y);
        (a.x, a.row) = (a.x + w, a.row.max(h));
        a.map.insert(key, (Arc::downgrade(&m.0), at.0, at.1));
        self.upload(&self.atlas.tex, at, (w, h), 1, &m.a);
        true
    }

    /// Paints a picture. After an error the caller should go on with the processor.
    pub fn draw(&mut self, f: &Frame) -> Result<(), String> {
        self.check()?;
        // A picture that was never shown still reads the buffers that are written below.
        self.flush();
        self.clock += 1;
        self.tidy();
        self.glyphs(f)?;
        let (w, h) = (width() as f32, height() as f32);
        let all = [0.0, 0.0, w, h];
        let rgb = |c: u32, a: f32| [(c >> 16 & 255) as f32, (c >> 8 & 255) as f32, (c & 255) as f32, a];
        const O: [f32; 4] = [0.0; 4];
        /// Texture of a run of quads.
        #[derive(PartialEq)]
        enum Tex {
            None,
            Atlas,
            Held(usize),
            Pair(usize, usize),
        }
        let mut list: Vec<Inst> = vec![];
        let mut runs: Vec<(Pipe, Tex, u32)> = vec![];
        let mut add = |p: Pipe, t: Tex, i: Inst| {
            list.push(i);
            match runs.last_mut() {
                Some(r) if r.0 == p && r.1 == t && p != Pipe::Ripple => r.2 += 1,
                _ => runs.push((p, t, 1)),
            }
        };
        for l in &f.layers {
            match l {
                Layer::Quad(q) => {
                    let (p, i) = quad(q);
                    add(p, Tex::Held(self.surface(&q.surf)?), i)
                }
                Layer::Text {
                    glyphs,
                    alpha,
                    reveal,
                } => {
                    let (b, c) = reveal.map_or((O, O), |r| {
                        (
                            [r.step as f32, 1.0, 0.0, 0.0],
                            [r.x as f32, r.y as f32, r.width as f32, r.at as f32],
                        )
                    });
                    for g in glyphs {
                        let &(_, u, v) = self
                            .atlas
                            .map
                            .get(&(Arc::as_ptr(&g.mask.0) as usize))
                            .ok_or("文字がありません")?;
                        let (x, y, u, v, gw, gh) = (
                            g.x as f32,
                            g.y as f32,
                            u as f32,
                            v as f32,
                            g.mask.w as f32,
                            g.mask.h as f32,
                        );
                        add(
                            Pipe::Glyph,
                            Tex::Atlas,
                            [
                                [x, y, x + gw, y + gh],
                                [u, v, u + gw, v + gh],
                                [x, y, 0.0, 0.0],
                                b,
                                rgb(g.color, *alpha as f32),
                                c,
                            ],
                        );
                    }
                }
                Layer::Box(r, c) => {
                    if r[2] > r[0] && r[3] > r[1] {
                        add(
                            Pipe::Plain,
                            Tex::None,
                            [r.map(|v| v as f32), O, O, O, rgb(*c, 1.0), O],
                        )
                    }
                }
                Layer::Dim(n) => add(
                    Pipe::Plain,
                    Tex::None,
                    [all, O, O, O, [0.0, 0.0, 0.0, 1.0 - 0.5f32.powi(*n as i32)], O],
                ),
                Layer::Fill(c, t) => add(
                    Pipe::Plain,
                    Tex::None,
                    [all, O, O, O, rgb(*c, strength(256 - t.min(&256))), O],
                ),
                Layer::Ripple(p) => add(
                    Pipe::Ripple,
                    Tex::None,
                    [all, O, [p[0], p[1], p[2], 0.0], O, O, O],
                ),
                Layer::Fade(from, a) => {
                    let k = self.pixels(from)?;
                    add(
                        Pipe::Straight(0),
                        Tex::Held(k),
                        [
                            all,
                            all,
                            O,
                            [0.0, 0.0, 0.0, 1.0],
                            [255.0, 255.0, 255.0, strength(*a) * 255.0],
                            O,
                        ],
                    )
                }
                Layer::ClosingBox(from, size) => {
                    // Cut from the middle, drawn with the left margin as top margin.
                    let (sw, sh) = (width() as i32, height() as i32);
                    let bw = (sw as f32 * size) as i32;
                    let bh = bw * sh / sw;
                    let (x, y) = ((sw - bw) >> 1, (sh - bh) >> 1);
                    let bh = bh.min(sh - x);
                    let k = self.pixels(from)?;
                    let r = |v: [i32; 4]| v.map(|v| v as f32);
                    if bw > 0 && bh > 0 {
                        add(
                            Pipe::Straight(0),
                            Tex::Held(k),
                            [
                                r([x, x, x + bw, x + bh]),
                                r([x, y, x + bw, y + bh]),
                                r([x, x, 0, 0]),
                                [0.0, 0.0, 0.0, 1.0],
                                [255.0; 4],
                                O,
                            ],
                        )
                    }
                }
                Layer::Mosaic(from, n) => {
                    let k = self.pixels(from)?;
                    add(
                        Pipe::Mosaic,
                        Tex::Held(k),
                        [all, O, [(*n).max(1) as f32, 0.0, 0.0, 0.0], O, O, O],
                    )
                }
                Layer::Rule(from, mask, th) => {
                    let k = (self.pixels(from)?, self.surface(mask)?);
                    add(
                        Pipe::Rule,
                        Tex::Pair(k.0, k.1),
                        [all, O, [(*th).min(255) as f32, 0.0, 0.0, 0.0], O, O, O],
                    )
                }
            }
        }
        for r in &runs {
            self.need(r.0)
        }
        let bytes: Vec<u8> = list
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
                if let Tex::Pair(a, b) = r.1 {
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
            while let Some((p, t, n)) = runs.get(i) {
                if *p == Pipe::Ripple && i > first {
                    break;
                }
                pass.set_pipeline(&self.pipes[p]);
                pass.set_bind_group(
                    0,
                    match t {
                        Tex::None => &self.scratch_bind,
                        Tex::Atlas => &self.atlas.bind,
                        Tex::Held(k) => &self.held[k].bind,
                        Tex::Pair(..) => pairs[i].as_ref().unwrap(),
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
        self.open = Some(enc);
        self.check()
    }
    /// Hands over what the picture is made of.
    fn instances(&mut self, bytes: &[u8]) -> Result<(), String> {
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
            let b = self
                .writable
                .1
                .try_iter()
                .find(|b| b.size() >= size)
                .unwrap_or_else(|| make(BufferUsages::MAP_WRITE, true));
            b.slice(..size)
                .get_mapped_range_mut()
                .map_err(|e| e.to_string())?
                .copy_from_slice(bytes);
            b.unmap();
            self.insts = Some(b);
        } else {
            if self.insts.as_ref().is_none_or(|b| b.size() < size) {
                self.insts = Some(make(BufferUsages::COPY_DST, false))
            }
            self.queue.write_buffer(self.insts.as_ref().unwrap(), 0, bytes);
        }
        Ok(())
    }
    /// After the commands were handed over: the buffer they read is wanted back.
    fn recycle(&mut self) {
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
    /// Every write costs a buffer of its own, so nothing is sent twice.
    fn tell_screen(&mut self, i: usize, v: Vec<u8>) {
        if self.sent[i] != v {
            self.queue.write_buffer(&self.screens[i], 0, &v);
            self.sent[i] = v
        }
    }
    fn flush(&mut self) {
        if let Some(e) = self.open.take() {
            self.queue.submit([e.finish()]);
            self.recycle()
        }
    }

    fn fit(
        &mut self,
        (w, h): (u32, u32),
        place: Place,
        s: Scaler,
        sharp: f32,
        format: TextureFormat,
    ) -> bool {
        let srgb = format.remove_srgb_suffix() != format;
        let (x, y, pw, ph) = place;
        // It is made for enlarging; everything else stays plain.
        let fsr = s == Scaler::Fsr
            && pw > width()
            && ph > height()
            && pw.max(ph) <= self.device.limits().max_texture_dimension_2d;
        let v = |w: u32, h: u32, x: u32, y: u32, iw: u32, ih: u32| {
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
            self.tell_screen(0, v(pw, ph, 0, 0, width(), height()));
        } else {
            self.middle = None;
            self.tell_screen(0, v(w, h, x, y, width(), height()));
        }
        self.tell_screen(1, v(w, h, x, y, pw, ph));
        for i in if fsr { 1..3 } else { 0..1 } {
            if self.scale[i].is_none() {
                self.scale[i] = Some(self.maker.scale(i, format))
            }
        }
        fsr
    }
    fn enlarge(&self, enc: &mut CommandEncoder, to: &TextureView, fsr: bool) {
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
    fn cover(
        &mut self,
        enc: &mut CommandEncoder,
        to: &TextureView,
        o: &Shared<Overlay>,
        (w, h): (u32, u32),
        format: TextureFormat,
    ) -> Result<(), String> {
        // Nothing else does this while the game stands still.
        self.tidy();
        let k = self.hold(o, o.size, &o.px)?;
        let srgb = format.remove_srgb_suffix() != format;
        let v = [
            w as f32,
            h as f32,
            srgb as u32 as f32,
            0.0,
            o.size.0 as f32,
            o.size.1 as f32,
            o.at.0 as f32,
            o.at.1 as f32,
            o.size.0 as f32,
            o.size.1 as f32,
            0.0,
            0.0,
        ];
        self.tell_screen(2, floats(&v));
        if self.scale[3].is_none() {
            self.scale[3] = Some(self.maker.scale(3, format))
        }
        let b = bind(
            &self.device,
            &self.layout,
            &self.screens[2],
            &self.held[&k].tex,
            &self.white,
        );
        let mut r = begin(enc, to, LoadOp::Load);
        r.set_pipeline(self.scale[3].as_ref().unwrap());
        r.set_bind_group(0, &b, &[]);
        r.draw(0..4, 0..1);
        Ok(())
    }
    /// Shows the painted picture, with `top` over it. `sharp` is 0..=1. False means that the window was not ready.
    pub fn present(
        &mut self,
        size: (u32, u32),
        place: Place,
        s: Scaler,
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
        let t = match got {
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
        let fsr = self.fit(size, place, s, sharp, format);
        let mut enc = self
            .open
            .take()
            .unwrap_or_else(|| self.device.create_command_encoder(&Default::default()));
        let view = t.texture.create_view(&Default::default());
        self.enlarge(&mut enc, &view, fsr);
        if let Some(o) = top {
            self.cover(&mut enc, &view, o, size, format)?
        }
        self.queue.submit([enc.finish()]);
        self.recycle();
        self.queue.present(t);
        self.check().map(|_| true)
    }
    /// Reads the painted picture back, enlarged if a size is given. For tests; needs a `Gpu` without a window.
    pub fn read(&mut self, size: Option<(u32, u32, Scaler, f32)>) -> Result<Vec<u32>, String> {
        self.flush();
        let mut enc = self.device.create_command_encoder(&Default::default());
        let tex = match size {
            Some((w, h, s, sharp)) => {
                let t = texture(
                    &self.device,
                    w,
                    h,
                    CANVAS,
                    TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
                );
                let fsr = self.fit((w, h), (0, 0, w, h), s, sharp, CANVAS);
                self.enlarge(&mut enc, &t.create_view(&Default::default()), fsr);
                t
            }
            None => self.canvas.clone(),
        };
        let (w, h) = (tex.width(), tex.height());
        let row = (w * 4).next_multiple_of(256);
        let buf = self.device.create_buffer(&BufferDescriptor {
            label: None,
            size: (row * h) as u64,
            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            TexelCopyBufferInfo {
                buffer: &buf,
                layout: TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            tex.size(),
        );
        self.queue.submit([enc.finish()]);
        buf.slice(..).map_async(MapMode::Read, |_| {});
        self.device
            .poll(PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .map_err(|e| e.to_string())?;
        self.check()?;
        let d = buf
            .slice(..)
            .get_mapped_range()
            .map_err(|e| e.to_string())?
            .to_vec();
        Ok(d.chunks_exact(row as usize)
            .flat_map(|r| {
                r[..w as usize * 4]
                    .chunks_exact(4)
                    .map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32)
            })
            .collect())
    }
}

/// 255 and more cover completely, as in the reference.
fn strength(a: u32) -> f32 {
    ((a + (a >> 7)) as f32 / 256.0).min(1.0)
}
fn floats(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|v| v.to_le_bytes()).collect()
}
fn texture(d: &Device, width: u32, height: u32, format: TextureFormat, more: TextureUsages) -> Texture {
    d.create_texture(&TextureDescriptor {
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
fn bind(
    d: &Device,
    layout: &BindGroupLayout,
    screen: &Buffer,
    t: &Texture,
    second: &TextureView,
) -> BindGroup {
    d.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: screen.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::TextureView(&t.create_view(&Default::default())),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::TextureView(second),
            },
        ],
    })
}
fn begin<'a>(enc: &'a mut CommandEncoder, view: &TextureView, load: LoadOp<Color>) -> RenderPass<'a> {
    enc.begin_render_pass(&RenderPassDescriptor {
        color_attachments: &[Some(RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations {
                load,
                store: StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}
fn quad(q: &Quad) -> (Pipe, Inst) {
    let mode = if (2..=4).contains(&q.blend) {
        q.blend as u8
    } else {
        0
    };
    let c = q.color;
    let color = [
        (c >> 16 & 255) as f32,
        (c >> 8 & 255) as f32,
        (c & 255) as f32,
        (c >> 24) as f32,
    ];
    let rect = q.rect.map(|v| v as f32);
    let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
    if q.straight() {
        let (x, y) = (q.x.round(), q.y.round());
        let solid = (c == !0 && q.blend <= 1 && q.surf.opaque) as u32 as f32;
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
    let (sin, cos) = q.rot.sin_cos();
    let (cx, cy) = (q.x + w / 2.0, q.y + h / 2.0);
    let (ex, ey) = (
        ((w / 2.0 * cos).abs() + (h / 2.0 * sin).abs()) * q.scale,
        ((w / 2.0 * sin).abs() + (h / 2.0 * cos).abs()) * q.scale,
    );
    let area = [
        (cx - ex).floor(),
        (cy - ey).floor(),
        (cx + ex).ceil(),
        (cy + ey).ceil(),
    ];
    let wave = q.wave.map_or([0.0; 4], |v| [v[0], v[1], v[2], 1.0]);
    (
        Pipe::Turned(mode),
        [
            area,
            rect,
            [cx, cy, 1.0 / q.scale, 0.0],
            [cos, sin, mode as f32, 0.0],
            color,
            wave,
        ],
    )
}
