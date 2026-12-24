//! The graphics cards of the computer.
use super::*;

/// The interfaces to try, one after the other: each costs time at the start. On Windows the first one lists the card of
/// the main screen first, which is the frugal one in most notebooks.
pub(super) const BACKENDS: [Backends; 2] = [
    Backends::DX12.union(Backends::METAL),
    Backends::VULKAN.union(Backends::GL),
];

/// Graphics cards, best first, without programs that only pretend to be one.
pub(super) fn adapters() -> Option<(Instance, Vec<Adapter>)> {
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
pub(super) fn short(n: &str) -> String {
    n.split('/').next().unwrap_or(n).trim().to_string()
}

/// Names of the usable graphics cards.
pub fn list() -> Vec<String> {
    adapters().map_or(vec![], |a| {
        a.1.iter().map(|a| short(&a.get_info().name)).collect()
    })
}

/// Opens the card. What goes wrong later is noted in `trouble`.
pub(super) fn connect(adapter: &Adapter, trouble: &Trouble) -> Result<(Device, Queue), String> {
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
    let noted = trouble.clone();
    device.on_uncaptured_error(Arc::new(move |e: Error| {
        noted.lock().unwrap().get_or_insert(e.to_string());
    }));
    let t = trouble.clone();
    device.set_device_lost_callback(move |r, m| {
        if r != DeviceLostReason::Destroyed {
            t.lock()
                .unwrap()
                .get_or_insert(format!("GPUとの接続が切れました: {m}"));
        }
    });
    Ok((device, queue))
}
