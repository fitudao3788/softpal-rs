//! Plays engine events through kira. Without an output device the game stays silent but usable.
use kira::{
    AudioManager, AudioManagerSettings, Decibels, DefaultBackend, Panning, Tween,
    sound::{
        FromFileError, PlaybackState,
        static_sound::{StaticSoundData, StaticSoundHandle},
        streaming::{StreamingSoundData, StreamingSoundHandle},
    },
    track::{TrackBuilder, TrackHandle},
};
use softpal_core::{
    engine::{Bus, Event},
    movie::MovieInput,
    pac::Assets,
};
use std::{
    collections::HashMap,
    io::Cursor,
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

enum Handle {
    Static(StaticSoundHandle),
    Stream(StreamingSoundHandle<FromFileError>),
}
macro_rules! each {
    ($h:expr, $x:ident => $e:expr) => {
        match $h {
            Handle::Static($x) => $e,
            Handle::Stream($x) => $e,
        }
    };
}

pub struct Audio {
    manager: AudioManager<DefaultBackend>,
    tracks: HashMap<Bus, TrackHandle>,
    playing: HashMap<(Bus, i32), Handle>,
    /// Linear gain and pan of each channel, both of which end up in its volume.
    gains: HashMap<(Bus, i32), f32>,
    pans: HashMap<(Bus, i32), i32>,
    /// Fading out after being replaced; kept until silent.
    old: Vec<Handle>,
    movie: Option<StreamingSoundHandle<FromFileError>>,
    /// The movie waits for a panel to go away.
    held: bool,
    pending: Option<(Instant, Receiver<StreamingSoundData<FromFileError>>)>,
}

fn db(v: f32) -> Decibels {
    if v <= 0.001 {
        Decibels::SILENCE
    } else {
        Decibels(20.0 * v.log10())
    }
}
/// kira pans with constant power; DirectSound, for which the game was written, only attenuates the
/// far side by `v`/100 dB. Returns the equivalent position and volume.
fn balance(v: i32, gain: f32) -> (Panning, Decibels) {
    let far = 10f32.powf(-v.abs() as f32 / 1000.0);
    let near = 1.0 / (1.0 + far);
    let p = 2.0 * near - 1.0;
    (
        Panning(if v < 0 { -p } else { p }),
        db(gain / (2.0 * near).sqrt()),
    )
}
fn tween(ms: u32) -> Tween {
    Tween {
        duration: Duration::from_millis(ms.max(10) as u64),
        ..Default::default()
    }
}

impl Audio {
    pub fn new() -> Option<Self> {
        let mut manager = AudioManager::<DefaultBackend>::new(AudioManagerSettings::default())
            .map_err(|error| eprintln!("no audio output: {error}"))
            .ok()?;
        let mut tracks = HashMap::new();
        for b in [Bus::Bgm, Bus::Se, Bus::Voice, Bus::Bgv] {
            tracks.insert(b, manager.add_sub_track(TrackBuilder::new()).ok()?);
        }
        Some(Self {
            manager,
            tracks,
            playing: HashMap::new(),
            gains: HashMap::new(),
            pans: HashMap::new(),
            old: vec![],
            movie: None,
            held: false,
            pending: None,
        })
    }
    pub fn active(&self) -> usize {
        self.playing
            .values()
            .filter(|h| each!(h, h => h.state()) == PlaybackState::Playing)
            .count()
    }
    fn stop(&mut self, k: (Bus, i32), fade: u32) {
        if let Some(mut h) = self.playing.remove(&k) {
            each!(&mut h, h => h.stop(tween(fade)));
            self.old.push(h);
        }
    }
    pub fn handle(&mut self, event: Event, assets: &Assets) {
        match event {
            Event::Play { .. } => self.play(event, assets),
            Event::Stop { bus, ch, fade } => self.stop((bus, ch), fade),
            Event::Pause {
                bus,
                ch,
                paused,
                fade,
            } => {
                let fading = tween(fade);
                for (channel, h) in self
                    .playing
                    .iter_mut()
                    .filter(|(k, _)| k.0 == bus && (ch < 0 || k.1 == ch))
                {
                    let _ = channel;
                    if paused {
                        each!(h, h => h.pause(fading))
                    } else {
                        each!(h, h => h.resume(fading))
                    }
                }
            }
            Event::Pan { bus, ch, pan } => {
                let gain = self.gains.get(&(bus, ch)).copied().unwrap_or(1.0);
                self.pans.insert((bus, ch), pan);
                let (p, v) = balance(pan, gain);
                if let Some(h) = self.playing.get_mut(&(bus, ch)) {
                    each!(h, h => { h.set_panning(p, tween(50)); h.set_volume(v, tween(50)) })
                }
            }
            Event::Gain { bus, ch, gain } => {
                self.gains.insert((bus, ch), gain);
                let (_, v) = balance(self.pans.get(&(bus, ch)).copied().unwrap_or(0), gain);
                if let Some(h) = self.playing.get_mut(&(bus, ch)) {
                    each!(h, h => h.set_volume(v, tween(80)))
                }
            }
            Event::Volume { bus, gain } => {
                if let Some(t) = self.tracks.get_mut(&bus) {
                    t.set_volume(db(gain), tween(80))
                }
            }
            Event::MovieAudio(input, looped) => self.movie_audio(input, looped),
            Event::MovieStop => {
                self.pending = None;
                if let Some(mut m) = self.movie.take() {
                    m.stop(tween(50))
                }
            }
            Event::MoviePause(on) => {
                if let Some(m) = &mut self.movie {
                    if on {
                        m.pause(tween(20))
                    } else {
                        m.resume(tween(20))
                    }
                }
            }
            _ => {}
        }
    }
    fn play(&mut self, event: Event, assets: &Assets) {
        let Event::Play {
            bus,
            ch,
            name,
            looped,
            fade,
            volume,
            pan,
            region,
        } = event
        else {
            return;
        };
        self.stop((bus, ch), fade);
        let (Some(sound), Some(track)) = (assets.get(&name), self.tracks.get_mut(&bus)) else {
            return;
        };
        self.gains.insert((bus, ch), volume);
        self.pans.insert((bus, ch), pan);
        let (panning, volume) = balance(pan, volume);
        // The sample rate is in the first Vorbis header, right behind the page header.
        let rate = sound
            .get(40..44)
            .map_or(44100, |r| u32::from_le_bytes(r.try_into().unwrap()))
            .max(1) as f64;
        let looped = looped.then(|| {
            region.map_or(kira::sound::Region::from(0.0..), |(s, e)| {
                (s as f64 / rate..e as f64 / rate).into()
            })
        });
        let src = Cursor::new(sound.to_vec());
        // Long music is streamed; short effects are decoded once.
        macro_rules! start {
            ($data:ident, $handle:ident) => {
                $data::from_cursor(src)
                    .map_err(|e| e.to_string())
                    .and_then(|mut data| {
                        data = data.volume(volume).panning(panning);
                        if fade > 0 {
                            data = data.fade_in_tween(tween(fade))
                        }
                        if let Some(region) = looped {
                            data = data.loop_region(region)
                        }
                        track
                            .play(data)
                            .map(Handle::$handle)
                            .map_err(|e| e.to_string())
                    })
            };
        }
        let played = if matches!(bus, Bus::Bgm | Bus::Bgv) {
            start!(StreamingSoundData, Stream)
        } else {
            start!(StaticSoundData, Static)
        };
        match played {
            Ok(h) => {
                self.playing.insert((bus, ch), h);
            }
            Err(e) => eprintln!("{name}: {e}"),
        }
    }
    fn movie_audio(&mut self, input: MovieInput, looped: bool) {
        let (tx, rx) = channel();
        self.pending = Some((Instant::now(), rx));
        std::thread::spawn(move || {
            let Ok(a) = input.audio() else { return };
            if a.is_empty() {
                return;
            }
            match StreamingSoundData::from_cursor(Cursor::new(a)) {
                Ok(d) => {
                    let _ = tx.send(if looped { d.loop_region(0.0..) } else { d });
                }
                Err(e) => eprintln!("movie sound: {e}"),
            }
        });
    }
    /// Silences everything while the player cannot be seen, or lets it go on.
    pub fn rest(&mut self, on: bool) {
        for track in self.tracks.values_mut() {
            if on {
                track.pause(tween(0))
            } else {
                track.resume(tween(0))
            }
        }
        self.hold_movie(on)
    }
    /// Stops the sound of a movie that is playing, or lets it go on, along with its picture.
    pub fn hold_movie(&mut self, on: bool) {
        let Some(m) = &mut self.movie else { return };
        if on && m.state() == PlaybackState::Playing {
            self.held = true;
            m.pause(tween(20))
        } else if !on && std::mem::take(&mut self.held) {
            m.resume(tween(20))
        }
    }
    /// Per-frame housekeeping: starts movie sound in sync and drops finished sounds.
    pub fn update(&mut self) {
        if let Some((start, rx)) = &self.pending
            && let Ok(d) = rx.try_recv()
        {
            let d = d.start_position(start.elapsed().as_secs_f64());
            self.pending = None;
            self.movie = self.manager.play(d).ok();
        }
        self.old
            .retain(|h| each!(h, h => h.state()) != PlaybackState::Stopped);
        self.playing
            .retain(|_, h| each!(h, h => h.state()) != PlaybackState::Stopped);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn balance_attenuates_only_the_far_side() {
        for v in [-1000, 0, 300, 1000] {
            let (p, d) = balance(v, 0.5);
            let f = kira::Frame {
                left: 1.0,
                right: 1.0,
            }
            .panned(p)
                * d.as_amplitude();
            let far = 0.5 * 10f32.powf(-v.abs() as f32 / 2000.0);
            let e = if v < 0 { (0.5, far) } else { (far, 0.5) };
            assert!(
                (f.left - e.0).abs() < 1e-3 && (f.right - e.1).abs() < 1e-3,
                "{v} {f:?}"
            );
        }
    }
    #[test]
    #[ignore = "needs game data"]
    fn movie_sound_decodes() {
        let dir = std::path::PathBuf::from(std::env::var_os("SOFTPAL_GAME").expect("SOFTPAL_GAME"));
        let a = Assets::open(&dir).unwrap();
        for (n, secs) in [("LOGIN", 5.0), ("LOGOUT", 5.0), ("OPENING", 101.8)] {
            let (p, start, len) = a.locate(&format!("{n}.MPG")).unwrap();
            let b = MovieInput {
                place: p.clone(),
                start,
                len,
            }
            .audio()
            .unwrap();
            let d = StaticSoundData::from_cursor(Cursor::new(b)).unwrap();
            let peak = d
                .frames
                .iter()
                .fold(0f32, |m, f| m.max(f.left.abs()).max(f.right.abs()));
            println!("{n}: {:?} at {} Hz, peak {peak}", d.duration(), d.sample_rate);
            assert!((d.duration().as_secs_f64() - secs).abs() < 0.5 && peak > 0.05 && peak < 1.5);
        }
    }
    use rayon::prelude::*;
    /// `SOFTPAL_GAME=<dir> cargo test --release -- --ignored`: every sound must decode.
    #[test]
    #[ignore = "needs game data"]
    fn all_sounds_decode() {
        let dir = std::path::PathBuf::from(std::env::var_os("SOFTPAL_GAME").expect("SOFTPAL_GAME"));
        for (n, every) in [("bgm", 1), ("bgv", 1), ("se", 1), ("voice", 10)] {
            let p = softpal_core::pac::Pac::open(softpal_core::storage::Location {
                folder: std::sync::Arc::new(softpal_core::storage::Disk(dir.clone())),
                name: format!("{n}.pac"),
            })
            .unwrap();
            let names: Vec<String> = p
                .names()
                .filter(|n| n.ends_with(".OGG"))
                .step_by(every)
                .map(|n| n.to_string())
                .collect();
            let bad: Vec<String> = names
                .par_iter()
                .filter_map(|f| {
                    StaticSoundData::from_cursor(Cursor::new(p.get(f)?.to_vec()))
                        .err()
                        .map(|e| format!("{f}: {e}"))
                })
                .collect();
            println!(
                "{n}: {} files, {} bad {:?}",
                names.len(),
                bad.len(),
                bad.iter().take(3).collect::<Vec<_>>()
            );
            assert!(bad.is_empty() && !names.is_empty());
        }
    }
}
