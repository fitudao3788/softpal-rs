//! Checks the pictures between two steps.
use super::*;

/// Checks the pictures between two steps.
#[derive(Default)]
pub(super) struct Moved {
    pub(super) steps: u32,
    pub(super) tweens: u32,
    pub(super) wrong: Vec<String>,
    pub(super) off: u64,
    pub(super) ms: f64,
    pub(super) made: u32,
    pub(super) far: Vec<((f32, i64), u64)>,
}

impl Moved {
    pub(super) fn step(
        &mut self,
        ms: u64,
        motion: &mut Motion,
        before: &std::sync::Arc<Frame>,
        after: &std::sync::Arc<Frame>,
        parts: u32,
        mut gpu: Option<&mut Gpu>,
    ) -> Result<(), String> {
        if std::sync::Arc::ptr_eq(before, after) {
            *motion = Motion::default();
            return Ok(());
        }
        self.steps += 1;
        let Some(w) = motion.between(before, after) else {
            return Ok(());
        };
        self.tweens += 1;
        self.far.push((w.longest(), ms));
        // No channel may leave the range of the two pictures and their surroundings when nothing moves.
        let ends = (w.longest().0 == 0.0).then(|| (before.pixels(), after.pixels()));
        for i in 1..=parts {
            let c = Instant::now();
            let frame = w.at(i as f32 / (parts + 1) as f32);
            (self.ms, self.made) = (self.ms + c.elapsed().as_secs_f64() * 1e3, self.made + 1);
            let px = frame.pixels();
            if let Some(g) = &mut gpu {
                g.draw(&frame).map_err(|e| format!("{ms} ms: {e}"))?;
                let many = g
                    .read(None)?
                    .iter()
                    .zip(px.iter())
                    .filter(|(a, b)| {
                        (0..3).any(|i| (**a >> (8 * i) & 255).abs_diff(**b >> (8 * i) & 255) > 2)
                    })
                    .count() as u64;
                self.off += many;
                if many > 500 {
                    self.wrong
                        .push(format!("{ms} ms: {many} pixels differ from the processor's"))
                }
            }
            if let Some((a, b)) = &ends {
                let out = px
                    .iter()
                    .zip(a.iter().zip(b.iter()))
                    .filter(|(p, (a, b))| {
                        (0..3).any(|i| {
                            let c = |v: u32| (v >> (8 * i) & 255) as i32;
                            c(**p) < c(**a).min(c(**b)) - 6 || c(**p) > c(**a).max(c(**b)) + 6
                        })
                    })
                    .count();
                if out > 500 {
                    self.wrong
                        .push(format!("{ms} ms: {out} pixels outside of both pictures"))
                }
            }
        }
        Ok(())
    }
    pub(super) fn report(&mut self) {
        println!(
            "between: {} steps with a change, {} with movement, {:.4} ms each to make, {} pixels off on the card",
            self.steps,
            self.tweens,
            self.ms / self.made.max(1) as f64,
            self.off
        );
        self.far.sort_by(|a, b| b.0.0.total_cmp(&a.0.0));
        println!(
            "  longest ways: {}",
            self.far
                .iter()
                .take(12)
                .map(|f| format!("{:.0} px of {} at {}", f.0.0, f.0.1, f.1))
                .collect::<Vec<_>>()
                .join(", ")
        );
        println!("  wrong: {}", self.wrong.len());
        for w in self.wrong.iter().take(12) {
            println!("  {w}")
        }
    }
}
