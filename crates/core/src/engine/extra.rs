//! State outside of the saves: the player's name, the keys as the script sees them, and settings files.
use super::*;

pub(super) fn is_page(s: &str) -> bool {
    let rest = s.strip_prefix("http://").or_else(|| s.strip_prefix("https://"));
    rest.is_some_and(|r| {
        r.starts_with(|c: char| c.is_ascii_alphanumeric())
            && r.bytes()
                .all(|c| c.is_ascii_graphic() && !b"\"'<>\\^`{|}".contains(&c))
    })
}

/// Settings that belong to the running program rather than to a saved state.
pub(super) struct Extra {
    /// Name entered by the player, and whether it differs from the default.
    pub player: Vec<u8>,
    pub renamed: bool,
    pub entry: Option<Entry>,
    /// Text colours by speaker.
    pub colors: [Option<(Vec<u8>, u32, u32)>; 16],
    /// Choice taken last.
    pub chosen: i32,
    /// Keys pressed and released in this frame, down, and pressed since the script last asked.
    pub(super) push: u32,
    pub(super) pull: u32,
    pub(super) on: u32,
    pub(super) sum: u32,
    /// Keys that are down, and those held for long enough to repeat.
    pub(super) down: u32,
    pub(super) held_key: (u32, u64),
    pub(super) repeat: u32,
    /// Keys hidden from the script: down, pressed.
    pub(super) cancel: (u32, u32),
    /// Effects by name prefix: enabled, volume.
    pub effects: BTreeMap<i32, (bool, i32, String)>,
    /// Aspect mode, whether it moves positions, window may be resized.
    pub(super) aspect: (i32, i32),
    pub(super) resizable: i32,
    pub(super) debug_window: i32,
    pub(super) inis: HashMap<String, HashMap<(String, String), String>>,
    pub monitor: (i32, i32),
    pub window_at: (i32, i32),
}

impl Default for Extra {
    fn default() -> Self {
        Self {
            player: vec![],
            renamed: false,
            entry: None,
            colors: Default::default(),
            chosen: -1,
            push: 0,
            pull: 0,
            on: 0,
            sum: 0,
            down: 0,
            held_key: (0, 0),
            repeat: 0,
            cancel: (0, 0),
            effects: BTreeMap::new(),
            aspect: (0, 0),
            resizable: 1,
            debug_window: 0,
            inis: HashMap::new(),
            monitor: (1920, 1080),
            window_at: (0, 0),
        }
    }
}

/// A line of text being typed.
#[derive(Clone)]
pub(super) struct Entry {
    pub(super) text: String,
    pub(super) max: usize,
    pub(super) rect: [i32; 4],
    pub(super) size: i32,
    pub(super) checked: bool,
}

/// Names consist of full-width characters and are not blank.
pub(super) fn valid_name(text: &[u8]) -> bool {
    !text.is_empty()
        && text.len() <= 32
        && crate::font::codes(text).all(|c| c > 0xff)
        && crate::font::codes(text).any(|c| c != 0x8140)
}

pub(super) fn encode(s: &str) -> Vec<u8> {
    encoding_rs::SHIFT_JIS.encode(s).0.into_owned()
}

/// Windows virtual key codes to key bits.
pub(super) fn vk_bit(vk: i32) -> u32 {
    match vk {
        0x70..=0x7b => keys::F1 << (vk - 0x70),
        _ => [
            (1, keys::LEFT_BUTTON),
            (2, keys::RIGHT_BUTTON),
            (4, keys::MIDDLE_BUTTON),
            (9, keys::TAB),
            (0x0d, keys::ENTER),
            (0x10, keys::SHIFT),
            (0x11, keys::CTRL),
            (0x12, keys::ALT),
            (0x1b, keys::ESC),
            (0x20, keys::SPACE),
            (0x25, keys::LEFT),
            (0x26, keys::UP),
            (0x27, keys::RIGHT),
            (0x28, keys::DOWN),
            (0x4e, keys::N),
            (0x59, keys::Y),
        ]
        .iter()
        .find(|k| k.0 == vk)
        .map_or(0, |k| k.1),
    }
}

