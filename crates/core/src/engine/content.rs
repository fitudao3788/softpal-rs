//! Texts, names and data files of the game.
use super::*;

pub(super) fn starts_with(name: &str, prefix: &[u8]) -> bool {
    name.as_bytes()
        .get(..prefix.len())
        .is_some_and(|n| n.eq_ignore_ascii_case(prefix))
}

impl Engine {
    // ---- strings, names -------------------------------------------------------------------
    pub(super) fn text(&self, id: i32) -> Vec<u8> {
        if id == NONE || id < 0 {
            return vec![];
        }
        if id & STR != 0 {
            return self
                .state
                .strings
                .get((id & 0xffff) as usize)
                .cloned()
                .unwrap_or_default();
        }
        self.tables
            .text_at(id as u32)
            .map(<[u8]>::to_vec)
            .unwrap_or_default()
    }

    /// Many functions accept either a file id or a string buffer.
    pub(super) fn name(&self, id: i32) -> String {
        if id == NONE || id < 0 {
            return String::new();
        }
        if id & STR != 0 {
            return sjis(&self.text(id)).to_uppercase();
        }
        self.tables.file(id as u32).unwrap_or_default()
    }

    pub(super) fn name_bytes(&self, id: i32) -> Vec<u8> {
        if id & STR != 0 && id > 0 {
            self.text(id)
        } else {
            encoding_rs::SHIFT_JIS.encode(&self.name(id)).0.into_owned()
        }
    }

    pub(super) fn set_string(&mut self, id: i32, mut bytes: Vec<u8>) {
        bytes.truncate(254);
        if id > 0
            && id & STR != 0
            && let Some(s) = self.state.strings.get_mut((id & 0xffff) as usize)
        {
            *s = bytes
        }
    }

    pub(super) fn file_id(&self, id: i32) -> Option<usize> {
        if id == NONE || id < 0 {
            return None;
        }
        if id & STR == 0 {
            return Some(id as usize);
        }
        let n = self.name(id);
        // The table is sorted, but contains case variants: a linear probe on bytes is still < 0.1 ms.
        let bytes = n.as_bytes();
        self.tables.files[16..]
            .as_chunks::<32>()
            .0
            .iter()
            .position(|e| until_nul(e).eq_ignore_ascii_case(bytes))
    }

    pub(super) fn mark(&mut self, id: i32) {
        // The first use sets "seen" and "new".
        self.set_access(id, |f| if f == 0 { 3 } else { f | 1 });
    }

    pub(super) fn access(&self, id: i32) -> u8 {
        match self.file_id(id) {
            Some(i) => self.system.access.get(i / 4).map_or(0, |b| b >> (i % 4 * 2) & 3),
            None => {
                let n = self.name(id);
                self.extra_access.iter().find(|e| e.0 == n).map_or(0, |e| e.1)
            }
        }
    }

    pub(super) fn set_access(&mut self, id: i32, change: impl Fn(u8) -> u8) {
        if id == NONE || id < 0 {
            return;
        }
        if let Some(i) = self.file_id(id) {
            if let Some(b) = self.system.access.get_mut(i / 4) {
                let s = i % 4 * 2;
                *b = *b & !(3 << s) | (change(*b >> s & 3) & 3) << s
            }
            return;
        }
        let name = self.name(id);
        if name.is_empty() || name.len() > 31 {
            return;
        }
        match self.extra_access.iter_mut().find(|e| e.0 == name) {
            Some(e) => e.1 = change(e.1) & 3,
            None => {
                let v = change(0) & 3;
                if v != 0 {
                    self.extra_access.push((name, v))
                }
            }
        }
    }

    /// Whether a jump to the next choice has to end at this message: it stops at unread text unless told otherwise.
    pub(super) fn stops_at_unread(&mut self) -> bool {
        if self.state.scene_skip != Some(0) {
            return false;
        }
        let [voice, name, text] = self.args();
        for v in [text, name, voice] {
            self.state.vm.push(v)
        }
        let bit = self
            .tables
            .text_id(text as u32)
            .filter(|_| text >= 0 && text & STR == 0)
            .map(|i| i as usize);
        bit.and_then(|i| self.system.read.get(i / 8).map(|b| b >> (i % 8) & 1 == 0))
            .unwrap_or(false)
    }

    /// Notes that a text was displayed and returns whether it had been before.
    pub(super) fn mark_read(&mut self, text: i32) -> bool {
        let Some(i) = self
            .tables
            .text_id(text as u32)
            .filter(|_| text >= 0 && text & STR == 0)
        else {
            return false;
        };
        let Some(b) = self.system.read.get_mut(i as usize / 8) else {
            return false;
        };
        let seen = *b >> (i % 8) & 1 != 0;
        *b |= 1 << (i % 8);
        seen
    }

    /// Expands `&[f0]`-style variables, full-width number escapes and the player's name (`/n`).
    pub(super) fn expand(&self, text: &[u8]) -> Vec<u8> {
        let (mut o, mut i) = (Vec::new(), 0);
        while i < text.len() {
            let byte = text[i];
            if matches!(byte, 0x81..=0x9f | 0xe0..=0xfc) && i + 1 < text.len() {
                o.extend(&text[i..i + 2]);
                i += 2;
                continue;
            }
            if text[i..].starts_with(b"/n") {
                o.extend(&self.ext.player);
                i += 2;
                continue;
            }
            if byte == b'&'
                && text.get(i + 1) == Some(&b'[')
                && let Some(end) = text[i..].iter().position(|&c| c == b']')
            {
                let n = number(&text[(i + 3).min(i + end)..i + end]);
                let v = match text[i + 2] {
                    b'f' => self.state.vm.work(n),
                    b'm' => self.state.vm.global(n),
                    _ => self.state.vm.array_get(n),
                };
                let s: String = v
                    .to_string()
                    .chars()
                    .map(|c| {
                        if c == '-' {
                            '－'
                        } else {
                            char::from_u32(c as u32 + 0xfee0).unwrap()
                        }
                    })
                    .collect();
                o.extend(encoding_rs::SHIFT_JIS.encode(&s).0.iter());
                i += end + 1;
                continue;
            }
            o.push(byte);
            i += 1;
        }
        o
    }

    pub(super) fn file(&mut self, h: i32) -> Option<&mut CsvFile> {
        self.state.files.get_mut(usize::try_from(h - 1).ok()?)?.as_mut()
    }

    pub(super) fn file_exists(&self, n: &str) -> bool {
        self.assets
            .find(n, &["PGD", "TGA", "BMP", "OGG", "MPG", "ANI", "CSV", "MIX"])
            .is_some()
    }

    pub(super) fn ini_get(&self, section: i32, key: i32, file: i32) -> Option<String> {
        let (a, b) = (
            sjis(&self.text(section)).to_ascii_lowercase(),
            sjis(&self.text(key)).to_ascii_lowercase(),
        );
        if let Some(v) = self
            .written_ini(file)
            .and_then(|m| m.get(&(a.clone(), b.clone())).cloned())
        {
            return Some(v);
        }
        self.ini
            .get(&(a.clone(), b.clone()))
            .or_else(|| self.ini.get(&(b, a)))
            .cloned()
    }
}
