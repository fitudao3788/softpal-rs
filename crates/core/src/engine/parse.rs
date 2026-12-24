//! Readers for the small file formats of the engine.
use super::*;

#[derive(Clone)]
pub(super) struct CsvFile {
    pub(super) cells: Vec<i32>,
    pub(super) strings: Vec<Vec<u8>>,
    pub(super) pos: usize,
}

pub(super) fn parse_ini(b: &[u8]) -> HashMap<(String, String), String> {
    let text = encoding_rs::SHIFT_JIS.decode_without_bom_handling(b).0;
    let (mut m, mut sec) = (HashMap::new(), String::new());
    for l in text.lines().map(str::trim) {
        if let Some(s) = l.strip_prefix('[').and_then(|l| l.split(']').next()) {
            sec = s.to_ascii_lowercase();
        } else if !l.starts_with(';')
            && let Some((k, v)) = l.split_once('=')
        {
            m.insert(
                (sec.clone(), k.trim().to_ascii_lowercase()),
                v.trim().trim_matches('"').to_string(),
            );
        }
    }
    m
}

/// Default attributes of an image name (GRAPHIC.DAT): alias, animation, layer, blend, colour...
#[derive(Clone, Debug)]
pub(super) struct Graphic {
    pub(super) image: String,
    pub(super) anim: Option<String>,
    pub(super) layer: i32,
    pub(super) blend: Option<i32>,
    pub(super) offset: (i32, i32),
    pub(super) scale: Option<i32>,
    pub(super) color: Option<u32>,
}

pub(super) fn parse_graphics(b: &[u8]) -> HashMap<String, Graphic> {
    let mut graphics = HashMap::new();
    // 16 byte signature, 255 (count, offset) pairs by first letter, 132 byte records.
    for e in b.get(16 + 255 * 8..).unwrap_or(&[]).as_chunks::<132>().0 {
        let w = |o: usize| u32_at(e, o).unwrap_or(0) as i32;
        let name = |o: usize| sjis(&e[o..o + 32]).to_uppercase();
        let on = |bit: i32| w(32) & bit != 0;
        graphics.insert(
            name(0),
            Graphic {
                image: if on(0x1000) { name(36) } else { name(0) },
                anim: on(0x4000).then(|| name(68)),
                layer: if on(1) { w(100) } else { 0 },
                blend: on(0x2000).then(|| w(104)),
                offset: (w(108), w(112)),
                scale: (on(0x100000) && w(116) > 0).then(|| w(116)),
                color: on(0x80000).then(|| w(120) as u32),
            },
        );
    }
    graphics
}

pub(super) fn parse_csv(bytes: &[u8]) -> CsvFile {
    let mut csv = CsvFile {
        cells: vec![],
        strings: vec![],
        pos: 0,
    };
    for line in bytes.split(|&c| c == b'\n') {
        let l = line.strip_suffix(b"\r").unwrap_or(line);
        let l = l.windows(2).position(|w| w == b"//").map_or(l, |i| &l[..i]);
        if l.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        for c in l.split(|&c| c == b',') {
            let chunk = c.trim_ascii();
            if chunk.first() == Some(&b'"') {
                csv.cells.push(i32::MIN | csv.strings.len() as i32);
                csv.strings
                    .push(chunk[1..].split(|&c| c == b'"').next().unwrap_or(b"").to_vec());
            } else if !chunk.is_empty() {
                csv.cells.push(number(chunk));
            }
        }
    }
    csv
}

pub(super) fn number(b: &[u8]) -> i32 {
    let s = String::from_utf8_lossy(b);
    let s = s.trim();
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return u32::from_str_radix(h, 16).unwrap_or(0) as i32;
    }
    let e = s
        .char_indices()
        .position(|(i, c)| !(c.is_ascii_digit() || i == 0 && (c == '-' || c == '+')))
        .unwrap_or(s.len());
    s[..e].parse().unwrap_or(0)
}

/// Duration of an Ogg Vorbis stream from its last page.
pub fn ogg_ms(b: &[u8]) -> Option<u64> {
    let rate = u32_at(b, 28 + 12)? as u64;
    let p = b.windows(4).rposition(|w| w == b"OggS")?;
    let g = u64::from_le_bytes(b.get(p + 6..p + 14)?.try_into().ok()?);
    (rate > 0 && g < 1 << 40).then(|| g * 1000 / rate)
}

pub(super) fn until_nul(b: &[u8]) -> &[u8] {
    &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]
}

pub(super) fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    if n.is_empty() {
        Some(0)
    } else {
        h.windows(n.len()).position(|w| w == n)
    }
}

/// The script engine only needs a handful of printf conversions.
pub(super) fn format_with(template: &[u8], mut next: impl FnMut(u8) -> (i32, Vec<u8>)) -> Vec<u8> {
    let (mut out, mut i) = (Vec::new(), 0);
    while i < template.len() {
        if template[i] != b'%' {
            out.push(template[i]);
            i += 1;
            continue;
        }
        let start = i + 1;
        let mut end = start;
        while end < template.len() && (template[end].is_ascii_digit() || template[end] == b'-') {
            end += 1
        }
        let Some(&c) = template.get(end) else { break };
        let spec = std::str::from_utf8(&template[start..end]).unwrap_or("");
        let zero = spec.starts_with('0');
        let w: usize = spec.trim_start_matches('0').parse().unwrap_or(0);
        i = end + 1;
        if c == b'%' {
            out.push(b'%');
            continue;
        }
        let (v, st) = next(c);
        let text = match c {
            b'd' | b'D' => if zero {
                format!("{v:0w$}")
            } else {
                format!("{v:w$}")
            }
            .into_bytes(),
            b'x' | b'X' | b'u' => {
                let h = if c == b'X' {
                    format!("{v:X}")
                } else {
                    format!("{v:x}")
                };
                format!(
                    "{}{h}",
                    if zero { "0" } else { " " }.repeat(w.saturating_sub(h.len()))
                )
                .into_bytes()
            }
            b'c' => vec![v as u8],
            _ => st,
        };
        out.extend(text);
    }
    out
}

pub(super) fn upper(mut v: Vec<u8>) -> Vec<u8> {
    v.make_ascii_uppercase();
    v
}

/// Splits `<size=N bkcolor=0xAARRGGBB>` off the front of a label.
pub(super) fn label_header(t: &[u8]) -> ([Option<u32>; 2], &[u8]) {
    let Some(e) = t
        .strip_prefix(b"<")
        .and_then(|text| text.iter().position(|&c| c == b'>'))
        .map(|e| e + 1)
        .filter(|&e| t[..e].contains(&b'='))
    else {
        return ([None; 2], t);
    };
    let head = sjis(&t[1..e]);
    let get = |k: &str| {
        head.split_whitespace()
            .find_map(|w| w.strip_prefix(k))
            .map(str::to_string)
    };
    let hex = |s: String| u32::from_str_radix(s.trim_start_matches("0x").trim_start_matches("0X"), 16).ok();
    (
        [
            get("size=").and_then(|s| s.parse().ok()),
            get("bkcolor=").and_then(hex),
        ],
        &t[e + 1..],
    )
}