/// Sets one key of an INI file, keeping everything else as it is.
pub(super) fn ini_set(old: &[u8], section: &[u8], key: &[u8], value: &[u8]) -> Vec<u8> {
    let mut lines: Vec<Vec<u8>> = old
        .split(|c| *c == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l).to_vec())
        .collect();
    while lines.last().is_some_and(Vec::is_empty) {
        lines.pop();
    }
    let entry = [key, b"=", value].concat();
    let head = |l: &[u8]| {
        l.trim_ascii()
            .strip_prefix(b"[")
            .and_then(|l| l.split(|c| *c == b']').next())
            .map(<[u8]>::to_vec)
    };
    match lines
        .iter()
        .position(|l| head(l).is_some_and(|h| h.eq_ignore_ascii_case(section)))
    {
        None => lines.extend([[b"[", section, b"]"].concat(), entry]),
        Some(s) => {
            let end = lines[s + 1..]
                .iter()
                .position(|l| head(l).is_some())
                .map_or(lines.len(), |e| s + 1 + e);
            match lines[s + 1..end].iter().position(|l| {
                l.split(|c| *c == b'=')
                    .next()
                    .is_some_and(|k| k.len() < l.len() && k.trim_ascii().eq_ignore_ascii_case(key))
            }) {
                Some(i) => lines[s + 1 + i] = entry,
                None => lines.insert(end, entry),
            }
        }
    }
    lines.push(vec![]);
    lines.join(&b"\r\n"[..])
}

impl Engine {
    pub fn player_name(&self) -> String {
        sjis(&self.ext.player)
    }

    /// Monitor size and window position, for scripts that ask.
    pub fn set_desktop(&mut self, monitor: (i32, i32), window: (i32, i32)) {
        (self.ext.monitor, self.ext.window_at) = (monitor, window)
    }

    /// Keeps a message for the debug view and prints it while debugging.
    pub fn report(&mut self, line: String) {
        if self.debug {
            eprintln!("[{}] {line}", self.state.now)
        }
        if self.log.len() >= 500 {
            self.log.pop_front();
        }
        self.log.push_back(line);
    }

    /// Derives the key state the script can ask for and feeds typed text to the name entry.
    pub(super) fn keys(&mut self) {
        let (i, x) = (&mut self.input, &mut self.ext);
        let was = x.down;
        // Off the screen the pointer has no place, and its buttons do nothing.
        let (w, h, m) = (width() as i32, height() as i32, i.mouse);
        i.mouse = (
            if m.0.abs() >= w { -1 } else { m.0 },
            if m.1.abs() >= h { -1 } else { m.1 },
        );
        if !(0..=w).contains(&m.0) || !(0..=h).contains(&m.1) {
            (i.click, i.right) = (false, false);
            i.keys &= !(keys::LEFT_BUTTON | keys::RIGHT_BUTTON | keys::MIDDLE_BUTTON);
        }
        for (on, bit) in [(i.click, keys::LEFT_BUTTON), (i.right, keys::RIGHT_BUTTON)] {
            if on {
                i.keys |= bit
            }
        }
        for (on, bit) in [(i.mouse_down, keys::LEFT_BUTTON), (i.ctrl, keys::CTRL)] {
            if on {
                i.held |= bit
            }
        }
        x.down = i.held;
        if i.keys != 0 {
            x.held_key = (i.keys, self.state.now)
        } else if was & x.down & x.held_key.0 == 0 {
            x.held_key.0 = 0
        }
        x.repeat = if x.held_key.0 & was & x.down != 0 && self.state.now > x.held_key.1 + 500 {
            x.held_key.0
        } else {
            0
        };
        if x.entry.is_some() {
            i.keys &= !(keys::SPACE | keys::ENTER)
        }
        i.keys &= !x.cancel.1;
        i.held &= !x.cancel.0;
        if x.cancel.1 & keys::LEFT_BUTTON != 0 {
            i.click = false
        }
        if x.cancel.1 & keys::RIGHT_BUTTON != 0 {
            i.right = false
        }
        if x.cancel.0 & keys::CTRL != 0 {
            i.ctrl = false
        }
        (x.push, x.on, x.pull) = (i.keys, was & i.held, was & !i.held);
        x.sum |= i.keys;
        let typed = std::mem::take(&mut i.typed);
        if let Some(entry) = &mut x.entry {
            for c in typed.chars() {
                if c == '\u{8}' {
                    entry.text.pop();
                } else if !c.is_control()
                    && entry.text.chars().count() < entry.max
                    && !encoding_rs::SHIFT_JIS.encode(c.encode_utf8(&mut [0; 4])).2
                {
                    entry.text.push(c)
                }
            }
        }
    }

