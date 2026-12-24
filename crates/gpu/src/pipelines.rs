//! The shaders and how they are set up for each kind of layer.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Pipe {
    Straight(u8),
    Turned(u8),
    Glyph,
    Plain,
    Ripple,
    Mosaic,
    Rule,
}

/// Makes the programs of the card.
#[derive(Clone)]
pub(super) struct Maker {
    pub(super) device: Device,
    pub(super) layout: PipelineLayout,
    pub(super) scene: ShaderModule,
    pub(super) scale: ShaderModule,
}

impl Maker {
    pub(super) fn new(device: &Device, layout: &BindGroupLayout) -> Self {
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
    pub(super) fn make(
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
    pub(super) fn scene(&self, pipe: Pipe) -> RenderPipeline {
        use BlendFactor::*;
        let component = |src_factor, dst_factor, operation| BlendComponent {
            src_factor,
            dst_factor,
            operation,
        };
        let (name, mode) = match pipe {
            Pipe::Straight(m) => ("straight", m),
            Pipe::Turned(m) => ("turned", m),
            Pipe::Glyph => ("glyph", 0),
            Pipe::Plain => ("plain", 0),
            Pipe::Ripple => ("ripple", 0),
            Pipe::Mosaic => ("mosaic", 0),
            Pipe::Rule => ("rule", 0),
        };
        let color = match mode {
            2 => component(One, One, BlendOperation::Add),
            3 => component(One, One, BlendOperation::ReverseSubtract),
            4 => component(Zero, Src, BlendOperation::Add),
            _ => component(SrcAlpha, OneMinusSrcAlpha, BlendOperation::Add),
        };
        let blend = BlendState {
            color,
            alpha: component(Zero, One, BlendOperation::Add),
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
    pub(super) fn scale(&self, i: usize, format: TextureFormat) -> RenderPipeline {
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

/// What every shader gets: the measures of the screen and two pictures.
pub(super) fn bind_layout(device: &Device) -> BindGroupLayout {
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
    device.create_bind_group_layout(&BindGroupLayoutDescriptor {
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
    })
}

type Named = (Pipe, RenderPipeline);

/// Makes what every picture needs at once, and the rest in the background.
pub(super) fn first_pipelines(maker: &Maker) -> (HashMap<Pipe, RenderPipeline>, Receiver<Named>) {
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
    (pipes, coming)
}
