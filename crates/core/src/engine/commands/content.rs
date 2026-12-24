//! Commands of strings and files.
use super::*;

impl Engine {
    pub(super) fn content_command(&mut self, function: u8) {
        let now = self.state.now;
        match function {
            3 => {
                let [a, b] = self.args();
                let v = find(&upper(self.name_bytes(a)), &upper(self.name_bytes(b))).is_some() as i32;
                self.ret(v)
            }
            4 => {
                let [d, s] = self.args();
                let mut v = self.text(d);
                v.extend(self.name_bytes(s));
                self.set_string(d, v)
            }
            // strgetcf
            5 => {
                let [s, off, len] = self.args();
                let source = self.name_bytes(s);
                let o = (off.max(0) as usize).min(source.len());
                let v = if len > 0 {
                    number(&source[o..(o + len as usize).min(source.len())])
                } else {
                    source.get(o).map_or(0, |c| *c as i8 as i32)
                };
                self.ret(v)
            }
            // string
            6 => {
                let _ = self.args::<1>();
                let i = self.state.next_string;
                self.state.next_string = (i + 1) % 8;
                self.state.strings[i].clear();
                self.ret(STR | i as i32)
            }
            7 => {
                let [d, s, n] = self.args();
                let mut v = self.name_bytes(s);
                if n >= 0 {
                    v.truncate(n as usize)
                }
                self.set_string(d, v)
            }
            // file_exist
            8 => {
                let [n] = self.args();
                let found = self.file_exists(&self.name(n)) as i32;
                self.ret(found)
            }
            9 => {
                let [dst, fmt] = self.args();
                let a: [i32; 8] = self.args();
                let f = self.text(fmt);
                let mut it = a.into_iter();
                let formatted = format_with(&f, |c| {
                    let v = it.next().unwrap_or(0);
                    (
                        v,
                        match c {
                            b'f' | b'F' => self.name_bytes(v),
                            b't' | b'T' | b's' => self.text(v),
                            _ => vec![],
                        },
                    )
                });
                self.set_string(dst, formatted)
            }
            0xa => {
                let _ = self.args::<1>();
                self.ret(1)
            }
            0xc => {
                let a: [i32; 8] = self.args();
                let v = a.iter().fold(0, |v, i| v | self.access(*i)) as i32;
                self.ret(v)
            }
            // entry, update_access
            0xd | 0xe | 0x28 => {
                let [i] = self.args();
                match function {
                    0xd => self.mark(i),
                    0xe => self.set_access(i, |a| a & !2),
                    _ => self.set_access(i, |_| 0),
                }
            }
            0xf => self.ret(1), // result of a start-up check, stored but never read
            0x10 => {
                let _ = self.args::<1>();
                self.yielded = true
            }
            0x12 => {
                let [d, a, b] = self.args();
                let (mut s, a, b) = (self.text(d), self.name_bytes(a), self.name_bytes(b));
                if !a.is_empty()
                    && let Some(i) = find(&s, &a)
                {
                    s.splice(i..i + a.len(), b);
                    self.set_string(d, s)
                }
            }
            // strlenf
            0x15 => {
                let [s] = self.args();
                let result = self.name_bytes(s).len() as i32;
                self.ret(result)
            }
            0x1c | 0x1d => {}
            // open_file
            0x1e => {
                let [n] = self.args();
                let opened = self
                    .assets
                    .find(&self.name(n), &["CSV", "TXT"])
                    .map(|(_, d)| parse_csv(d));
                let v = opened.map_or(0, |f| {
                    let i = self
                        .state
                        .files
                        .iter()
                        .position(Option::is_none)
                        .unwrap_or(self.state.files.len());
                    if i == self.state.files.len() {
                        self.state.files.push(None)
                    }
                    self.state.files[i] = Some(f);
                    i as i32 + 1
                });
                self.ret(v)
            }
            0x1f => {
                let [h, dst, n] = self.args();
                let mut out = vec![];
                if let Some(f) = self.file(h)
                    && n >= 0
                    && f.pos + n as usize <= f.cells.len()
                {
                    out = f.cells[f.pos..f.pos + n as usize].to_vec();
                    f.pos += n as usize;
                }
                let ok = out.len() as i32 == n && n > 0;
                for (i, v) in out.into_iter().enumerate() {
                    self.state.vm.array_set(dst + i as i32, v)
                }
                self.ret(ok as i32)
            }
            // close_file
            0x20 => {
                let [h] = self.args();
                if let Some(f) = self.state.files.get_mut((h - 1).max(0) as usize) {
                    *f = None
                }
            }
            // set_file_pointer
            0x21 => {
                let [h, off, whence] = self.args();
                if let Some(csv) = self.file(h) {
                    csv.pos = (match whence {
                        0 => 0,
                        1 => csv.pos as i32,
                        _ => csv.cells.len() as i32,
                    } + off)
                        .max(0) as usize
                }
            }
            // file_string
            0x22 => {
                let [h, r, dst] = self.args();
                let v = self
                    .file(h)
                    .and_then(|f| f.strings.get((r & i32::MAX) as usize).cloned())
                    .unwrap_or_default();
                self.set_string(dst, v)
            }
            // set_last_process
            0x23 => {
                let _ = self.args::<1>();
            }
            0x24 => {
                let [a, b, def, dst, file] = self.args();
                let bytes = self
                    .ini_get(a, b, file)
                    .map(|s| encoding_rs::SHIFT_JIS.encode(&s).0.into_owned())
                    .unwrap_or_else(|| self.text(def));
                let n = bytes.len() as i32;
                self.set_string(dst, bytes);
                self.ret(n)
            }
            0x25 => {
                let [a, b, def, file] = self.args();
                let v = self.ini_get(a, b, file).map_or(def, |s| number(s.as_bytes()));
                self.ret(v)
            }
            0xb => {
                let v = self.debug as i32;
                self.ret(v)
            }
            // app_exec: The original runs anything here. Only web pages are let through.
            1 => {
                let [n] = self.args();
                let file_name = sjis(&self.name_bytes(n));
                if is_page(&file_name) {
                    self.events.push(Event::Open(file_name))
                } else {
                    self.report(format!(
                        "the script wants to run {file_name:?}, which is not allowed"
                    ))
                }
            }
            // is_playername
            2 => {
                let v = self.ext.renamed as i32;
                self.ret(v)
            }
            0x11 | 0x14 => self.ret(0),
            0x13 => self.ret((now / 10) as i32),
            // player_name_set_begin
            0x16 => {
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
            // player_name_set_end
            0x17 => {
                if let Some(e) = &self.ext.entry
                    && e.checked
                {
                    self.ext.player = encode(&e.text)
                }
                self.close_entry()
            }
            // player_name_set_check
            0x18 => {
                let v = self.check_name() as i32;
                self.ret(v)
            }
            0x19 => {
                if let Some(e) = &self.ext.entry {
                    self.events.push(Event::TextInput(Some(e.rect)))
                }
            }
            // player_name_reset
            0x1a => {
                if let Some(e) = &mut self.ext.entry {
                    e.text = sjis(&self.ext.player)
                }
            }
            // player_name_set_direct
            0x1b => {
                let [t] = self.args();
                let t = self.text(t);
                if t.len() <= 32 {
                    self.ext.player = t
                }
            }
            0x26 => {
                let [s, k, v, n] = self.args();
                let v = [b"\"", &self.text(v)[..], b"\""].concat();
                let ok = self.write_ini(s, k, v, n) as i32;
                self.ret(ok)
            }
            0x27 => {
                let [s, k, v, n] = self.args();
                let ok = self.write_ini(s, k, v.to_string().into_bytes(), n) as i32;
                self.ret(ok)
            }
            _ => self.unknown_command(0x12, function),
        }
    }
}