    // ---- player name ------------------------------------------------------------------------
    pub(super) fn check_name(&mut self) -> bool {
        let Some(e) = &mut self.ext.entry else {
            return false;
        };
        let new = encode(&e.text);
        if !valid_name(&new) {
            e.text = sjis(&self.ext.player);
            e.checked = false;
            return false;
        }
        e.checked = true;
        self.ext.renamed |= new != self.ext.player;
        true
    }

    pub(super) fn capture_player(&self, d: &mut [u8; 40]) {
        crate::save::put_str(&mut d[..32], &self.ext.player);
        d[32..36].copy_from_slice(&(self.ext.player.len() as i32).to_le_bytes());
        d[36..].copy_from_slice(&(self.ext.renamed as i32).to_le_bytes());
    }

    pub(super) fn restore_player(&mut self, d: &[u8; 40]) {
        let n = u32_at(d, 32).unwrap_or(0).min(32) as usize;
        (self.ext.player, self.ext.renamed) = (until_nul(&d[..n]).to_vec(), d[36] != 0);
        self.close_entry();
    }

    pub(super) fn close_entry(&mut self) {
        if self.ext.entry.take().is_some() {
            self.events.push(Event::TextInput(None))
        }
    }

    pub(super) fn draw_entry(&mut self, out: &mut Frame) {
        let Some(e) = self.ext.entry.clone() else { return };
        let [x, y, rw, rh] = e.rect;
        out.layers.push(Layer::Box(
            [x, y, x.saturating_add(rw), y.saturating_add(rh)],
            0xffffff,
        ));
        let Some(f) = self.assets.font(self.state.font_type) else {
            return;
        };
        let t = layout(&f, &encode(&e.text), e.size.clamp(8, 200) as f32, 0, 0, 0);
        if (self.state.now / 500).is_multiple_of(2) {
            let c = x + t.pen.0;
            out.layers.push(Layer::Box([c, y + 2, c + 2, y + rh - 2], 0))
        }
        out.text(
            &mut self.cache,
            &f,
            None,
            &t.glyphs,
            (x + 1, y + (rh - e.size) / 2),
            Ink::plain(0xff00_0000),
            255,
            None,
        );
    }

    // ---- novel mode -------------------------------------------------------------------------
    /// Appends a paragraph to the page, or starts a new page if it does not fit.
    pub(super) fn turn_page(&mut self, name: &[u8], body: &[u8]) {
        let Some(f) = self.assets.font(self.state.font_type) else {
            return;
        };
        let text_box = &mut self.state.text;
        let size = text_box.size as f32;
        let tall = layout(&f, body, size, text_box.w, 0, text_box.spacing).bottom;
        let [x, y, _, h] = text_box.page_at;
        if text_box.used + tall + text_box.size + y + 2 > h {
            text_box.page.clear();
            text_box.used = 0
        }
        let step = text_box.size + text_box.spacing + 3;
        let mut at = y + if text_box.page.is_empty() {
            0
        } else {
            let p = layout(&f, &text_box.page, size, text_box.w, 0, text_box.spacing);
            p.bottom - p.step
        };
        if !name.is_empty() {
            if text_box.spacing > 0 {
                at += 1 + text_box.spacing
            }
            if !text_box.page.is_empty() {
                text_box.page.extend(b"<br>");
                at += step
            }
            text_box.named = true;
            text_box.above = text_box.page.len();
            (text_box.name_x, text_box.name_y) = (x, at);
            text_box.page.extend(name);
            text_box.page.extend(b"<br>");
            at += text_box.size + 2;
        } else {
            if std::mem::take(&mut text_box.named) && !text_box.page.is_empty() {
                text_box.page.extend(b"<br>");
                at += step
            }
            text_box.above = text_box.page.len();
        }
        (text_box.x, text_box.y, text_box.used) = (x, at, at + tall);
        text_box.page.extend(body);
        text_box.page.extend(b"<br><reset>");
    }

