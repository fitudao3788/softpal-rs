//! Music, effects and voices.
use super::*;

/// Pan for a horizontal screen position: the edges are `max`, in 1/100 dB.
pub(super) fn pan_at(x: i32, max: i32) -> i32 {
    match x {
        ..0 => -max,
        0.. if x <= width() as i32 => (x as f32 / width() as f32 * (max * 2) as f32 - max as f32) as i32,
        _ => max,
    }
}

impl Engine {
    // ---- audio ----------------------------------------------------------------------------
    pub(super) fn level(&self, i: usize) -> f32 {
        if self.system.audible[i] == 0 {
            0.0
        } else {
            self.system.volumes[i].clamp(0, 10000) as f32 / 10000.0
        }
    }

    pub(super) fn push_volumes(&mut self) {
        let duck = if self.ducked {
            self.system.duck[1].clamp(0, 100) as f32 / 100.0
        } else {
            1.0
        };
        let master = self.level(MASTER);
        for (bus, gain) in [
            (Bus::Bgm, self.level(BGM) * duck),
            (Bus::Se, 1.0),
            (Bus::Voice, self.level(VOICE)),
            (Bus::Bgv, self.level(BGV)),
        ] {
            self.events.push(Event::Volume {
                bus,
                gain: master * gain,
            });
        }
        // Effects have three categories with their own level.
        let se: Vec<(i32, f32)> = self
            .state
            .sounds
            .iter()
            .filter(|(k, _)| k.0 == Bus::Se)
            .map(|(k, p)| (k.1, self.gain(Bus::Se, p)))
            .collect();
        for (ch, gain) in se {
            self.events.push(Event::Gain {
                bus: Bus::Se,
                ch,
                gain,
            })
        }
    }

    pub(super) fn gain(&self, bus: Bus, p: &Playing) -> f32 {
        p.volume.clamp(0, 100) as f32 / 100.0
            * if bus == Bus::Se {
                self.level(SE + p.args[0].clamp(0, 2) as usize)
            } else {
                1.0
            }
    }

    /// Starts `file` with the arguments in `p`.
    pub(super) fn play(&mut self, bus: Bus, ch: i32, file: &str, mut playing: Playing, fade: i32) {
        if file.is_empty() {
            return;
        }
        let name = format!("{file}.OGG");
        let Some(data) = self.assets.get(&name) else {
            if self.trace {
                eprintln!("missing sound {name}")
            }
            return;
        };
        playing.looped = playing.flags & 1 != 0;
        playing.until = self.state.now + ogg_ms(data).unwrap_or(0);
        playing.name.clone_from(&name);
        let region = (bus == Bus::Bgm && playing.flags & 16 != 0 && playing.args[2] > playing.args[0])
            .then_some((playing.args[0].max(0) as u32, playing.args[2] as u32));
        let (looped, volume, pan) = (playing.looped, self.gain(bus, &playing), playing.pan);
        self.state.sounds.insert((bus, ch), playing);
        self.events.push(Event::Play {
            bus,
            ch,
            name,
            looped,
            fade: fade.max(0) as u32,
            volume,
            pan,
            region,
        });
    }

    /// Fades are requested by a flag.
    pub(super) fn fade(&self, bus: Bus, flags: i32, ms: i32) -> i32 {
        if flags & 4 == 0 {
            0
        } else if bus == Bus::Se {
            ms
        } else {
            self.hurry(bus, ms)
        }
    }

    /// Length of a fade while skipping: music hurries, voices keep it, the others drop it.
    pub(super) fn hurry(&self, bus: Bus, ms: i32) -> i32 {
        match bus {
            _ if !self.skipping() => ms,
            Bus::Bgm => ms >> 4,
            Bus::Voice => ms,
            Bus::Se | Bus::Bgv => 0,
        }
    }

    pub(super) fn effect(&mut self, ch: i32, file: i32, name: &str, flags: i32, fade: i32, kind: i32) {
        let pan = if flags & 32 != 0 {
            std::mem::take(&mut self.state.se_pan)
        } else {
            0
        };
        if self.skipping() && flags & 9 == 0 {
            return;
        }
        let volume = match self
            .ext
            .effects
            .values()
            .find(|e| !e.2.is_empty() && starts_with(name, e.2.as_bytes()))
        {
            Some(e) if !e.0 => return,
            Some(e) => e.1,
            None => 100,
        };
        let fade = self.fade(Bus::Se, flags, fade);
        self.play(
            Bus::Se,
            ch,
            name,
            Playing {
                file,
                flags,
                volume,
                args: [kind, 0, 0],
                pan,
                ..Default::default()
            },
            fade,
        );
        if flags & 2 != 0 {
            self.state.block = Block::Sound(Bus::Se, ch)
        }
    }

    pub(super) fn stop(&mut self, bus: Bus, ch: i32, fade: i32) {
        let v: Vec<i32> = self
            .state
            .sounds
            .keys()
            .filter(|k| k.0 == bus && (ch == -1 || k.1 == ch))
            .map(|k| k.1)
            .collect();
        let fade = self.hurry(bus, fade).max(0) as u32;
        for ch in v {
            self.state.sounds.remove(&(bus, ch));
            self.events.push(Event::Stop { bus, ch, fade });
        }
    }

    pub(super) fn pause(&mut self, bus: Bus, ch: i32, paused: bool, fade: i32) {
        for (channel, playing) in self
            .state
            .sounds
            .iter_mut()
            .filter(|(k, p)| k.0 == bus && (ch == -1 || k.1 == ch) && p.paused != paused)
        {
            playing.paused = paused;
            self.events.push(Event::Pause {
                bus,
                ch: channel.1,
                paused,
                fade: fade.max(0) as u32,
            });
        }
    }

