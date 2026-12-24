//! Movies: MPEG-1 streams decoded on their own thread, a few pictures ahead.
use crate::{
    mpeg::{Demux, Section, Video},
    scene::{height, width},
    storage::Location,
};
use std::{
    fs::File,
    sync::mpsc::{Receiver, sync_channel},
};

/// A movie file or the part of an archive that holds one.
#[derive(Clone, Debug, PartialEq)]
pub struct MovieInput {
    pub place: Location,
    pub start: u64,
    pub len: u64,
}

impl MovieInput {
    pub fn file(place: Location) -> std::io::Result<Self> {
        let len = place.open()?.metadata()?.len();
        Ok(Self { place, start: 0, len })
    }
    pub fn open(&self) -> std::io::Result<Section<File>> {
        Section::new(self.place.open()?, self.start, self.len)
    }
    /// The MPEG audio stream, empty for silent movies.
    pub fn audio(&self) -> std::io::Result<Vec<u8>> {
        let mut d = Demux::new(self.open()?, false);
        let mut v = vec![];
        while d.read_into(&mut v) {}
        Ok(v)
    }
}

pub struct Movie {
    pictures: Receiver<Vec<u8>>,
    pub frame: Vec<u8>,
    pub size: (u32, u32),
    /// Pictures per 1000 seconds.
    rate: u64,
    shown: Option<u64>,
    pub start: u64,
    pub ended: bool,
    paused: Option<u64>,
}

impl Movie {
    /// `fill` stretches the pictures to the whole screen; otherwise they keep their own size.
    pub fn open(input: &MovieInput, now: u64, looped: bool, fill: bool) -> std::io::Result<Self> {
        let mut video = Video::new(input.open()?);
        let first = video.next_picture().ok_or(std::io::ErrorKind::InvalidData)?;
        let (w, h) = if fill {
            (width() as usize, height() as usize)
        } else {
            (first.width, first.height)
        };
        let frame = first.to_bgrx(w, h);
        let rate = video.rate as u64;
        let (tx, rx) = sync_channel(4);
        let _ = tx.send(frame);
        std::thread::spawn(move || {
            loop {
                while let Some(p) = video.next_picture() {
                    if tx.send(p.to_bgrx(w, h)).is_err() {
                        return;
                    }
                }
                if !looped || !video.rewind() {
                    return;
                }
            }
        });
        Ok(Self {
            pictures: rx,
            frame: vec![],
            size: (w as u32, h as u32),
            rate,
            shown: None,
            start: now,
            ended: false,
            paused: None,
        })
    }
    pub fn pause(&mut self, on: bool, now: u64) {
        match (self.paused, on) {
            (None, true) => self.paused = Some(now),
            (Some(t), false) => {
                self.start += now.saturating_sub(t);
                self.paused = None
            }
            _ => {}
        }
    }
    /// Decodes up to the picture due at `now`. Returns true when the picture changed.
    pub fn advance(&mut self, now: u64) -> bool {
        let now = self.paused.unwrap_or(now);
        let want = now.saturating_sub(self.start) * self.rate / 1_000_000;
        let mut changed = false;
        while !self.ended && self.shown.is_none_or(|s| s < want) {
            match self.pictures.recv() {
                Ok(f) => {
                    self.frame = f;
                    self.shown = Some(self.shown.map_or(0, |s| s + 1));
                    changed = true
                }
                Err(_) => self.ended = true,
            }
        }
        changed
    }
}
