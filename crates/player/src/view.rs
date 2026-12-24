//! The window and what paints it: a graphics card if there is one, or else the processor.
use crate::{raster, scale, settings::*};
use softbuffer::{Context, Surface};
use softpal_core::{
    render::{Frame, Shared},
    scene::{height, width},
};
use softpal_gpu::{Gpu, Overlay};
use std::{
    num::NonZeroU32,
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError, channel},
    },
};
use winit::{dpi::PhysicalSize, event_loop::OwnedDisplayHandle, window::Window};

enum Painter {
    /// The card gets ready in the background; the number is how many did not work.
    Waiting(Receiver<Result<Gpu, String>>, usize),
    Gpu(Box<Gpu>),
    Cpu {
        surface: Surface<OwnedDisplayHandle, Arc<Window>>,
        canvas: Vec<u32>,
    },
}

pub struct View {
    pub window: Arc<Window>,
    painter: Painter,
    choice: Choice,
    painted: Option<Arc<Frame>>,
    size: PhysicalSize<u32>,
    pub presented: u64,
}

fn prepare(c: &Choice, n: usize) -> Painter {
    let (send, get) = channel();
    let wish = if let Choice::Card(n) = c {
        Some(n.clone())
    } else {
        None
    };
    std::thread::spawn(move || {
        let _ = send.send(Gpu::new(wish.as_deref(), n));
    });
    Painter::Waiting(get, n)
}

impl View {
    pub fn new(
        window: Window,
        context: &Context<OwnedDisplayHandle>,
        choice: &Choice,
    ) -> Result<Self, String> {
        let window = Arc::new(window);
        let painter = if *choice == Choice::Cpu {
            cpu(context, &window)?
        } else {
            prepare(choice, 0)
        };
        Ok(Self {
            window,
            painter,
            choice: choice.clone(),
            painted: None,
            size: PhysicalSize::default(),
            presented: 0,
        })
    }
    /// Whether pictures can be shown already. Without a usable card the processor takes over.
    pub fn ready(&mut self, context: &Context<OwnedDisplayHandle>) -> Result<bool, String> {
        let Painter::Waiting(get, n) = &self.painter else {
            return Ok(true);
        };
        let (got, n) = (
            match get.try_recv() {
                Err(TryRecvError::Empty) => return Ok(false),
                Err(_) => Err("GPUの準備に失敗しました".into()),
                Ok(g) => g,
            },
            *n,
        );
        let size = self.window.inner_size();
        self.painter = match got {
            Ok(mut gpu) => match gpu.attach(self.window.clone().into(), (size.width, size.height)) {
                Ok(()) => Painter::Gpu(Box::new(gpu)),
                // Another card may be the one that is connected to the screen.
                Err(e) => {
                    eprintln!("{e}");
                    if n + 1 < gpu.cards.len() {
                        prepare(&Choice::Auto, n + 1)
                    } else {
                        cpu(context, &self.window)?
                    }
                }
            },
            Err(e) => {
                eprintln!("{e}");
                cpu(context, &self.window)?
            }
        };
        Ok(!matches!(self.painter, Painter::Waiting(..)))
    }
    /// What paints, for people.
    pub fn name(&self) -> String {
        match &self.painter {
            Painter::Gpu(g) => g.name(),
            Painter::Cpu { .. } => "CPU".into(),
            Painter::Waiting(..) => "準備中".into(),
        }
    }
    /// The wished card is not there.
    pub fn substituted(&self) -> bool {
        match (&self.choice, &self.painter) {
            (Choice::Card(n), Painter::Gpu(g)) => !g.name().to_lowercase().contains(&n.to_lowercase()),
            (Choice::Cpu, _) => false,
            (_, p) => matches!(p, Painter::Cpu { .. }),
        }
    }
    /// Pictures a second that the screen with the window shows, 0 if unknown.
    pub fn refresh(&self) -> u32 {
        self.window
            .current_monitor()
            .and_then(|m| m.refresh_rate_millihertz())
            .map_or(0, |r| (r + 500) / 1000)
    }
    /// Names of all cards, once one of them paints.
    pub fn cards(&self) -> Option<&[String]> {
        if let Painter::Gpu(g) = &self.painter {
            Some(&g.cards)
        } else {
            None
        }
    }
    pub fn enlarges_well(&self) -> bool {
        matches!(self.painter, Painter::Gpu(_))
    }
    /// Whether waiting for the screen can be turned off.
    pub fn hurries(&self) -> bool {
        if let Painter::Gpu(g) = &self.painter {
            g.hurries()
        } else {
            false
        }
    }
    /// The choice after `c`: automatic, every card, the processor.
    pub fn next(&self, choice: &Choice) -> Choice {
        let cards = if let Painter::Gpu(g) = &self.painter {
            g.cards.clone()
        } else {
            softpal_gpu::list()
        };
        let all: Vec<Choice> = [Choice::Auto]
            .into_iter()
            .chain(cards.into_iter().map(Choice::Card))
            .chain([Choice::Cpu])
            .collect();
        all[(all.iter().position(|a| a == choice).unwrap_or(0) + 1) % all.len()].clone()
    }
    /// The window has another size than the picture that was shown last. Not every change is announced.
    pub fn outgrown(&self) -> bool {
        self.window.inner_size() != self.size
    }
    /// Brings a picture to the window. False if the window was not ready for it.
    pub fn show(
        &mut self,
        frame: &Arc<Frame>,
        set: &Settings,
        top: Option<&Shared<Overlay>>,
    ) -> Result<bool, String> {
        let size = self.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            self.size = size;
            return Ok(true);
        };
        let new = self.painted.as_ref().is_none_or(|p| !Arc::ptr_eq(p, frame));
        match &mut self.painter {
            Painter::Waiting(..) => return Ok(false),
            Painter::Gpu(gpu) => {
                if new {
                    gpu.draw(frame)?
                }
                self.painted = Some(frame.clone());
                self.window.pre_present_notify();
                gpu.synchronize(set.sync);
                if !gpu.present(
                    (size.width, size.height),
                    scale::fit(size.width, size.height),
                    set.scaler,
                    set.sharp,
                    top,
                )? {
                    return Ok(false);
                }
            }
            Painter::Cpu { surface, canvas } => {
                if new {
                    frame.paint(canvas)
                }
                self.painted = Some(frame.clone());
                surface.resize(w, h).map_err(|e| e.to_string())?;
                let mut buf = surface.buffer_mut().map_err(|e| e.to_string())?;
                scale::blit(canvas, &mut buf, size.width, size.height);
                if let Some(o) = top {
                    raster::blend(o, &mut buf, size.width)
                }
                self.window.pre_present_notify();
                buf.present().map_err(|e| e.to_string())?;
            }
        }
        self.size = size;
        self.presented += 1;
        Ok(true)
    }
}

