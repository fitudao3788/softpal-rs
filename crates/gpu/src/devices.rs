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
