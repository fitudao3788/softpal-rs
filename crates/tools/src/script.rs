//! Static views of a script: which commands a game needs, and a disassembly.
use softpal_core::{
    pac::Assets,
    syscalls::SYSCALLS,
    tables::{Tables, sjis},
};
use std::{collections::BTreeMap, path::Path};

type R = Result<(), Box<dyn std::error::Error>>;

const OPS: [&str; 0x22] = [
    "", "mov", "add", "sub", "mul", "div", "and", "or", "xor", "jmp", "jz", "call", "eq", "ne", "le", "ge",
    "lt", "gt", "lor", "land", "not", "end", "nop", "sys", "ret", "restart", "mod", "shl", "shr", "neg",
    "pop", "push", "args", "unargs",
];
/// Words behind each instruction.
fn operands(op: u32) -> usize {
    match op {
        0x01..=0x08 | 0x0a | 0x0c..=0x13 | 0x17 | 0x1a..=0x1c => 2,
        0x15 | 0x16 | 0x18 | 0x19 => 0,
        _ => 1,
    }
}
/// Calls `f` with the position, the operation and its operands; `None` marks words that are no code.
fn walk(code: &[u32], from: usize, to: usize, mut f: impl FnMut(usize, Option<u32>, &[u32])) {
    let mut i = from.max(3);
    while i < to.min(code.len()) {
        let op = code[i].wrapping_sub(0x1_0000);
        let args = if (1..0x22).contains(&op) {
            code.get(i + 1..i + 1 + operands(op))
        } else {
            None
        };
        f(i, args.map(|_| op), args.unwrap_or(&[]));
        i += 1 + args.map_or(0, <[u32]>::len);
    }
}
fn known(c: u8, f: u8) -> Option<(u8, &'static str)> {
    SYSCALLS
        .iter()
        .find(|s| (s.0, s.1) == (c, f) && !(c == 0x11 && f > 0x23))
        .map(|s| (s.2, s.3))
}

/// Lists the commands a script uses and points out those this program does not know.
pub fn check(dir: &Path) -> R {
    let assets = Assets::open(dir)?;
    let tables = Tables::load(&assets)?;
    // How often each command is used, and where first.
    let mut uses = BTreeMap::<(u8, u8), (u32, usize)>::new();
    let mut odd = 0;
    walk(&tables.code, 3, usize::MAX, |i, op, args| match op {
        Some(0x17) => {
            let e = uses
                .entry(((args[0] >> 16) as u8, args[0] as u8))
                .or_insert((0, i));
            e.0 += 1
        }
        Some(_) => {}
        None => odd += 1,
    });
    println!(
        "version {}, {} words, {odd} without meaning",
        sjis(&tables.code[0].to_le_bytes()),
        tables.code.len()
    );
    let mut bad = 0;
    for ((c, f), (n, at)) in &uses {
        // The screen update has no entry in the command table.
        let command = known(*c, *f).or((*c == 0xff).then_some((0, "flush")));
        println!(
            "{} {c:>2x}:{f:<2x} {:28} x{n:<6} first at {at}",
            if command.is_some() { "  " } else { "!!" },
            command.map_or("?", |k| k.1)
        );
        bad += command.is_none() as u32;
    }
    println!("{} commands, {bad} unknown", uses.len());
    if bad > 0 {
        Err(format!("{bad} unknown commands").into())
    } else {
        Ok(())
    }
}

/// Prints the instructions between two word positions.
pub fn dis(dir: &Path, range: Option<&String>) -> R {
    use std::io::Write;
    let assets = Assets::open(dir)?;
    let tables = Tables::load(&assets)?;
    let (from, to) = match range {
        Some(r) => {
            let (a, b) = r.split_once(':').ok_or("range is from:to")?;
            (a.parse()?, b.parse()?)
        }
        None => (3, tables.code.len()),
    };
    let mut labels: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, p) in tables.points.iter().enumerate().skip(4) {
        labels
            .entry(*p as usize / 4 + 3)
            .or_default()
            .push(tables.points.len() - i)
    }
    let operand = |v: u32| match (v >> 28, v & 0xffff, v >> 16 & 0xfff) {
        (1, r, _) => format!("user[r{r}]"),
        (2, r, _) => format!("system[r{r}]"),
        (3, r, _) => format!("stack[{r}]"),
        (4, r, _) => format!("r{r}"),
        (5, r, k) => format!("temp[r{r},{k}]"),
        (6, r, k) => format!("table[r{r},{k}]"),
        (8, r, _) => format!("arg[{r}]"),
        (9, ..) => "base".into(),
        _ if v == 0x0fff_ffff => "none".into(),
        _ => format!("{}", v as i32),
    };
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    let mut written = Ok(());
    // Constants pushed since the last command, to show texts and files next to it.
    let mut pushed: Vec<u32> = vec![];
    walk(&tables.code, from, to, |i, op, args| {
        let mut line = String::new();
        for l in labels.get(&i).into_iter().flatten() {
            line += &format!("L{l}:\n")
        }
        line += &match op {
            None => format!("{i:>8}  .word {:#x}", tables.code[i]),
            Some(0x17) => {
                let (c, f) = ((args[0] >> 16) as u8, args[0] as u8);
                let hint: Vec<String> = pushed
                    .drain(..)
                    .rev()
                    .filter_map(|v| {
                        if c == 2 || c == 6 && f == 2 {
                            tables
                                .text_at(v)
                                .filter(|b| v > 15 && !b.is_empty())
                                .map(|b| format!("{:?}", sjis(b)))
                        } else {
                            tables.file(v).filter(|n| v > 999 && !n.is_empty())
                        }
                    })
                    .collect();
                format!(
                    "{i:>8}  sys {c:x}:{f:x} {} -> r{}   {}",
                    known(c, f).map_or("?", |k| k.1),
                    args[1],
                    hint.join(" ")
                )
            }
            Some(op) => {
                if op == 0x1f && args[0] < 0x0fff_ffff {
                    pushed.push(args[0])
                } else if op != 0x1f {
                    pushed.clear()
                }
                let a: Vec<String> = args
                    .iter()
                    .enumerate()
                    .map(|(k, v)| {
                        if op == 0x0a && k == 0 || (op == 0x09 || op == 0x0b) && *v < 0x1000_0000 {
                            format!("L{v}")
                        } else {
                            operand(*v)
                        }
                    })
                    .collect();
                format!("{i:>8}  {} {}", OPS[op as usize], a.join(", "))
            }
        };
        if written.is_ok() {
            written = writeln!(out, "{line}")
        }
    });
    // A closed pipe (`| head`) is not an error.
    match written {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(e.into()),
        _ => Ok(()),
    }
}