    // ---- sounds -----------------------------------------------------------------------------
    pub(super) fn fade_volumes(&mut self) {
        let now = self.state.now;
        let v: Vec<_> = self.state.fades.iter().map(|(k, f)| (*k, *f)).collect();
        for (k, (from, to, start, dur)) in v {
            let progress = (now.saturating_sub(start) as f32 / dur.max(1) as f32).min(1.0);
            if progress >= 1.0 {
                self.state.fades.remove(&k);
            }
            let Some(p) = self.state.sounds.get_mut(&k) else {
                self.state.fades.remove(&k);
                continue;
            };
            let new = from + ((to - from) as f32 * progress) as i32;
            if new == p.volume {
                continue;
            }
            p.volume = new;
            let gain = self.gain(k.0, &self.state.sounds[&k]);
            self.events.push(Event::Gain {
                bus: k.0,
                ch: k.1,
                gain,
            });
        }
    }

    // ---- settings files ---------------------------------------------------------------------
    /// Only plain names of text files next to the saves can be written.
    pub(super) fn ini_name(&self, file: i32) -> Option<String> {
        if file == NONE || file < 0 {
            return None;
        }
        let n = sjis(&self.name_bytes(file));
        let p = Path::new(&n);
        let plain = p.components().count() == 1 && p.file_name().is_some() && !n.contains([':', '\\', '/']);
        (plain && !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dat"))).then_some(n)
    }

    pub(super) fn written_ini(&self, file: i32) -> Option<HashMap<(String, String), String>> {
        let n = self.ini_name(file)?;
        if let Some(m) = self.ext.inis.get(&n) {
            return Some(m.clone());
        }
        std::fs::read(self.save_dir.join(&n))
            .ok()
            .or_else(|| self.assets.get(&n).map(<[u8]>::to_vec))
            .map(|b| parse_ini(&b))
    }

    pub(super) fn write_ini(&mut self, section: i32, key: i32, value: Vec<u8>, file: i32) -> bool {
        let Some(n) = self.ini_name(file) else {
            return false;
        };
        let path = self.save_dir.join(&n);
        let old = std::fs::read(&path)
            .ok()
            .or_else(|| self.assets.get(&n).map(<[u8]>::to_vec))
            .unwrap_or_default();
        let new = ini_set(&old, &self.text(section), &self.text(key), &value);
        let ok = std::fs::create_dir_all(&self.save_dir)
            .and_then(|()| std::fs::write(&path, &new))
            .is_ok();
        self.ext.inis.insert(n, parse_ini(&new));
        ok
    }

    pub(super) fn format(&self, fmt: i32, args: &[i32]) -> Vec<u8> {
        let mut it = args.iter().copied();
        format_with(&self.text(fmt), |c| {
            let v = it.next().unwrap_or(0);
            (
                v,
                match c {
                    b'f' | b'F' => self.name_bytes(v),
                    b't' | b'T' | b's' => self.text(v),
                    _ => vec![],
                },
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert!(
            valid_name("日本".as_bytes()) == valid_name("日本".as_bytes()) && valid_name(&encode("太郎"))
        );
        for bad in ["", "abc", "太郎a", "　　", "あああああああああああああああああ"] {
            assert!(!valid_name(&encode(bad)), "{bad}")
        }
    }
    #[test]
    fn only_pages_are_opened() {
        for ok in ["http://example.com/", "https://a.b/c?d=e&f"] {
            assert!(is_page(ok))
        }
        for bad in [
            "calc.exe",
            "file:///c:/x",
            "http://",
            "http:// a",
            "http://a\" b",
            "HTTP:x",
            "http://-x",
        ] {
            assert!(!is_page(bad), "{bad}")
        }
    }
    #[test]
    fn ini_edits() {
        let a = ini_set(b"", b"s", b"k", b"1");
        assert_eq!(a, b"[s]\r\nk=1\r\n");
        let b = ini_set(
            b"; c\r\n[a]\r\nx = 1\r\n[S]\r\nK = 0\r\nz=2\r\n[b]\r\n",
            b"s",
            b"k",
            b"\"v\"",
        );
        assert_eq!(b, b"; c\r\n[a]\r\nx = 1\r\n[S]\r\nk=\"v\"\r\nz=2\r\n[b]\r\n");
        assert_eq!(
            ini_set(b"[a]\r\nx=1\r\n[b]\r\n", b"a", b"y", b"2"),
            b"[a]\r\nx=1\r\ny=2\r\n[b]\r\n"
        );
    }
    #[test]
    fn virtual_keys() {
        assert_eq!(
            (vk_bit(0x70), vk_bit(0x7b), vk_bit(0x20), vk_bit(0x99)),
            (keys::F1, keys::F1 << 11, 1 << 1, 0)
        );
    }
}
