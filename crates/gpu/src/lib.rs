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

mod devices;
mod output;
mod painting;
mod pipelines;
mod textures;

pub use devices::list;
use devices::*;
use output::*;
use pipelines::*;
use textures::*;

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

impl Gpu {
    /// `wish` is the name of a card or a part of it; without one, or if it is not there, the `n`th card is used.
    /// This may run on any thread. The window comes later.
    pub fn new(wish: Option<&str>, n: usize) -> Result<Self, String> {
        let (instance, mut all) = adapters().ok_or("使えるGPUがありません")?;
        let cards: Vec<String> = all.iter().map(|a| short(&a.get_info().name)).collect();
        let at = wish
            .and_then(|name| {
                cards
                    .iter()
                    .position(|c| c.to_lowercase().contains(&name.to_lowercase()))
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
            for pipe in [
                Pipe::Plain,
                Pipe::Turned(0),
                Pipe::Rule,
                Pipe::Straight(2),
                Pipe::Mosaic,
                Pipe::Ripple,
            ] {
                if send.send((pipe, m.scene(pipe))).is_err() {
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
        let gpu = Self {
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
        gpu.check().map(|_| gpu)
    }

    pub fn name(&self) -> String {
        short(&self.info.name)
    }

    /// Mistakes and lost cards are reported late, so this has to be asked.
    fn check(&self) -> Result<(), String> {
        self.trouble.lock().unwrap().clone().map_or(Ok(()), Err)
    }

    /// Reads the painted picture back, enlarged if a size is given. For tests; needs a `Gpu` without a window.
    pub fn read(&mut self, size: Option<(u32, u32, Scaler, f32)>) -> Result<Vec<u32>, String> {
        self.flush();
        let mut enc = self.device.create_command_encoder(&Default::default());
        let tex = match size {
            Some((w, h, scaler, sharp)) => {
                let t = texture(
                    &self.device,
                    w,
                    h,
                    CANVAS,
                    TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
                );
                let fsr = self.fit((w, h), (0, 0, w, h), scaler, sharp, CANVAS);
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
        let data = buf
            .slice(..)
            .get_mapped_range()
            .map_err(|e| e.to_string())?
            .to_vec();
        Ok(data
            .chunks_exact(row as usize)
            .flat_map(|r| {
                r[..w as usize * 4]
                    .chunks_exact(4)
                    .map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32)
            })
            .collect())
    }
}

fn floats(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|v| v.to_le_bytes()).collect()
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