fn cpu(context: &Context<OwnedDisplayHandle>, window: &Arc<Window>) -> Result<Painter, String> {
    let surface = Surface::new(context, window.clone()).map_err(|e| e.to_string())?;
    Ok(Painter::Cpu {
        surface,
        canvas: vec![0; (width() * height()) as usize],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use softpal_gpu::Scaler;
    #[test]
    fn settings_come_back() {
        let dir = std::env::temp_dir().join(format!("softpal-settings-{}", std::process::id()));
        let folder: Arc<dyn softpal_core::storage::Folder> =
            Arc::new(softpal_core::storage::Disk(dir.clone()));
        let mut s = Settings::load(folder.clone());
        assert!(s.sync);
        (s.choice, s.scaler, s.sharp, s.rate, s.sync) = (
            Choice::Card("X 1".into()),
            Scaler::Fsr,
            0.25,
            Rate::Most(130),
            false,
        );
        s.store();
        let t = Settings::load(folder);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            t.choice == s.choice && t.scaler == s.scaler && t.sharp == s.sharp && t.rate == s.rate && !t.sync
        );
    }
    #[test]
    fn rates() {
        assert_eq!(
            (
                Rate::parse("auto"),
                Rate::parse("60"),
                Rate::parse("30"),
                Rate::parse("x")
            ),
            (Some(Rate::Screen), Some(ORIGINAL), None, None)
        );
        assert_eq!(
            (Rate::Screen.on(200), Rate::Screen.on(60), Rate::Screen.on(0)),
            (Some(200), None, None)
        );
        assert_eq!(
            (ORIGINAL.on(200), Rate::Most(120).on(200), Rate::Most(240).on(144)),
            (None, Some(120), Some(144))
        );
        assert_eq!((Rate::Most(61).on(200), Rate::Most(65).on(65)), (Some(61), None));
    }
}
