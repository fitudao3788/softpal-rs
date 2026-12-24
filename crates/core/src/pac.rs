//! Archives. `PAC ` files have a 0x804 byte header followed by 40-byte entries; older ones only start
//! with the number of entries and keep the table at 0x3fe.
use crate::{
    font::{Font, Fonts},
    storage::{Disk, Folder, Location},
};
use memmap2::Mmap;
use std::{collections::HashMap, io, path::Path, sync::Arc};

const TABLE: usize = 0x804;
/// Extensions of game data that may lie next to the archives.
const LOOSE: &[&str] = &[
    "pgd", "tga", "bmp", "ogg", "ani", "csv", "mix", "dat", "src", "ini", "txt", "mpg",
];
const ENTRY: usize = 40;
const OLD_TABLE: usize = 0x3fe;

pub fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
pub fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}

pub struct Pac {
    place: Location,
    map: Mmap,
    index: HashMap<String, (usize, usize)>,
}

fn bad(m: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, m.to_string())
}

impl Pac {
    pub fn open(place: Location) -> io::Result<Self> {
        let file = place.open()?;
        // SAFETY: the archive is opened read-only and game data is not modified while running.
        let map = unsafe { Mmap::map(&file)? };
        let index = parse_index(&map)?;
        Ok(Self { place, map, index })
    }
    pub fn get(&self, name: &str) -> Option<&[u8]> {
        let &(o, s) = self.index.get(&name.to_ascii_uppercase())?;
        Some(&self.map[o..o + s])
    }
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.index.keys().map(String::as_str)
    }
}

fn parse_index(bytes: &[u8]) -> io::Result<HashMap<String, (usize, usize)>> {
    if bytes.get(..4) != Some(b"PAC ") {
        return [16, 32]
            .into_iter()
            .find_map(|n| old_index(bytes, n))
            .ok_or_else(|| bad("not a PAC archive"));
    }
    let n = u32_at(bytes, 8).ok_or_else(|| bad("truncated"))? as usize;
    let table = n
        .checked_mul(ENTRY)
        .and_then(|l| bytes.get(TABLE..TABLE.checked_add(l)?))
        .ok_or_else(|| bad("truncated index"))?;
    let mut index = HashMap::with_capacity(n);
    for e in table.as_chunks::<ENTRY>().0 {
        let end = e[..32].iter().position(|&c| c == 0).unwrap_or(32);
        let name = encoding_rs::SHIFT_JIS.decode(&e[..end]).0.to_ascii_uppercase();
        let size = u32_at(e, 32).unwrap() as usize;
        let off = u32_at(e, 36).unwrap() as usize;
        if off.checked_add(size).is_none_or(|x| x > bytes.len()) {
            return Err(bad("entry outside archive"));
        }
        index.insert(name, (off, size));
    }
    Ok(index)
}

/// Table of the older format with names of `len` bytes. The data has to start right behind it.
fn old_index(bytes: &[u8], len: usize) -> Option<HashMap<String, (usize, usize)>> {
    let n = u16_at(bytes, 0).filter(|n| *n > 0)? as usize;
    let end = OLD_TABLE + n * (len + 8);
    let mut index = HashMap::with_capacity(n);
    for (i, e) in bytes.get(OLD_TABLE..end)?.chunks_exact(len + 8).enumerate() {
        let (size, off) = (u32_at(e, len)? as usize, u32_at(e, len + 4)? as usize);
        let name = &e[..e[..len].iter().position(|&c| c == 0).unwrap_or(len)];
        if i == 0 && off != end || off < end || off.checked_add(size)? > bytes.len() || name.is_empty() {
            return None;
        }
        index.insert(
            encoding_rs::SHIFT_JIS.decode(name).0.to_ascii_uppercase(),
            (off, size),
        );
    }
    Some(index)
}

/// All archives plus loose files, searched the way the game does.
pub struct Assets {
    pacs: Vec<(String, Pac)>,
    /// Files outside of archives, by upper-case name.
    loose: HashMap<String, (Location, Mmap)>,
    pub fonts: Fonts,
}

