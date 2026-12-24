//! Commands that the first game does not use, or only for debugging: other titles do.
use super::*;

fn is_page(s: &str) -> bool {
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
    push: u32,
    pub(super) pull: u32,
    pub(super) on: u32,
    sum: u32,
    /// Keys that are down, and those held for long enough to repeat.
    down: u32,
    held_key: (u32, u64),
    pub(super) repeat: u32,
    /// Keys hidden from the script: down, pressed.
    cancel: (u32, u32),
    /// Effects by name prefix: enabled, volume.
    pub effects: BTreeMap<i32, (bool, i32, String)>,
    /// Aspect mode, whether it moves positions, window may be resized.
    aspect: (i32, i32),
    resizable: i32,
    debug_window: i32,
    inis: HashMap<String, HashMap<(String, String), String>>,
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
    text: String,
    max: usize,
    rect: [i32; 4],
    size: i32,
    checked: bool,
}

/// Names consist of full-width characters and are not blank.
fn valid_name(s: &[u8]) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && crate::font::codes(s).all(|c| c > 0xff)
        && crate::font::codes(s).any(|c| c != 0x8140)
}
fn encode(s: &str) -> Vec<u8> {
    encoding_rs::SHIFT_JIS.encode(s).0.into_owned()
}

/// Windows virtual key codes to key bits.
fn vk_bit(vk: i32) -> u32 {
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
fn ini_set(old: &[u8], section: &[u8], key: &[u8], value: &[u8]) -> Vec<u8> {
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
    pub fn report(&mut self, s: String) {
        if self.debug {
            eprintln!("[{}] {s}", self.state.now)
        }
        if self.log.len() >= 500 {
            self.log.pop_front();
        }
        self.log.push_back(s);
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
        if let Some(e) = &mut x.entry {
            for c in typed.chars() {
                if c == '\u{8}' {
                    e.text.pop();
                } else if !c.is_control()
                    && e.text.chars().count() < e.max
                    && !encoding_rs::SHIFT_JIS.encode(c.encode_utf8(&mut [0; 4])).2
                {
                    e.text.push(c)
                }
            }
        }
    }

    // ---- player name ------------------------------------------------------------------------
    fn check_name(&mut self) -> bool {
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
        (self.ext.player, self.ext.renamed) = (cstr(&d[..n]).to_vec(), d[36] != 0);
        self.close_entry();
    }
    fn close_entry(&mut self) {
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
        let t = &mut self.state.text;
        let size = t.size as f32;
        let tall = layout(&f, body, size, t.w, 0, t.spacing).bottom;
        let [x, y, _, h] = t.page_at;
        if t.used + tall + t.size + y + 2 > h {
            t.page.clear();
            t.used = 0
        }
        let step = t.size + t.spacing + 3;
        let mut at = y + if t.page.is_empty() {
            0
        } else {
            let p = layout(&f, &t.page, size, t.w, 0, t.spacing);
            p.bottom - p.step
        };
        if !name.is_empty() {
            if t.spacing > 0 {
                at += 1 + t.spacing
            }
            if !t.page.is_empty() {
                t.page.extend(b"<br>");
                at += step
            }
            t.named = true;
            t.above = t.page.len();
            (t.nx, t.ny) = (x, at);
            t.page.extend(name);
            t.page.extend(b"<br>");
            at += t.size + 2;
        } else {
            if std::mem::take(&mut t.named) && !t.page.is_empty() {
                t.page.extend(b"<br>");
                at += step
            }
            t.above = t.page.len();
        }
        (t.x, t.y, t.used) = (x, at, at + tall);
        t.page.extend(body);
        t.page.extend(b"<br><reset>");
    }

    // ---- sounds -----------------------------------------------------------------------------
    pub(super) fn fade_volumes(&mut self) {
        let now = self.state.now;
        let v: Vec<_> = self.state.fades.iter().map(|(k, f)| (*k, *f)).collect();
        for (k, (from, to, start, dur)) in v {
            let t = (now.saturating_sub(start) as f32 / dur.max(1) as f32).min(1.0);
            if t >= 1.0 {
                self.state.fades.remove(&k);
            }
            let Some(p) = self.state.sounds.get_mut(&k) else {
                self.state.fades.remove(&k);
                continue;
            };
            let new = from + ((to - from) as f32 * t) as i32;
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
    fn ini_name(&self, file: i32) -> Option<String> {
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
    fn write_ini(&mut self, section: i32, key: i32, value: Vec<u8>, file: i32) -> bool {
        let Some(n) = self.ini_name(file) else {
            return false;
        };
        let p = self.save_dir.join(&n);
        let old = std::fs::read(&p)
            .ok()
            .or_else(|| self.assets.get(&n).map(<[u8]>::to_vec))
            .unwrap_or_default();
        let new = ini_set(&old, &self.text(section), &self.text(key), &value);
        let ok = std::fs::create_dir_all(&self.save_dir)
            .and_then(|()| std::fs::write(&p, &new))
            .is_ok();
        self.ext.inis.insert(n, parse_ini(&new));
        ok
    }

    /// Returns false for commands that are not known at all.
    pub(super) fn extra(&mut self, c: u8, f: u8) -> bool {
        let now = self.state.now;
        match (c, f) {
            // text -----------------------------------------------------------------------
            (2, 6) => {
                (0..=3).for_each(|i| self.remove(BASE_SLOT + i));
                let t = &self.state.text;
                self.state.text = TextBox {
                    size: t.size,
                    fg: t.fg,
                    edge: t.edge,
                    ..Default::default()
                };
            }
            (2, 7) => {
                let [kind, w, h, x, y] = self.args();
                if (0..=3).contains(&kind)
                    && let Some(s) = self.state.sprites.get_mut(&(BASE_SLOT + kind))
                {
                    (s.rect, s.x, s.y) = (Some([0, 0, w, h]), x, y)
                }
            }
            (2, 0xc) => {
                let _ = self.args::<1>();
                let v = self.state.text.voice.clone();
                self.stop(Bus::Voice, -1, 0);
                if !v.is_empty() {
                    self.voice_name(0, &v, 8, 0);
                }
            }
            (2, 0xd) => {} // an internal flag of the text renderer
            (2, 0x1c) => {
                let [i, name, fg, edge] = self.args();
                let name = self.text(name);
                if let Some(c) = self.ext.colors.get_mut(i as usize) {
                    *c = Some((name, fg as u32, edge as u32))
                }
            }
            (2, 0x1e) => {
                let [m] = self.args();
                let t = &mut self.state.text;
                t.novel = m == 1;
                t.page.clear();
                (t.above, t.used) = (0, 0)
            }
            (2, 0x1f) => {
                let at = self.args();
                let t = &mut self.state.text;
                t.page_at = at;
                t.page.clear();
                (t.above, t.used, t.named) = (0, 0, false)
            }
            (2, 0x21) => self.state.text.page.extend(b"<br>"),
            // sprites --------------------------------------------------------------------
            (3, 0x15) => {
                let [i] = self.args();
                let v = self.target(i).map_or(-1, |s| (s.color & 0xff_ffff) as i32);
                self.ret(v)
            }
            (3, 0x1b) => {
                let [i, axis] = self.args();
                let v = self
                    .target(i)
                    .and_then(|s| s.rot.get(axis as usize).copied())
                    .unwrap_or(-1);
                self.ret(v)
            }
            (3, 0x21) => {
                let [i] = self.args();
                if let Some(s) = self.target(i) {
                    s.anim = None;
                    s.anim_off = Offset::default()
                }
            }
            (3, 0x29) => {
                // Pictures are decoded on first use, there is nothing to wait for.
                let [file, i, _] = self.args();
                if file != NONE && (0..128).contains(&i) {
                    self.remove(i);
                    self.put(i, file, SPRITE_Z + self.state.priority - i);
                }
            }
            (3, 0x2a) => {
                let _ = self.args::<1>();
            }
            (3, 0x2b) => {
                let [i] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.visible = true;
                    self.state.queue.retain(|q| q.0 != i)
                }
            }
            (3, 0x35) => {
                let _ = self.args::<2>();
            } // only matters for windows of another shape
            // sound ----------------------------------------------------------------------
            (4, 4) => {
                let v = self.system.duck[1];
                self.ret(v)
            }
            (4, 5) => {
                let [ch, v, fade] = self.args();
                let fade = if self.skipping() { 0 } else { fade.max(0) as u32 };
                if let Some(p) = self.state.sounds.get(&(Bus::Bgm, ch)) {
                    self.state.fades.insert((Bus::Bgm, ch), (p.volume, v, now, fade));
                }
            }
            (4, 9) => {
                let [ch, file, a, b, c] = self.args();
                self.mark(file);
                let n = self.name(file);
                self.state.loaded_bgm.insert(ch, (file, n, [a, b, c]));
            }
            (4, 0xa) => {
                let [ch, flags, fade] = self.args();
                let Some((file, n, args)) = self.state.loaded_bgm.get(&ch).cloned() else {
                    return true;
                };
                let flags = if args != [0; 3] { flags | 16 } else { flags & !16 };
                let ms = if flags & 4 == 0 {
                    0
                } else if self.skipping() {
                    fade >> 4
                } else {
                    fade
                };
                self.stop(Bus::Bgm, ch, 0);
                self.play(
                    Bus::Bgm,
                    ch,
                    &n,
                    Playing {
                        file,
                        flags,
                        args,
                        ..Default::default()
                    },
                    ms,
                );
            }
            (5, 8) => {
                let [i, file, volume, on] = self.args();
                if file == NONE {
                    self.ext.effects.remove(&i);
                } else {
                    let n = self.name(file);
                    self.ext.effects.insert(i, (on != 0, volume, n));
                }
            }
            (5, 9) => {
                let [i] = self.args();
                let v = self.ext.effects.get(&i).map_or(0, |e| e.1);
                self.ret(v)
            }
            (5, 0xa) => {
                let [i, v] = self.args();
                if let Some(e) = self.ext.effects.get_mut(&i) {
                    e.1 = v.clamp(0, 100)
                }
            }
            (5, 0xb) => {
                let [i, on] = self.args();
                if let Some(e) = self.ext.effects.get_mut(&i) {
                    e.0 = on != 0
                }
            }
            (5, 0xc) => {
                let [i] = self.args();
                let v = self.ext.effects.get(&i).map_or(-1, |e| e.0 as i32);
                self.ret(v)
            }
            (0xd, 0xa) => {
                let [ch, on] = self.args();
                self.state.bgv_off.retain(|c| ch != -1 && *c != ch);
                if on == 0 {
                    self.state.bgv_off.push(ch);
                    self.stop(Bus::Bgv, ch, 0)
                }
            }
            (0xd, 0xd) => {
                let _ = self.args::<1>();
            }
            (0xd, 0x1a) => {
                let [ch] = self.args();
                self.stop(Bus::Voice, ch, 0)
            }
            // choices --------------------------------------------------------------------
            (6, 5) => {
                let [i, v] = self.args();
                if let Some(c) = self.state.choices.get_mut(i as usize) {
                    c.cell = v * 3
                }
            }
            (6, 7) => {
                let [v] = self.args();
                self.state.select_lock = v != 0
            }
            (6, 8) => {
                let v = self.state.select_hover.map_or(-1, |i| i as i32);
                self.ret(v)
            }
            (6, 9 | 0xa) => {
                let v = self.ext.chosen;
                self.ret(v)
            }
            // time -----------------------------------------------------------------------
            (7, 9) => self.state.timers[1] = self.state.timers[0],
            (7, 0xa) => self.state.timers = [self.state.timers[1], 0],
            // system ---------------------------------------------------------------------
            (9, 0xd) => {
                use chrono::Datelike;
                let (at, t) = (self.args::<3>(), chrono::Local::now());
                for (d, v) in at.into_iter().zip([t.year(), t.month() as i32, t.day() as i32]) {
                    self.state.vm.array_set(d, v)
                }
            }
            (9, 0xf) => {
                let [n] = self.args();
                let n = self.name(n);
                if self.assets.load_font(&n) {
                    self.cache.forget_text()
                } else {
                    self.report(format!("font {n} not found"))
                }
            }
            (9, 0x10) => {
                self.assets.fonts.unload();
                if self.state.font_type == crate::font::BUNDLED {
                    self.state.font_type = 0
                }
            }
            (9, 0x12) => {
                self.ext.cancel = {
                    let [on, push] = self.args();
                    (on as u32, push as u32)
                }
            }
            (9, 0x14) => {
                let [n] = self.args();
                let n = self.name(n);
                self.assets.load_symbols(&n)
            }
            (9, 0x19) => self.ext.sum = 0,
            (9, 0x1a) => {
                let v = self.ext.sum as i32;
                self.ret(v)
            }
            (9, 0x20) => {
                let v = self.ext.pull as i32;
                self.ret(v)
            }
            (9, 0x21) => {
                let v = self.ext.on as i32;
                self.ret(v)
            }
            (9, 0x22) => {
                let v = self.ext.push as i32;
                self.ret(v)
            }
            (9, 0x24) => {
                let [w, h] = self.args();
                if w > 0 && h > 0 {
                    self.events.push(Event::Resize(w as u32, h as u32))
                }
            }
            (9, 0x25) => {
                let [m] = self.args();
                self.ext.aspect.0 = m.clamp(0, 3)
            }
            (9, 0x26) => {
                let [v] = self.args();
                self.ext.aspect.1 = v
            }
            (9, 0x27) => {
                let v = self.ext.aspect.1;
                self.ret(v)
            }
            (9, 0x28) => {
                let v = self.ext.aspect.0;
                self.ret(v)
            }
            (9, 0x29 | 0x2a) => {
                let [x, y] = self.args();
                let v = if f == 0x29 {
                    self.ext.monitor
                } else {
                    self.ext.window_at
                };
                for (d, v) in [(x, v.0), (y, v.1)] {
                    if d != -1 {
                        self.state.vm.array_set(d, v)
                    }
                }
            }
            (9, 0x2b) => {
                let [i] = self.args();
                let m = self.ext.monitor;
                self.ret(match i {
                    0 | 16 | 78 => m.0,
                    1 | 17 | 79 => m.1,
                    80 => 1,
                    _ => 0,
                })
            }
            (9, 0x2c) => {
                let _ = self.args::<1>();
                self.ret(1)
            } // the folder for settings is the player's choice here
            (9, 0x2d) => {
                let [v] = self.args();
                self.system.config[1] = v
            }
            (9, 0x2e) => {
                let [v] = self.args();
                self.ext.resizable = v
            }
            (9, 0x2f) => {
                let v = self.ext.resizable;
                self.ret(v)
            }
            (9, 0x30) => {
                let [n, x, y] = self.args();
                let n = (n != NONE).then(|| self.name(n));
                self.events.push(Event::Cursor(n, x, y))
            }
            (9, 0x36) => {
                let [k] = self.args();
                let v = (self.input.held & vk_bit(k) != 0) as i32;
                self.ret(v)
            }
            // saves ----------------------------------------------------------------------
            (0xa, 0xa) => {
                let [n, i] = self.args();
                let v = self
                    .read_save(n)
                    .and_then(|s| s.globals.get(i as usize).copied())
                    .unwrap_or(0);
                self.ret(v)
            }
            (0xa, 0x17) => {
                let [v] = self.args();
                self.state.save_type = v
            }
            (0xa, 0x1a) => {
                let [v] = self.args();
                self.state.save_effect = v
            }
            (0xa, 0x1f) => {
                let [n] = self.args();
                self.state.thumb_file = (n != NONE).then(|| self.name(n))
            }
            // movies ---------------------------------------------------------------------
            (0xb, 4 | 5) => {
                let [i] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.locked = f == 4
                }
            }
            (0xb, 6) => {
                let [i, _] = self.args();
                if let Some(m) = self.movies.get_mut(&i) {
                    m.pause(false, now);
                    self.events.push(Event::MoviePause(false))
                }
            }
            (0xb, 7) => {
                let [i] = self.args();
                if let Some(m) = self.movies.get_mut(&i) {
                    m.pause(true, now);
                    self.events.push(Event::MoviePause(true))
                }
            }
            // debugging ------------------------------------------------------------------
            (0xf, 0) => {
                let [t] = self.args();
                if self.debug {
                    let s = sjis(&self.text(t));
                    self.report(s)
                }
            }
            (0xf, 1) => {
                let [t] = self.args();
                let s = sjis(&self.text(t));
                self.report(s.clone());
                self.events.push(Event::Message(s))
            }
            (0xf, 2) => {
                let [t, _] = self.args();
                if self.debug {
                    let s = if t == NONE {
                        String::new()
                    } else {
                        sjis(&self.expand(&self.text(t)))
                    };
                    self.events.push(Event::Title(s))
                }
            }
            (0xf, 3) => self.system.read.fill(0xff),
            (0xf, 4) => {
                let [fmt, rest @ ..] = self.args::<8>();
                if self.debug {
                    let t = self.format(fmt, &rest);
                    self.report(sjis(&t))
                }
            }
            (0xf, 5) => {
                let [v] = self.args();
                self.ext.debug_window = v
            }
            (0xf, 6) => {
                let v = self.ext.debug_window;
                self.ret(v)
            }
            (0xf, 7) => {
                let v = self.state.vm.arg_top();
                self.ret(v)
            }
            (0x12, 0xb) => {
                let v = self.debug as i32;
                self.ret(v)
            }
            // screen effects -------------------------------------------------------------
            (0x10, 3) => self.start_weather(false),
            (0x10, 4) => self.start_weather(true),
            (0x10, 5) => {
                let a = self.args();
                self.state.raster = Some((
                    a,
                    Wave {
                        x: a[1],
                        y: a[2],
                        period: a[3].max(1) as u32,
                        start: now,
                        end: None,
                    },
                ))
            }
            (0x13, 0) => {
                let [i] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.wave = None
                }
            }
            (0x13, 1) => {
                let [i, fade] = self.args();
                let fade = if self.skipping() { 0 } else { fade.max(0) as u32 };
                if let Some(w) = self.state.sprites.get_mut(&i).and_then(|s| s.wave.as_mut()) {
                    w.end = Some((now, fade))
                }
            }
            (0x13, 2) => {
                let [i] = self.args();
                let until = self
                    .state
                    .sprites
                    .get(&i)
                    .and_then(|s| s.wave.as_ref())
                    .map(|w| w.end.map_or(w.start + w.period as u64, |e| e.0 + e.1 as u64));
                if let Some(until) = until.filter(|u| *u > now) {
                    self.state.block = Block::Time { until, skip: true }
                }
            }
            (0x13, 3) => {
                let [i, x, y, ms] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.wave = Some(Wave {
                        x,
                        y,
                        period: ms.max(1) as u32,
                        start: now,
                        end: None,
                    })
                }
            }
            // actions --------------------------------------------------------------------
            (0x11, 0xc) => {
                let n = self.state.action_cur;
                self.state.set_aside = Some((n, std::mem::take(&mut self.state.actions[n])))
            }
            (0x11, 0xd) => {
                if let Some((n, a)) = self.state.set_aside.take() {
                    self.state.actions[n] = a
                }
            }
            (0x11, 0x19..=0x1b) => {
                let [v] = self.args();
                let (mode, instant) = (f - 0x18, !self.effects() || self.fast());
                for n in 0..8 {
                    let a = &mut self.state.actions[n];
                    if a.mode != 0 || a.lines.is_empty() {
                        continue;
                    }
                    (a.mode, a.start, a.loops) = (mode, now, if mode == 3 { v } else { 0 });
                    a.done.clear();
                    if instant {
                        self.finish_action(n)
                    }
                }
                if f == 0x1a && !instant {
                    self.state.block = Block::Actions
                }
            }
            // names and files ------------------------------------------------------------
            // The original runs anything here. Only web pages are let through.
            (0x12, 1) => {
                let [n] = self.args();
                let s = sjis(&self.name_bytes(n));
                if is_page(&s) {
                    self.events.push(Event::Open(s))
                } else {
                    self.report(format!("the script wants to run {s:?}, which is not allowed"))
                }
            }
            (0x12, 2) => {
                let v = self.ext.renamed as i32;
                self.ret(v)
            }
            (0x12, 0x11 | 0x14) => self.ret(0),
            (0x12, 0x13) => self.ret((now / 10) as i32),
            (0x12, 0x16) => {
                let [t, max, x, y, w, h, size] = self.args();
                let text = sjis(&self.text(t));
                self.ext.entry = Some(Entry {
                    text,
                    max: max.clamp(1, 16) as usize,
                    rect: [x, y, w, h],
                    size,
                    checked: false,
                });
                self.events.push(Event::TextInput(Some([x, y, w, h])));
            }
            (0x12, 0x17) => {
                if let Some(e) = &self.ext.entry
                    && e.checked
                {
                    self.ext.player = encode(&e.text)
                }
                self.close_entry()
            }
            (0x12, 0x18) => {
                let v = self.check_name() as i32;
                self.ret(v)
            }
            (0x12, 0x19) => {
                if let Some(e) = &self.ext.entry {
                    self.events.push(Event::TextInput(Some(e.rect)))
                }
            }
            (0x12, 0x1a) => {
                if let Some(e) = &mut self.ext.entry {
                    e.text = sjis(&self.ext.player)
                }
            }
            (0x12, 0x1b) => {
                let [t] = self.args();
                let t = self.text(t);
                if t.len() <= 32 {
                    self.ext.player = t
                }
            }
            (0x12, 0x26) => {
                let [s, k, v, n] = self.args();
                let v = [b"\"", &self.text(v)[..], b"\""].concat();
                let ok = self.write_ini(s, k, v, n) as i32;
                self.ret(ok)
            }
            (0x12, 0x27) => {
                let [s, k, v, n] = self.args();
                let ok = self.write_ini(s, k, v.to_string().into_bytes(), n) as i32;
                self.ret(ok)
            }
            _ => return false,
        }
        true
    }
    fn format(&self, fmt: i32, args: &[i32]) -> Vec<u8> {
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
