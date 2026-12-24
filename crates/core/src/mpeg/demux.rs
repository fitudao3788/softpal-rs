//! Takes the streams out of the container.
use super::*;

// ---- program stream -----------------------------------------------------------------------
/// Yields the payload of the packets of one elementary stream.
pub struct Demux<R> {
    pub(super) reader: BufReader<R>,
    pub(super) video: bool,
    pub(super) left: u64,
}

pub trait Input: Read + Seek + Send {}

impl<T: Read + Seek + Send> Input for T {}

/// A part of a file, seekable within itself.
pub struct Section<R> {
    pub(super) reader: Take<R>,
    pub(super) start: u64,
    pub(super) len: u64,
}

impl<R: Read + Seek> Section<R> {
    pub fn new(mut r: R, start: u64, len: u64) -> std::io::Result<Self> {
        r.seek(SeekFrom::Start(start))?;
        Ok(Self {
            reader: r.take(len),
            start,
            len,
        })
    }
}

impl<R: Read> Read for Section<R> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.reader.read(b)
    }
}

impl<R: Read + Seek> Seek for Section<R> {
    fn seek(&mut self, p: SeekFrom) -> std::io::Result<u64> {
        let at = self.len - self.reader.limit();
        let to = match p {
            SeekFrom::Start(n) => n as i64,
            SeekFrom::Current(n) => at as i64 + n,
            SeekFrom::End(n) => self.len as i64 + n,
        };
        let to = u64::try_from(to)
            .map_err(|_| std::io::ErrorKind::InvalidInput)?
            .min(self.len);
        self.reader.get_mut().seek(SeekFrom::Start(self.start + to))?;
        self.reader.set_limit(self.len - to);
        Ok(to)
    }
}

impl<R: Read + Seek> Demux<R> {
    pub fn new(r: R, video: bool) -> Self {
        Self {
            reader: BufReader::with_capacity(1 << 16, r),
            video,
            left: 0,
        }
    }
    pub fn rewind(&mut self) -> bool {
        self.left = 0;
        self.reader.seek(SeekFrom::Start(0)).is_ok()
    }
    pub(super) fn byte(&mut self) -> Option<u8> {
        let mut b = [0];
        self.reader.read_exact(&mut b).ok()?;
        Some(b[0])
    }
    pub(super) fn skip(&mut self, n: i64) -> Option<()> {
        self.reader.seek_relative(n).ok()
    }
    /// Finds the next packet of the wanted stream and leaves the reader at its payload.
    pub(super) fn packet(&mut self) -> Option<()> {
        loop {
            let mut zeros = 0;
            let id = loop {
                match self.byte()? {
                    0 => zeros += 1,
                    1 if zeros >= 2 => break self.byte()?,
                    _ => zeros = 0,
                }
            };
            match id {
                0xb9 => continue,
                0xba => {
                    if self.byte()? >> 6 == 1 {
                        self.skip(8)?;
                        let n = self.byte()? & 7;
                        self.skip(n as i64)?
                    } else {
                        self.skip(7)?
                    }
                    continue;
                }
                0xbb.. => {}
                _ => continue,
            }
            let mut length = (self.byte()? as i64) << 8 | self.byte()? as i64;
            if (id & 0xf0 == 0xe0) != self.video || (id & 0xe0 == 0xc0) == self.video {
                self.skip(length)?;
                continue;
            }
            let mut byte = self.byte()?;
            length -= 1;
            while byte == 0xff && length > 0 {
                byte = self.byte()?;
                length -= 1
            }
            if byte >> 6 == 2 {
                self.byte()?;
                let h = self.byte()? as i64;
                self.skip(h)?;
                length -= 2 + h;
            } else {
                if byte >> 6 == 1 {
                    self.byte()?;
                    byte = self.byte()?;
                    length -= 2
                }
                let h = match byte >> 4 {
                    2 => 4,
                    3 => 9,
                    _ => 0,
                };
                self.skip(h)?;
                length -= h;
            }
            if length > 0 {
                self.left = length as u64;
                return Some(());
            }
        }
    }
    /// Appends the next piece of the stream; false at the end.
    pub fn read_into(&mut self, out: &mut Vec<u8>) -> bool {
        if self.left == 0 && self.packet().is_none() {
            return false;
        }
        let n = std::mem::take(&mut self.left);
        matches!(self.reader.by_ref().take(n).read_to_end(out), Ok(k) if k > 0)
    }
}
