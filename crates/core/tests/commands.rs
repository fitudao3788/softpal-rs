//! Runs every known command in a tiny synthetic game with all kinds of arguments.
use softpal_core::{
    engine::{Engine, Input, PAGES},
    scene::{height, width},
    syscalls::SYSCALLS,
};
use std::path::PathBuf;

const NONE: i32 = 0x0fff_ffff;

/// Creates a game folder without archives whose script is `body`, and removes it at the end.
struct Game(PathBuf);
impl Game {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("softpal-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let g = Self(d);
        g.put(
            "SYSTEM.INI",
            b"[graphics]\r\nDEF_BK_WIDTH = 320\r\nDEF_BK_HEIGHT = 180\r\n",
        );
        // Text 16 is "AB<br>C"; file 1 is a white 4x4 picture, file 2 an animation.
        let mut t = b"$TEXT_LIST__\x01\0\0\0".to_vec();
        t[0] = b'x';
        t.extend([1, 0, 0, 0]);
        t.extend(b"AB<br>C\0");
        // Text 28 is a label, 64 "HH" and 72 a longer line.
        for x in [&b"<size=20 bkcolor=0xffffffff>HH"[..], b"HH", b"HHHHHHHHHHHH"] {
            t.resize(t.len().next_multiple_of(4), 0);
            t.extend([0; 4]);
            t.extend(x);
            t.push(0);
        }
        t.resize(256, 0);
        g.put("TEXT.DAT", &t);
        let mut f = vec![b'x'; 16];
        for n in [&b""[..], b"WHITE", b"MOVE"] {
            let mut e = n.to_vec();
            e.resize(32, 0);
            f.extend(e)
        }
        g.put("FILE.DAT", &f);
        g.put("MEM.DAT", &[0; 64]);
        g.put("POINT.DAT", &[0; 32]);
        let mut p = vec![0u8; 18];
        (p[2], p[12], p[14], p[16], p[17]) = (2, 4, 4, 24, 0x20);
        p.extend([255; 48]);
        g.put("WHITE.TGA", &p);
        g.put(
            "MOVE.ANI",
            &[0xfc, 0xfd, 0x14, 9, 0, 0, 0, 9, 0, 0, 0, 1, 0, 0, 0, 0xff],
        );
        g
    }
    fn put(&self, n: &str, d: &[u8]) {
        std::fs::write(self.0.join(n), d).unwrap()
    }
    fn script(&self, body: &[u32]) -> Engine {
        let w: Vec<u8> = [&[u32::from_le_bytes(*b"Sv20"), 7, 12][..], body, &[0x10015]]
            .concat()
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect();
        self.put("SCRIPT.SRC", &w);
        Engine::new(&self.0, &self.0.join("save")).unwrap()
    }
}
impl Drop for Game {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Pushes the arguments so that the first one is popped first, and calls. Large constants go through a register.
fn call(c: u8, f: u8, args: &[i32]) -> Vec<u32> {
    let mut v = vec![];
    for a in args.iter().rev() {
        if (0..0x1000_0000).contains(a) {
            v.extend([0x1001f, *a as u32])
        } else {
            let (hi, lo) = (a >> 16, a & 0xffff);
            v.extend([
                0x10001,
                0x4000_0005,
                (hi & 0xffff) as u32,
                0x1001b,
                0x4000_0005,
                16,
                0x10007,
                0x4000_0005,
                lo as u32,
                0x1001f,
                0x4000_0005,
            ]);
        }
    }
    v.extend([0x10017, (c as u32) << 16 | f as u32, 1]);
    v
}
fn play(e: &mut Engine, ms: u64) {
    let mut out = vec![0; (width() * height()) as usize];
    for t in 0..ms / 50 {
        e.tick(
            t * 50,
            Input {
                click: t % 3 == 2,
                ..Default::default()
            },
        );
        e.render(&mut out);
    }
}

#[test]
fn every_command_takes_its_arguments() {
    let all: Vec<_> = SYSCALLS.iter().filter(|s| !(s.0 == 0x11 && s.1 > 0x23)).collect();
    let r: Vec<(Vec<String>, usize)> = std::thread::scope(|s| {
        let v: Vec<_> = (0..8)
            .map(|k| {
                let part: Vec<_> = all.iter().skip(k).step_by(8).copied().collect();
                s.spawn(move || try_commands(k, &part))
            })
            .collect();
        v.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let mut bad: Vec<String> = r.iter().flat_map(|r| r.0.clone()).collect();
    bad.sort();
    bad.dedup();
    assert!(bad.is_empty(), "{:#?}", bad);
    // Nearly all calls reach the wait behind them, where the stack is checked.
    let (n, total) = (r.iter().map(|r| r.1).sum::<usize>(), all.len() * 9);
    assert!(n * 10 > total * 9, "{n} of {total}");
}
fn try_commands(k: usize, commands: &[&(u8, u8, u8, &str)]) -> (Vec<String>, usize) {
    let g = Game::new(&format!("args{k}"));
    // A picture, a window, a button group and a text to act on.
    let scene = [
        call(3, 3, &[1, 0, 5, 5, 0]),
        call(2, 0, &[10, 0, 0, 100, 50, 0, 0, 2]),
        call(8, 0, &[0, NONE, NONE]),
        call(8, 3, &[0, 0, 1, 0, 0, 0, 0]),
        call(3, 0x39, &[0, 2, 0]),
    ]
    .concat();
    let (mut bad, mut reached) = (vec![], 0);
    for &&(c, f, n, name) in commands {
        // Control flow cannot be observed this way; choices are declared by a sequence of commands.
        if matches!((c, f), (9, 0x17 | 0x18) | (0xa, 1) | (6, 1..=3)) {
            continue;
        }
        for v in [0, 1, 2, -1, NONE, 0x1000_0000, i32::MIN, i32::MAX, 20] {
            let mut s = scene.clone();
            s.extend(call(c, f, &vec![v; n as usize]));
            let end = s.len() + 3;
            // Leaves the script waiting right behind the call.
            s.extend(call(7, 0, &[60_000, 0]));
            let mut e = g.script(&s);
            e.debug = f == 4;
            play(&mut e, 200);
            for p in 0..PAGES.len() {
                e.inspect(p);
            }
            if !e.unimplemented.is_empty() {
                bad.push(format!("{c:x}:{f:x} {name}: not implemented"))
            }
            if let Some(m) = &e.fault {
                bad.push(format!("{c:x}:{f:x} {name} {v}: {m}"))
            }
            let s = e.status();
            if s.contains(&format!("pc={} ", end + 7)) {
                reached += 1
            } else {
                continue;
            }
            if !s.contains(" sp=0 ") {
                bad.push(format!("{c:x}:{f:x} {name} {v}: {s}"))
            }
        }
    }
    (bad, reached)
}

#[test]
fn state_survives_a_save() {
    let g = Game::new("save");
    let s = [
        call(3, 3, &[1, 0, 5, 5, 0]),
        call(0x10, 3, &[1, 0, 100, 40]),
        call(0x10, 5, &[0, 20, 30, 500]),
        call(2, 0, &[10, 0, 0, 100, 150, 0, 0, 2]),
        call(2, 0x1f, &[4, 6, 200, 170]),
        call(2, 0x1e, &[1]),
        call(2, 2, &[NONE, NONE, 16, 0]),
        call(2, 2, &[NONE, NONE, 16, 0]),
        call(7, 0, &[60_000, 0]),
    ]
    .concat();
    let mut e = g.script(&s);
    play(&mut e, 1000);
    e.tick(1000, Input::default());
    assert!(e.save(3), "{}", e.status());
    let look = |e: &mut Engine| {
        let mut out = vec![0; (width() * height()) as usize];
        e.tick(20_000, Input::default());
        e.render(&mut out);
        (e.state.vm.pc, out.iter().filter(|p| **p != 0).count())
    };
    let before = look(&mut e);
    drop(e);
    let mut b = g.script(&s);
    b.tick(0, Input::default());
    assert!(b.load(3));
    // Loading repeats the last text.
    for t in 0..8 {
        b.tick(
            10_000 + t * 500,
            Input {
                click: true,
                ..Default::default()
            },
        )
    }
    let after = look(&mut b);
    assert_eq!(before.0, after.0);
    assert!(before.1 > 16 && after.1 > 16, "{before:?} {after:?}");
    assert!(b.save(4));
    let read = |n| {
        softpal_core::save::SaveFile::parse(&std::fs::read(g.0.join(format!("save/save{n:03}.dat"))).unwrap())
            .unwrap()
    };
    let (x, y) = (read(3), read(4));
    assert_eq!((x.effects, &x.window.body), (y.effects, &y.window.body));
    assert_eq!(
        (x.window.mode, x.effects[1], x.effects[3]),
        (1, Some([1, 0, 40, 100]), Some([0, 20, 30, 500]))
    );
}

#[test]
fn window_buttons_wait_for_the_text() {
    let g = Game::new("window");
    let flush = call(0x16, 1, &[]);
    let button = |g| call(8, 3, &[g, 0, 1, 0, 0, 0, 0]);
    let mut s = [
        call(8, 0, &[0, NONE, NONE]),
        call(8, 0, &[1, NONE, NONE]),
        call(2, 0, &[10, 0, 0, 100, 50, 0, 0, 2]),
        call(2, 5, &[0]),
        button(0),
        button(1),
        flush,
        call(7, 0, &[1000, 0]),
    ]
    .concat();
    s.extend([call(2, 2, &[NONE, NONE, 16, 0])].concat());
    let mut e = g.script(&s);
    let shown = |e: &Engine| {
        e.sprite_list()
            .iter()
            .filter(|l| l.contains("WHITE"))
            .map(|l| l.contains("visible=true"))
            .collect::<Vec<_>>()
    };
    for t in 0..10 {
        e.tick(t * 50, Input::default())
    }
    assert_eq!(shown(&e), [false, true], "{:?}", e.sprite_list());
    for t in 10..60 {
        e.tick(t * 50, Input::default())
    }
    assert_eq!(shown(&e), [true, true], "{:?}", e.sprite_list());
}

#[test]
fn a_name_can_be_entered() {
    let g = Game::new("name");
    // Asks for a name, waits for a click, checks and keeps it.
    let s = [
        call(0x12, 0x16, &[16, 4, 10, 10, 100, 30, 20]),
        call(7, 1, &[-1]),
        call(0x12, 0x18, &[]),
        call(0x12, 0x17, &[]),
        call(0x12, 2, &[]),
        call(7, 0, &[60_000, 0]),
    ]
    .concat();
    let mut e = g.script(&s);
    e.tick(0, Input::default());
    e.tick(
        50,
        Input {
            typed: "\u{8}\u{8}\u{8}\u{8}\u{8}\u{8}\u{8}\u{8}太郎次郎三".into(),
            ..Default::default()
        },
    );
    e.render(&mut vec![0; (width() * height()) as usize]);
    e.tick(
        100,
        Input {
            click: true,
            ..Default::default()
        },
    );
    assert_eq!(e.player_name(), "太郎次郎");
}

fn frame(e: &mut Engine) -> Vec<u32> {
    let mut out = vec![0; (width() * height()) as usize];
    e.render(&mut out);
    out
}
fn at(f: &[u32], x: i32, y: i32) -> u32 {
    f[(y * width() as i32 + x) as usize] & 0xff_ffff
}

#[test]
fn labels_have_a_size_and_colors() {
    let g = Game::new("label");
    // Text 28 has a header; its picture is measured before anything has been drawn, and moved to that place.
    let measured = |f| [call(3, f, &[5]), vec![0x1001f, 0x4000_0001]].concat();
    let s = [
        call(9, 0x13, &[0xff0000, 0]),
        call(3, 0x16, &[5, 28, 0, 0, 0]),
        vec![0x1001f, 0],
        measured(0x1e),
        measured(0x1d),
        call(3, 0xe, &[5]),
        call(0x16, 1, &[]),
        call(7, 0, &[1000, 0]),
    ]
    .concat();
    let mut e = g.script(&s);
    for t in 0..4 {
        e.tick(t * 50, Input::default())
    }
    let f = frame(&mut e);
    let white: Vec<i32> = (0..f.len() as i32)
        .filter(|i| f[*i as usize] & 0xff_ffff == 0xff_ffff)
        .collect();
    let (x0, x1) = (
        white.iter().map(|i| i % width() as i32).min().unwrap(),
        white.iter().map(|i| i % width() as i32).max().unwrap(),
    );
    let (y0, y1) = (
        white.first().unwrap() / width() as i32,
        white.last().unwrap() / width() as i32,
    );
    let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
    assert_eq!(h, 22);
    assert_eq!((x0, y0), (w, h), "a picture is as large as it said");
    assert!(
        (y0..=y1).any(|y| (x0..=x1).any(|x| at(&f, x, y) == 0xff0000)),
        "no text"
    );
}

/// Shows three messages with 1, 2 and 1 lines, then the history.
fn history(g: &Game, pos: i32) -> Vec<u32> {
    let say = |t| call(2, 2, &[NONE, NONE, t, 0]);
    let s = [
        call(9, 0x13, &[0xffffff, 0]),
        call(2, 0, &[10, 0, 0, 100, 150, 0, 0, 2]),
        say(64),
        say(16),
        say(64),
        call(2, 3, &[0]),
        call(0xe, 0, &[0, 0, 0, 0, 0, 0, 10, 0xffffff, 0xff0000, NONE]),
        say(64),
        say(16),
        say(64),
        call(2, 3, &[0]),
        call(0xe, 1, &[]),
        call(0xe, 4, &[pos]),
        call(7, 0, &[60_000, 0]),
    ]
    .concat();
    let mut e = g.script(&s);
    for t in 0..400 {
        e.tick(
            t * 50,
            Input {
                click: t % 3 == 2 && t < 300,
                ..Default::default()
            },
        )
    }
    frame(&mut e)
}
/// Runs of rows that contain something.
fn rows(f: &[u32]) -> Vec<(i32, i32)> {
    let mut v: Vec<(i32, i32)> = vec![];
    for y in 0..height() as i32 {
        if !(0..width() as i32).any(|x| at(f, x, y) != 0) {
            continue;
        }
        match v.last_mut() {
            Some(r) if r.1 == y => r.1 = y + 1,
            _ => v.push((y, y + 1)),
        }
    }
    v
}

#[test]
fn history_piles_up_from_the_bottom() {
    let g = Game::new("history");
    let (newest, older) = (rows(&history(&g, 0)), rows(&history(&g, 1)));
    // One, two and one lines; the newest entry leaves the view when scrolling.
    assert_eq!((newest.len(), older.len()), (4, 3), "{newest:?} {older:?}");
    assert!(
        newest[3].1 > height() as i32 - 30 && older[2].1 > height() as i32 - 30,
        "{newest:?} {older:?}"
    );
    // Now the entry with two lines is the lowest one.
    assert!(
        older[2].0 - older[1].0 < newest[3].0 - newest[2].0,
        "{newest:?} {older:?}"
    );
}

#[test]
fn choices_hide_with_the_text() {
    let g = Game::new("choice");
    let s = [
        call(2, 0, &[10, 0, 0, 100, 50, 0, 0, 2]),
        call(6, 0, &[1, 0xffffff, 0xffffff, 0]),
        call(6, 2, &[64, 0, 100, 100, 3, 0]),
        call(6, 2, &[64, 0, 100, 140, 3, 0]),
    ]
    .concat();
    let mut e = g.script(&[s.clone(), call(6, 3, &[0])].concat());
    e.tick(0, Input::default());
    assert_ne!(at(&frame(&mut e), 101, 101), 0);
    // The arrow keys carry the pointer along.
    e.tick(
        50,
        Input {
            keys: softpal_core::engine::keys::DOWN,
            ..Default::default()
        },
    );
    assert!(
        e.events
            .iter()
            .any(|v| matches!(v, softpal_core::engine::Event::Pointer(102, 102))),
        "{:?}",
        e.events
    );
    drop(e);
    let mut e = g.script(&[s, call(2, 3, &[0]), call(7, 0, &[1000, 0])].concat());
    e.tick(0, Input::default());
    assert_eq!(at(&frame(&mut e), 101, 101), 0);
}

#[test]
fn text_appears_from_the_left() {
    let g = Game::new("reveal");
    let s = [
        call(9, 0x13, &[0xffffff, 0]),
        call(2, 0, &[10, 0, 0, 200, 50, 0, 0, 2]),
        call(2, 2, &[NONE, NONE, 72, 1000]),
    ]
    .concat();
    let mut e = g.script(&s);
    e.tick(0, Input::default());
    let right = |e: &mut Engine, t| {
        e.tick(t, Input::default());
        let f = frame(e);
        (0..f.len() as i32)
            .filter(|i| f[*i as usize] & 0xff_ffff != 0)
            .map(|i| i % width() as i32)
            .max()
            .unwrap_or(-1)
    };
    let (a, b, c) = (right(&mut e, 150), right(&mut e, 300), right(&mut e, 2000));
    assert!(a < b && b < c, "{a} {b} {c}");
}

#[test]
fn a_wait_can_be_endless() {
    let g = Game::new("wait");
    let mut e = g.script(
        &[
            call(7, 0, &[-1, 1]),
            call(3, 3, &[1, 0, 5, 5, 0]),
            call(0x16, 1, &[]),
            call(7, 0, &[-1, 0]),
        ]
        .concat(),
    );
    for t in 0..100 {
        e.tick(t * 100, Input::default())
    }
    let shown = |e: &Engine| e.sprite_list().iter().any(|l| l.contains("WHITE"));
    assert!(!shown(&e));
    for t in 100..200 {
        e.tick(
            t * 100,
            Input {
                click: true,
                ..Default::default()
            },
        )
    }
    assert!(shown(&e) && !e.finished());
}

#[test]
fn a_click_leaves_the_button_first() {
    let g = Game::new("leave");
    let ret = vec![0x10018];
    let main = [
        call(8, 0, &[0, NONE, NONE]),
        call(8, 3, &[0, 0, 1, 1, 2, 3, 1]),
        call(0x16, 1, &[]),
        call(7, 0, &[-1, 0]),
    ]
    .concat();
    // Entering shows sprite 1, leaving replaces it by 2 and a click replaces that by 3.
    let step = |new: i32| {
        [
            call(3, 5, &[new - 1]),
            call(3, 3, &[1, new, 50 * new, 50, 0]),
            ret.clone(),
        ]
        .concat()
    };
    let (over, leave) = (step(1), step(2));
    let at = |n: usize| (n * 4) as u32;
    let points = [
        0,
        0,
        0,
        0,
        0,
        at(main.len() + over.len()),
        at(main.len()),
        at(main.len() + over.len() + leave.len()),
    ];
    g.put(
        "POINT.DAT",
        &points.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<u8>>(),
    );
    let mut e = g.script(&[main, over, leave, step(3)].concat());
    let places = |e: &Engine| {
        e.sprite_list()
            .iter()
            .filter(|l| l.contains("WHITE") && l.contains(", 50)"))
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut go = |t, mouse, click| {
        e.tick(
            t,
            Input {
                mouse,
                click,
                ..Default::default()
            },
        );
        places(&e)
            .iter()
            .map(|l| l.split(' ').nth(1).unwrap().to_string())
            .collect::<Vec<_>>()
    };
    go(0, (300, 100), false);
    go(100, (300, 100), false);
    assert_eq!(go(200, (1, 1), false), ["0x1"]);
    assert_eq!(go(300, (1, 1), false), ["0x1"]);
    // The button acts one frame after the press, and one handler runs per frame.
    assert_eq!(go(400, (1, 1), true), ["0x1"]);
    assert_eq!(go(416, (1, 1), false), ["0x2"]);
    // The pointer is still there, which counts again after a moment.
    assert_eq!(go(450, (1, 1), false), ["0x3"]);
    assert_eq!(go(600, (1, 1), false), ["0x1", "0x3"]);
    assert_eq!(go(800, (300, 100), false), ["0x2", "0x3"]);
}

#[test]
fn a_reset_takes_everything_down() {
    let g = Game::new("reset");
    let s = [
        call(8, 0, &[0, NONE, NONE]),
        call(8, 3, &[0, 0, 1, 0, 0, 0, 0]),
        call(3, 3, &[1, 5, 20, 20, 0]),
        call(2, 0, &[10, 0, 0, 100, 50, 0, 0, 2]),
        call(2, 2, &[NONE, NONE, 16, 0]),
        call(0x16, 1, &[]),
        vec![0x10019],
        // The script continues here and may use the same places again.
        call(8, 0, &[0, NONE, NONE]),
        call(8, 3, &[0, 1, 1, 0, 0, 0, 0]),
        call(0x16, 1, &[]),
        call(7, 0, &[60_000, 0]),
    ]
    .concat();
    let mut e = g.script(&s);
    e.tick(0, Input::default());
    let white = |e: &Engine| e.sprite_list().iter().filter(|l| l.contains("WHITE")).count();
    assert_eq!((white(&e), e.button_list().len()), (2, 1));
    for t in 1..40 {
        e.tick(
            t * 100,
            Input {
                mouse: (300, 100),
                click: t % 3 == 0,
                ..Default::default()
            },
        )
    }
    assert_eq!(
        (white(&e), e.button_list().len()),
        (1, 1),
        "{:?}",
        e.sprite_list()
    );
    assert!(e.status().contains("text=\"\""), "{}", e.status());
}

#[test]
fn a_handler_can_end_the_wait() {
    // Right click runs a handler, which cancels a wait that a click would not end.
    let run = |cancel: bool| {
        let g = Game::new(&format!("cancel{cancel}"));
        let main = [
            call(0xc, 0, &[0, 1, 0]),
            call(7, 0, &[60_000, 0]),
            call(3, 3, &[1, 1, 20, 20, 0]),
            call(0x16, 1, &[]),
            call(7, 0, &[60_000, 0]),
        ]
        .concat();
        let handler = [if cancel { call(7, 6, &[]) } else { vec![] }, vec![0x10018]].concat();
        g.put(
            "POINT.DAT",
            &[0, 0, 0, 0, 0, 0, 0, (main.len() * 4) as u32]
                .iter()
                .flat_map(|p| p.to_le_bytes())
                .collect::<Vec<u8>>(),
        );
        let mut e = g.script(&[main, handler].concat());
        for t in 0..8 {
            e.tick(
                t * 100,
                Input {
                    right: t == 3,
                    ..Default::default()
                },
            )
        }
        e.sprite_list().iter().filter(|l| l.contains("WHITE")).count()
    };
    assert_eq!((run(false), run(true)), (0, 1));
}

#[test]
fn sounds_while_skipping() {
    use softpal_core::engine::Event;
    let g = Game::new("skip");
    g.put("WHITE.OGG", b"x");
    let s = [
        call(9, 7, &[1]),
        call(9, 0, &[1]),
        call(4, 0, &[0, 1, 5, 1600, 0, 0, 0]),
        call(5, 2, &[1, 1, 0, 0, 0]),
        call(5, 2, &[2, 1, 5, 700, 0]),
        call(5, 3, &[2, 500]),
        call(4, 1, &[0, 3200]),
        call(7, 0, &[60_000, 0]),
    ]
    .concat();
    let mut e = g.script(&s);
    e.tick(0, Input::default());
    let seen: Vec<_> = e
        .events
        .iter()
        .filter_map(|e| match e {
            Event::Play { ch, fade, .. } => Some((true, *ch, *fade)),
            Event::Stop { ch, fade, .. } => Some((false, *ch, *fade)),
            _ => None,
        })
        .collect();
    // Music fades 16 times as fast, a single effect is left out, a repeated one fades in as usual and stops at once.
    assert_eq!(
        seen,
        [(true, 0, 100), (true, 2, 700), (false, 2, 0), (false, 0, 200)]
    );
}

#[test]
fn a_group_in_use_is_kept() {
    let g = Game::new("group");
    let mut e = g.script(
        &[
            call(8, 0, &[0, NONE, NONE]),
            call(8, 3, &[0, 0, 1, 0, 0, 0, 0]),
            call(8, 0, &[0, NONE, NONE]),
            call(7, 0, &[60_000, 0]),
        ]
        .concat(),
    );
    e.tick(0, Input::default());
    assert_eq!(e.button_list().len(), 1);
}

#[test]
fn a_scene_skip_ends_with_a_reload() {
    let g = Game::new("skipend");
    // The routine that runs after loading shows a picture; the skip passes over a long wait before.
    let main = [
        call(0xa, 0x18, &[1]),
        call(9, 0x33, &[0]),
        call(7, 0, &[60_000, 0]),
        call(9, 0x34, &[]),
        call(7, 0, &[60_000, 0]),
    ]
    .concat();
    let after = [call(3, 3, &[1, 1, 20, 20, 0]), call(0x16, 1, &[]), vec![0x10018]].concat();
    g.put(
        "POINT.DAT",
        &[0, 0, 0, 0, 0, 0, 0, (main.len() * 4) as u32]
            .iter()
            .flat_map(|p| p.to_le_bytes())
            .collect::<Vec<u8>>(),
    );
    let mut e = g.script(&[main.clone(), after].concat());
    for t in 0..10 {
        e.tick(t * 100, Input::default())
    }
    assert_eq!(
        e.sprite_list().iter().filter(|l| l.contains("WHITE")).count(),
        1,
        "{}",
        e.status()
    );
    assert!(
        e.status().contains(&format!("pc={} ", main.len() + 7))
            || e.status().contains(&format!("pc={} ", main.len() + 3)),
        "{}",
        e.status()
    );
}

#[test]
fn the_waiting_icon_leaves_while_text_appears() {
    let g = Game::new("autoicon");
    // Auto mode, two texts in a row that take two seconds each to appear.
    let s = [
        call(2, 0, &[10, 0, 0, 100, 150, 0, 0, 2]),
        call(2, 1, &[0, 1, NONE, NONE]),
        call(2, 1, &[2, 1, NONE, NONE]),
        call(9, 2, &[1]),
        call(2, 2, &[NONE, NONE, 16, 2000]),
        call(2, 2, &[NONE, NONE, 16, 2000]),
        call(7, 0, &[60_000, 0]),
    ]
    .concat();
    let mut e = g.script(&s);
    let mut seen = vec![];
    for t in 0..80 {
        e.tick(t * 100, Input::default());
        let on: Vec<_> = e
            .sprite_list()
            .iter()
            .filter(|l| l.contains("visible=true"))
            .filter_map(|l| l.split(' ').nth(1).map(str::to_string))
            .filter(|n| n == "0x3e9" || n == "0x3eb")
            .collect();
        if seen.last() != Some(&on) {
            seen.push(on)
        }
    }
    let auto = vec!["0x3eb".to_string()];
    assert_eq!(
        seen,
        [vec![], auto.clone(), vec![], auto, vec![]],
        "{}",
        e.status()
    );
}

#[test]
fn a_jump_shows_nothing_on_its_way() {
    let g = Game::new("jumpview");
    // A picture before the jump, another one on the way and none behind it.
    let s = [
        call(3, 3, &[1, 1, 20, 20, 0]),
        call(0x16, 1, &[]),
        call(9, 0x33, &[0]),
        call(3, 3, &[1, 2, 400, 20, 0]),
        call(0x16, 1, &[]),
        call(7, 0, &[60_000, 0]),
        call(3, 5, &[2]),
        call(3, 5, &[1]),
        call(9, 0x34, &[]),
        call(0x16, 1, &[]),
        call(7, 0, &[60_000, 0]),
    ]
    .concat();
    let mut e = g.script(&s);
    let mut seen = vec![];
    for t in 0..12 {
        e.tick(t * 16, Input::default());
        let f = frame(&mut e);
        let v = (at(&f, 25, 25) != 0, at(&f, 405, 25) != 0);
        if seen.last() != Some(&v) {
            seen.push(v)
        }
    }
    assert!(seen.iter().all(|v| !v.1), "{seen:?}");
    assert_eq!(seen.last(), Some(&(false, false)), "{seen:?} {}", e.status());
}

#[test]
fn a_dialog_covers_the_sample_text() {
    let g = Game::new("sample");
    // A picture of 4x4, one level nearer than the sample.
    let look = |x: i32, y: i32| {
        let mut e = g.script(
            &[
                call(2, 0, &[10, 0, 0, 100, 150, 0, 0, 2]),
                call(2, 0x19, &[16, 100, 100, 200, 30]),
                call(3, 7, &[-1]),
                call(3, 3, &[1, 1, x, y, 0]),
                call(0x16, 1, &[]),
                call(7, 0, &[60_000, 0]),
            ]
            .concat(),
        );
        for t in 0..3 {
            e.tick(t * 4000, Input::default())
        }
        frame(&mut e)
    };
    let all = |x: i32, y: i32| (0..16).map(move |i| (x + i % 4, y + i / 4));
    let free = look(0, 0);
    // Where the edge of a letter is, the picture hides it.
    let (x, y) = (100..130)
        .flat_map(|y| (100..130).map(move |x| (x, y)))
        .find(|&(x, y)| all(x, y).any(|p| at(&free, p.0, p.1) != at(&free, x, y)))
        .unwrap();
    let covered = look(x, y);
    assert!(
        all(x, y).all(|p| at(&covered, p.0, p.1) == 0xff_ffff),
        "the sample shows through"
    );
}

#[test]
fn a_reload_is_covered_from_the_first_frame() {
    let g = Game::new("cover");
    // Behind the jump there is a picture, and the routine that runs after loading puts another one on it.
    let main = [
        call(0xa, 0x18, &[1]),
        call(9, 0x33, &[0]),
        call(3, 3, &[1, 5, 20, 20, 0]),
        call(0x16, 1, &[]),
        call(9, 0x34, &[]),
        call(7, 0, &[60_000, 0]),
    ]
    .concat();
    let after = [call(3, 3, &[1, 1, 60, 20, 0]), call(0x16, 1, &[]), vec![0x10018]].concat();
    g.put(
        "POINT.DAT",
        &[0, 0, 0, 0, 0, 0, 0, (main.len() * 4) as u32]
            .iter()
            .flat_map(|p| p.to_le_bytes())
            .collect::<Vec<u8>>(),
    );
    let mut e = g.script(&[main, after].concat());
    for t in 0..10 {
        e.tick(t * 16, Input::default());
        let f = frame(&mut e);
        assert_eq!(
            at(&f, 21, 21) != 0,
            at(&f, 61, 21) != 0,
            "frame {t} {:?} {}",
            e.sprite_list(),
            e.status()
        );
    }
    assert_ne!(at(&frame(&mut e), 61, 21), 0);
}

#[test]
fn a_text_without_a_speaker_never_shows_the_plate() {
    let g = Game::new("plate");
    let s = [
        call(8, 0, &[0, NONE, NONE]),
        call(2, 0, &[10, 0, 0, 100, 50, 0, 0, 0]),
        call(2, 5, &[0]),
        call(8, 3, &[0, 0, 1, 0, 0, 0, 0]),
        call(8, 0x12, &[0, 0, 4]),
        call(2, 2, &[NONE, NONE, 16, 0]),
    ]
    .concat();
    let mut e = g.script(&s);
    for t in 0..10 {
        e.tick(t * 16, Input::default());
        assert!(
            !e.sprite_list()
                .iter()
                .any(|l| l.contains("WHITE") && l.contains("visible=true")),
            "frame {t}: {:?}",
            e.sprite_list()
        );
    }
}

/// A script that waits after `main`, with handlers at labels 1.. that each put a picture into the slot of their number.
fn with_handlers(g: &Game, main: Vec<u32>, count: i32) -> Engine {
    let mut s = [main, call(0x16, 1, &[]), call(7, 0, &[-1, 0])].concat();
    let mut points = [0u32; 8];
    for l in 1..=count {
        points[8 - l as usize] = s.len() as u32 * 4;
        s.extend([call(3, 3, &[1, l, 50 * l, 50, 0]), vec![0x10018]].concat());
    }
    g.put(
        "POINT.DAT",
        &points.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<u8>>(),
    );
    g.script(&s)
}
/// Which of the handlers above have run.
fn ran(e: &Engine) -> Vec<String> {
    e.sprite_list()
        .iter()
        .filter(|l| l.contains("WHITE") && l.contains(", 50)"))
        .map(|l| l.split(' ').nth(1).unwrap().to_string())
        .collect()
}

#[test]
fn a_button_acts_after_its_sound() {
    let g = Game::new("clicksound");
    let mut ogg = vec![0u8; 44];
    ogg[40..].copy_from_slice(&1000u32.to_le_bytes());
    ogg.extend(b"OggS\0\0");
    ogg.extend(300u64.to_le_bytes());
    g.put("WHITE.OGG", &ogg);
    let mut e = with_handlers(
        &g,
        [
            call(8, 0, &[0, NONE, 1]),
            call(8, 3, &[0, 0, 1, 1, 0, 0, 1]),
            call(0xc, 0, &[0, 2, 0]),
        ]
        .concat(),
        2,
    );
    let at = |click, right| Input {
        mouse: (1, 1),
        click,
        right,
        ..Default::default()
    };
    e.tick(0, at(false, false));
    e.tick(100, at(true, false));
    assert!(ran(&e).is_empty());
    // Shortcuts are not taken meanwhile.
    e.tick(300, at(false, true));
    assert!(ran(&e).is_empty());
    e.tick(390, at(false, false));
    assert!(ran(&e).is_empty());
    e.tick(400, at(false, false));
    assert_eq!(ran(&e), ["0x1"]);
    // Everything rests for a moment.
    e.tick(450, at(false, true));
    assert_eq!(ran(&e), ["0x1"]);
    e.tick(550, at(false, true));
    assert_eq!(ran(&e), ["0x1", "0x2"]);
}

#[test]
fn a_disabled_button_covers_those_behind() {
    let b = |i, l| call(8, 3, &[0, i, 1, l, 0, 0, 1]);
    for (off, want) in [(0, vec!["0x2"]), (1, vec![])] {
        let g = Game::new(&format!("behind{off}"));
        let mut e = with_handlers(
            &g,
            [
                call(8, 0, &[0, NONE, NONE]),
                b(0, 1),
                b(1, 2),
                call(8, 0xf, &[0, 1, 1 - off]),
            ]
            .concat(),
            2,
        );
        for t in 0..8 {
            e.tick(
                t * 100,
                Input {
                    mouse: (1, 1),
                    click: t == 2,
                    ..Default::default()
                },
            )
        }
        assert_eq!(ran(&e), want);
        // Nothing is pointed at from outside of the window.
        e.tick(
            1000,
            Input {
                mouse: (-1, -1),
                ..Default::default()
            },
        );
        assert!(e.button_list().iter().all(|l| l.contains("look=0")));
    }
}

#[test]
fn shortcuts_need_a_handler_and_free_keys() {
    use softpal_core::engine::keys::{F1, SHIFT, UP};
    let g = Game::new("shortcut");
    let mut e = with_handlers(
        &g,
        [call(0xc, 0, &[4, 0, 0]), call(0xc, 0, &[17, 1, 0])].concat(),
        1,
    );
    e.tick(0, Input::default());
    // F1 has no handler, which does not concern the keys after it.
    e.tick(
        100,
        Input {
            keys: F1,
            ..Default::default()
        },
    );
    assert!(ran(&e).is_empty());
    e.tick(
        200,
        Input {
            held: SHIFT,
            ..Default::default()
        },
    );
    e.tick(
        300,
        Input {
            held: SHIFT,
            keys: UP,
            ..Default::default()
        },
    );
    assert!(ran(&e).is_empty());
    e.tick(400, Input::default());
    e.tick(
        500,
        Input {
            keys: UP,
            ..Default::default()
        },
    );
    assert_eq!(ran(&e), ["0x1"]);
}

#[test]
fn a_slider_lets_go_with_the_mouse_button() {
    let g = Game::new("slider");
    // Repeats until (8,0xc) returns something else than 0.
    let head = [call(8, 0, &[0, NONE, NONE]), call(8, 3, &[0, 0, 1, 0, 0, 0, 1])].concat();
    let drag = [
        call(8, 0xb, &[0, 0]),
        call(8, 9, &[0, 0, 100, 0, 1]),
        call(8, 0xc, &[0, 0]),
    ]
    .concat();
    let places = |down: &[bool]| {
        let mut e = g.script(
            &[
                head.clone(),
                drag.clone(),
                drag[drag.len() - 7..].to_vec(),
                call(3, 3, &[1, 1, 50, 50, 0]),
                call(0x16, 1, &[]),
                call(7, 0, &[-1, 0]),
            ]
            .concat(),
        );
        down.iter()
            .enumerate()
            .map(|(t, d)| {
                e.tick(
                    t as u64 * 16,
                    Input {
                        mouse: (40, 1),
                        mouse_down: *d,
                        ..Default::default()
                    },
                );
                !ran(&e).is_empty()
            })
            .collect::<Vec<_>>()
    };
    // Already released: it is over without waiting for another frame.
    assert_eq!(places(&[false])[0], true);
}

#[test]
fn full_screen_is_left_to_the_script() {
    use softpal_core::engine::Event;
    let g = Game::new("screen");
    let mut e = g.script(&call(7, 0, &[-1, 0]));
    e.tick(0, Input::default());
    e.events.clear();
    e.toggle_screen(false);
    assert!(matches!(e.events[..], [Event::Fullscreen(true)]));
}

#[test]
fn only_repeating_buttons_repeat() {
    // Whether the button is still being pressed a second after the mouse button went down for good.
    for (flags, many) in [(1, false), (2, true)] {
        let g = Game::new(&format!("repeat{flags}"));
        let main = [
            call(8, 0, &[0, NONE, NONE]),
            call(8, 3, &[0, 0, 1, 1, 0, 0, flags]),
            call(0x16, 1, &[]),
            call(7, 0, &[-1, 0]),
        ]
        .concat();
        g.put(
            "POINT.DAT",
            &[0, 0, 0, 0, 0, 0, 0, main.len() as u32 * 4]
                .iter()
                .flat_map(|p| p.to_le_bytes())
                .collect::<Vec<u8>>(),
        );
        let mut e = g.script(&[main, vec![0x10018]].concat());
        e.tick(
            0,
            Input {
                mouse: (1, 1),
                ..Default::default()
            },
        );
        let mut presses = 0;
        for t in 1..100 {
            e.tick(
                t * 16,
                Input {
                    mouse: (1, 1),
                    click: t == 1,
                    mouse_down: true,
                    ..Default::default()
                },
            );
            presses += (t > 60 && e.button_list()[0].contains("look=2")) as i32;
        }
        assert_eq!(presses > 0, many, "{presses}");
    }
}