    pub(super) fn sounding(&self, bus: Bus, ch: i32) -> bool {
        self.state
            .sounds
            .iter()
            .any(|(k, p)| k.0 == bus && (ch == -1 || k.1 == ch) && !p.looped && p.until > self.state.now)
    }

    pub(super) fn free_channel(&self, bus: Bus, n: i32) -> i32 {
        (0..n)
            .find(|c| {
                self.state
                    .sounds
                    .get(&(bus, *c))
                    .is_none_or(|p| !p.looped && p.until <= self.state.now)
            })
            .unwrap_or(0)
    }

    /// Settings of the speaker of a voice file, by the prefixes the script registered.
    pub(super) fn speaker(&self, file: &str) -> Option<usize> {
        let v = &self.system.voices;
        v[..ANY_VOICE]
            .iter()
            .position(|p| p.0 != 0 && p.3[0] != 0 && starts_with(file, crate::save::get_str(&p.3)))
            .or((v[ANY_VOICE].0 != 0).then_some(ANY_VOICE))
    }

    pub(super) fn voice(&mut self, ch: i32, id: i32, flags: i32, fade: i32) -> bool {
        self.mark(id);
        let n = self.name(id);
        self.voice_name(ch, &n, flags, fade)
    }

    pub(super) fn voice_name(&mut self, ch: i32, name: &str, flags: i32, fade: i32) -> bool {
        let (_, on, volume, _) = self
            .speaker(name)
            .map_or((1, 1, 100, [0; 16]), |i| self.system.voices[i]);
        if name.is_empty() || self.skipping() && flags & 8 == 0 || on == 0 {
            return false;
        }
        let volume = if flags & 0x40 != 0 { 100 } else { volume };
        let fade = self.fade(Bus::Voice, flags, fade);
        // .MIX files are lists of 32-byte names played together.
        let names = match self.assets.get(&format!("{name}.MIX")) {
            Some(m) => m
                .as_chunks::<32>()
                .0
                .iter()
                .map(|e| sjis(e).to_uppercase())
                .collect(),
            None => vec![name.to_string()],
        };
        for (i, n) in names.iter().enumerate() {
            let pan = self.voice_pan(n, flags).unwrap_or(0);
            self.play(
                Bus::Voice,
                ch + 8 * i as i32,
                n,
                Playing {
                    flags: flags & !1,
                    volume,
                    pan,
                    ..Default::default()
                },
                fade,
            );
        }
        true
    }

    /// Pan that follows the speaker's picture, in 1/100 dB.
    pub(super) fn voice_pan(&self, name: &str, flags: i32) -> Option<i32> {
        if self.system.autopan == 0 || flags & 0x80 != 0 {
            return None;
        }
        let (i, by_column, _) = self
            .state
            .pan
            .iter()
            .find(|p| !p.2.is_empty() && starts_with(name, p.2.as_bytes()))?;
        let x = if *by_column {
            match i {
                ..0 => -column(1),
                0..=20 => column(*i),
                _ => width() as i32 + column(1),
            }
        } else {
            let s = self.state.sprites.get(i)?;
            s.x + s.ox + (s.act.x + s.anim_off.x) as i32 + self.cell_size(s)?.0 / 2
        };
        Some(pan_at(x, self.system.pan_range))
    }

    /// Moves voices with their speakers and holds background voices while the same speaker talks.
    pub(super) fn follow_voices(&mut self) {
        let now = self.state.now;
        let live: Vec<(i32, String, i32, i32)> = self
            .state
            .sounds
            .iter()
            .filter(|(k, p)| k.0 == Bus::Voice && p.until > now)
            .map(|(k, p)| (k.1, p.name.clone(), p.flags, p.pan))
            .collect();
        for (ch, name, flags, old) in &live {
            let Some(pan) = self.voice_pan(name, *flags).filter(|p| p != old) else {
                continue;
            };
            if let Some(p) = self.state.sounds.get_mut(&(Bus::Voice, *ch)) {
                p.pan = pan
            }
            self.events.push(Event::Pan {
                bus: Bus::Voice,
                ch: *ch,
                pan,
            });
        }
        let auto: Vec<(i32, bool)> = self
            .state
            .bgv_auto
            .iter()
            .map(|(ch, n)| (*ch, live.iter().any(|v| starts_with(&v.1, n.as_bytes()))))
            .collect();
        for (ch, talking) in auto {
            if self.state.bgv_held.contains(&ch) != talking {
                self.pause(Bus::Bgv, ch, talking, if talking { 100 } else { 1000 });
                if talking {
                    self.state.bgv_held.push(ch)
                } else {
                    self.state.bgv_held.retain(|c| *c != ch)
                }
            }
        }
    }

    pub(super) fn set_volume(&mut self, i: usize) {
        let [v] = self.args();
        self.system.volumes[i] = v.clamp(0, 100) * 100;
        self.push_volumes();
    }

    pub(super) fn get_volume(&mut self, i: usize) {
        let v = self.system.volumes[i] / 100;
        self.ret(v)
    }

    pub(super) fn speaker_slot(&mut self, i: i32) -> Option<&mut (i32, i32, i32, [u8; 16])> {
        if i == -1 {
            Some(&mut self.system.voices[ANY_VOICE])
        } else {
            self.system.voices[..ANY_VOICE].get_mut(i as usize)
        }
    }
}
