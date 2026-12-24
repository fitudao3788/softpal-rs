//! Tables that accompany the compiled script.
use crate::{
    crypt,
    pac::{Assets, u32_at},
};

pub struct Tables {
    pub code: Vec<u32>,
    pub text: Vec<u8>,
    pub files: Vec<u8>,
    pub mem: Vec<i32>,
    pub points: Vec<u32>,
}

fn words(b: &[u8]) -> Vec<u32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect()
}

/// Lossy decode of a NUL terminated Shift_JIS string.
pub fn sjis(b: &[u8]) -> String {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    encoding_rs::SHIFT_JIS
        .decode_without_bom_handling(&b[..n])
        .0
        .into_owned()
}

impl Tables {
    pub fn load(a: &Assets) -> Result<Self, String> {
        let get = |n: &str| {
            a.get(n)
                .map(<[u8]>::to_vec)
                .ok_or_else(|| format!("{n} not found"))
        };
        let dec = |n: &str| {
            get(n).map(|mut v| {
                crypt::decrypt(&mut v);
                v
            })
        };
        let src = get("SCRIPT.SRC")?;
        if !src.starts_with(b"Sv") || src.len() < 12 {
            return Err("SCRIPT.SRC is not a script of this engine".into());
        }
        if &src[..4] != b"Sv20" {
            eprintln!("script version {} is untested, expect problems", sjis(&src[..4]))
        }
        let files = dec("FILE.DAT")?;
        if files.len() < 16 {
            return Err("FILE.DAT is damaged".into());
        }
        Ok(Self {
            code: words(&src),
            text: dec("TEXT.DAT")?,
            files,
            mem: words(&dec("MEM.DAT")?).into_iter().map(|x| x as i32).collect(),
            points: words(&dec("POINT.DAT")?),
        })
    }
    /// Entry point as a byte offset into the script.
    pub fn entry(&self) -> u32 {
        self.code[2]
    }
    /// Text entries are `u32 id` + NUL terminated string, addressed by byte offset.
    pub fn text_at(&self, off: u32) -> Option<&[u8]> {
        let b = self.text.get(off as usize + 4..)?;
        Some(&b[..b.iter().position(|&c| c == 0)?])
    }
    pub fn text_id(&self, off: u32) -> Option<u32> {
        u32_at(&self.text, off as usize)
    }
    /// Labels are indexed from the end of the table, 1 based. Returns a byte offset.
    pub fn label(&self, id: i32) -> Option<u32> {
        if id == 0 {
            return Some(12);
        }
        let i = self.points.len().checked_sub(usize::try_from(id).ok()?)?;
        (i >= 4).then(|| self.points[i] + 12)
    }
    /// Inverse of `label` for the value stored in the table (relative to the first instruction).
    pub fn label_id(&self, raw: u32) -> i32 {
        if raw == 0 {
            return 0;
        }
        self.points
            .iter()
            .skip(4)
            .rposition(|p| *p == raw)
            .map_or(0, |i| (self.points.len() - 4 - i) as i32)
    }
    pub fn file(&self, id: u32) -> Option<String> {
        let o = 16 + id as usize * 32;
        self.files.get(o..o + 32).map(sjis)
    }
}