impl Assets {
    pub fn open(dir: &Path) -> io::Result<Self> {
        Self::from_folder(&(Arc::new(Disk(dir.to_path_buf())) as _))
    }
    pub fn from_folder(game: &Arc<dyn Folder>) -> io::Result<Self> {
        let mut pacs = Vec::new();
        let items = game.items()?;
        for item in &items {
            if let Some((stem, "pac")) = item.name.to_ascii_lowercase().rsplit_once('.') {
                let place = Location {
                    folder: game.clone(),
                    name: item.name.clone(),
                };
                pacs.push((stem.to_string(), Pac::open(place)?));
            }
        }
        pacs.sort_by(|a, b| a.0.cmp(&b.0));
        let mut loose = HashMap::new();
        let data = game.inside("data");
        let more = if items
            .iter()
            .any(|i| i.is_folder && i.name.eq_ignore_ascii_case("data"))
        {
            data.items().unwrap_or_default()
        } else {
            vec![]
        };
        for (folder, items) in [(game, items), (&data, more)] {
            for item in items {
                let Some((_, extension)) = item.name.rsplit_once('.') else {
                    continue;
                };
                if item.is_folder || !LOOSE.iter().any(|l| extension.eq_ignore_ascii_case(l)) {
                    continue;
                }
                let place = Location {
                    folder: folder.clone(),
                    name: item.name,
                };
                let file = place.open()?;
                if file.metadata()?.len() == 0 {
                    continue;
                }
                // SAFETY: as for archives, the game folder is not modified while the program runs.
                let m = unsafe { Mmap::map(&file)? };
                loose.entry(place.name.to_uppercase()).or_insert((place, m));
            }
        }
        if pacs.is_empty() && !loose.contains_key("SCRIPT.SRC") {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no .pac archives in folder",
            ));
        }
        Ok(Self {
            pacs,
            loose,
            fonts: Fonts::default(),
        })
    }
    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.pacs.iter().find_map(|(_, p)| p.get(name)).or_else(|| {
            if self.loose.is_empty() {
                None
            } else {
                self.loose.get(&name.to_uppercase()).map(|l| &*l.1)
            }
        })
    }
    pub fn load_font(&mut self, name: &str) -> bool {
        let mut f = std::mem::take(&mut self.fonts);
        let ok = f.load(self, name);
        self.fonts = f;
        ok
    }
    pub fn load_symbols(&mut self, name: &str) {
        let mut f = std::mem::take(&mut self.fonts);
        f.load_symbols(self, name);
        self.fonts = f;
    }
    pub fn font(&self, kind: i32) -> Option<Font<'_>> {
        self.fonts.get(self, kind)
    }
    /// Archive, offset and size of an entry, for readers that stream it.
    pub fn locate(&self, name: &str) -> Option<(&Location, u64, u64)> {
        let name = name.to_ascii_uppercase();
        self.pacs
            .iter()
            .find_map(|(_, p)| p.index.get(&name).map(|(o, s)| (&p.place, *o as u64, *s as u64)))
            .or_else(|| self.loose.get(&name).map(|(p, m)| (p, 0, m.len() as u64)))
    }
    pub fn archives(&self) -> impl Iterator<Item = (&str, &Pac)> {
        self.pacs.iter().map(|(n, p)| (n.as_str(), p))
    }
    /// Finds `stem` with any of the extensions (without dot).
    pub fn find(&self, stem: &str, exts: &[&str]) -> Option<(String, &[u8])> {
        if let Some(data) = stem.contains('.').then(|| self.get(stem)).flatten() {
            return Some((stem.to_ascii_uppercase(), data));
        }
        exts.iter().find_map(|x| {
            let n = format!("{stem}.{x}").to_ascii_uppercase();
            self.get(&n).map(|d| (n, d))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(size: u32, off: u32) -> Vec<u8> {
        let mut b = vec![0u8; TABLE + ENTRY + 3];
        b[..4].copy_from_slice(b"PAC ");
        b[8] = 1;
        b[TABLE..TABLE + 5].copy_from_slice(b"A.TXT");
        b[TABLE + 32..TABLE + 36].copy_from_slice(&size.to_le_bytes());
        b[TABLE + 36..TABLE + 40].copy_from_slice(&off.to_le_bytes());
        b
    }
    #[test]
    fn parses() {
        let i = parse_index(&sample(3, (TABLE + ENTRY) as u32)).unwrap();
        assert_eq!(i["A.TXT"], (TABLE + ENTRY, 3));
    }
    #[test]
    fn parses_old_format() {
        for len in [16usize, 32] {
            let end = OLD_TABLE + len + 8;
            let mut b = vec![0u8; end + 3];
            b[0] = 1;
            b[OLD_TABLE..OLD_TABLE + 5].copy_from_slice(b"a.txt");
            b[OLD_TABLE + len] = 3;
            b[OLD_TABLE + len + 4..OLD_TABLE + len + 8].copy_from_slice(&(end as u32).to_le_bytes());
            assert_eq!(parse_index(&b).unwrap()["A.TXT"], (end, 3));
            b[OLD_TABLE + len + 4] ^= 1;
            assert!(parse_index(&b).is_err());
        }
    }
    #[test]
    fn rejects_out_of_range() {
        assert!(parse_index(&sample(4, (TABLE + ENTRY) as u32)).is_err());
        assert!(parse_index(&sample(u32::MAX, u32::MAX)).is_err());
        assert!(parse_index(b"PAC \0\0\0\0\xff\xff\xff\xff").is_err());
    }
}
