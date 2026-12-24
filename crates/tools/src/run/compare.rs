//! Holds the graphics card against the processor.
use super::*;

/// Holds what the graphics card paints against the pixels of the processor.
pub(super) struct Compare {
    pub(super) gpu: Gpu,
    pub(super) last: Option<std::sync::Arc<Frame>>,
    pub(super) frames: u32,
    pub(super) ms: f64,
    pub(super) off: [u64; 256],
    pub(super) worst: Vec<(u32, u64, u64, String)>,
}

impl Compare {
    pub(super) fn new(name: Option<&str>) -> Result<Self, String> {
        let started = Instant::now();
        let gpu = Gpu::new(name, 0)?;
        println!(
            "gpu {} ({:?}) ready after {:.0} ms",
            gpu.name(),
            gpu.info.backend,
            started.elapsed().as_secs_f64() * 1e3
        );
        Ok(Self {
            gpu,
            last: None,
            frames: 0,
            ms: 0.0,
            off: [0; 256],
            worst: vec![],
        })
    }
    pub(super) fn frame(
        &mut self,
        t: u64,
        picture: &std::sync::Arc<Frame>,
        pixels: &[u32],
    ) -> Result<(), String> {
        if self
            .last
            .as_ref()
            .is_some_and(|l| std::sync::Arc::ptr_eq(l, picture))
        {
            return Ok(());
        }
        self.last = Some(picture.clone());
        let c = Instant::now();
        self.gpu.draw(picture).map_err(|e| format!("{t} ms: {e}"))?;
        (self.ms, self.frames) = (self.ms + c.elapsed().as_secs_f64() * 1e3, self.frames + 1);
        let (mut max, mut many) = (0, 0);
        for (a, b) in self.gpu.read(None)?.iter().zip(pixels) {
            let d = (0..3)
                .map(|i| (a >> (8 * i) & 255).abs_diff(b >> (8 * i) & 255))
                .max()
                .unwrap();
            self.off[d as usize] += 1;
            max = max.max(d);
            many += (d > 2) as u64;
        }
        if many > 0 {
            let mut kinds: Vec<&str> = picture
                .layers
                .iter()
                .map(|l| match l {
                    Layer::Quad(q) if q.wave.is_some() => "wave",
                    Layer::Quad(q) if q.straight() => "quad",
                    Layer::Quad(_) => "turned",
                    Layer::Text { .. } => "text",
                    Layer::Box(..) => "box",
                    Layer::Dim(_) => "dim",
                    Layer::Ripple(_) => "ripple",
                    Layer::Fill(..) => "fill",
                    Layer::Fade(..) => "fade",
                    Layer::ClosingBox(..) => "closing box",
                    Layer::Mosaic(..) => "mosaic",
                    Layer::Rule(..) => "rule",
                })
                .collect();
            kinds.sort();
            kinds.dedup();
            self.worst.push((max, many, t, kinds.join(" ")));
        }
        Ok(())
    }
    pub(super) fn report(&self) {
        let all = self.off.iter().sum::<u64>().max(1) as f64;
        println!(
            "gpu: {} pictures, {:.3} ms each to prepare, pixels off by 0: {:.4}%, 1: {:.4}%, 2: {:.4}%, more: {}; pictures with more: {}",
            self.frames,
            self.ms / self.frames.max(1) as f64,
            self.off[0] as f64 / all * 100.0,
            self.off[1] as f64 / all * 100.0,
            self.off[2] as f64 / all * 100.0,
            self.off[3..].iter().sum::<u64>(),
            self.worst.len()
        );
        let mut w: Vec<_> = self.worst.iter().collect();
        w.sort_by_key(|a| std::cmp::Reverse(a.1));
        for (max, many, t, kinds) in w.iter().take(8) {
            println!("  {t} ms: {many} pixels, up to {max}: {kinds}")
        }
    }
}
