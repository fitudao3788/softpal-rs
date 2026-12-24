//! Headless execution of a game with scripted input: `run <game> [--ms N] [--step N] [--trace] [--shots DIR]
//! [--save DIR] [--do MS:ACTION]... [--every MS:ACTION]... [--lazy] [--events]`; ACTION = click,X,Y | move,X,Y | ctrl | right | shot | status | load,N | save,N | pick,SEED |
//! dump,PAGE | view,PAGE | poke,REGION,INDEX,VALUE | hold,BIT | type,TEXT. `--between N`
//! also makes N pictures between two steps and checks them, `--gpu NAME`
//! paints everything with a graphics card too (`-` for the first one) and compares; `--big WxH` captures enlarged with both scalers. `--hash FILE` lists the frames. `--debug` turns on the debug functions of the script, `--size WxH` sets the screen size.
use softpal_core::tween::Motion;
use softpal_core::{
    engine::{Engine, Event, Input},
    render::{Frame, Layer},
    scene::{height, width},
};
use softpal_gpu::{Gpu, Scaler};
use std::{path::Path, time::Instant};

mod between;
mod compare;

use between::*;
use compare::*;

pub fn write_png(path: &Path, px: &[u32]) -> Result<(), String> {
    write_png_of(path, px, (width(), height()))
}

fn write_png_of(path: &Path, px: &[u32], (w, h): (u32, u32)) -> Result<(), String> {
    let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    e.set_color(png::ColorType::Rgb);
    e.set_compression(png::Compression::Fast);
    let d: Vec<u8> = px
        .iter()
        .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
        .collect();
    e.write_header()
        .and_then(|mut w| w.write_image_data(&d))
        .map_err(|e| e.to_string())
}

const SHARP: f32 = 0.8;

pub fn run(game: &str, args: &[String]) -> Result<(), String> {
    let (mut ms, mut step, mut trace, mut shots, mut save) = (
        10_000u64,
        16u64,
        None,
        "shots".to_string(),
        std::env::temp_dir()
            .join("softpal-headless")
            .display()
            .to_string(),
    );
    let (mut todo, mut every, mut events, mut lazy, mut debug) = (vec![], vec![], false, false, false);
    let (mut gpu, mut big): (Option<Compare>, Option<(u32, u32)>) = (None, None);
    let mut hash: Option<std::io::BufWriter<std::fs::File>> = None;
    let mut between = 0u32;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut v = || it.next().cloned().ok_or(format!("{a} needs a value"));
        let act = |s: String| {
            s.split_once(':')
                .and_then(|(t, a)| Some((t.parse::<u64>().ok()?, a.to_string())))
                .ok_or(format!("bad action {s}"))
        };
        match a.as_str() {
            "--ms" => ms = v()?.parse().map_err(|_| "bad --ms")?,
            "--step" => step = v()?.parse::<u64>().map_err(|_| "bad --step")?.max(1),
            "--trace" => trace = Some(0),
            "--trace-from" => trace = Some(v()?.parse().map_err(|_| "bad --trace-from")?),
            "--events" => events = true,
            "--lazy" => lazy = true,
            "--hash" => {
                hash = Some(std::io::BufWriter::new(
                    std::fs::File::create(v()?).map_err(|e| e.to_string())?,
                ))
            }
            "--gpu" => {
                let n = v()?;
                gpu = Some(Compare::new(Some(n.as_str()).filter(|n| *n != "-"))?)
            }
            "--between" => between = v()?.parse().map_err(|_| "bad --between")?,
            "--big" => {
                let s = v()?;
                big = Some(
                    s.split_once('x')
                        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                        .ok_or("bad --big")?,
                )
            }
            "--debug" => debug = true,
            "--size" => {
                let s = v()?;
                let (w, h) = s
                    .split_once('x')
                    .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                    .ok_or("bad --size")?;
                softpal_core::engine::force_size(w, h)
            }
            "--shots" => shots = v()?,
            "--save" => save = v()?,
            "--do" => todo.push(act(v()?)?),
            "--every" => every.push(act(v()?)?),
            _ => return Err(format!("unknown option {a}")),
        }
    }
    let t0 = Instant::now();
    let mut e = Engine::new(Path::new(game), Path::new(&save))?;
    e.debug = debug;
    println!("startup {:.1} ms", t0.elapsed().as_secs_f64() * 1e3);
    let mut frame = vec![0u32; (width() * height()) as usize];
    let (mut mouse, mut ticks, mut draws) = ((0, 0), vec![], vec![]);
    let (mut motion, mut before, mut moved) = (Motion::default(), e.frame(), Moved::default());
    let (mut t, mut picks, mut down) = (0, 0u64, false);
    while t < ms && !e.finished() {
        let mut acts: Vec<String> = todo
            .iter()
            .filter(|a| a.0 / step == t / step)
            .map(|a| a.1.clone())
            .collect();
        acts.extend(
            every
                .iter()
                .filter(|a| t > 0 && t / a.0 != (t - step.min(t)) / a.0)
                .map(|a| a.1.clone()),
        );
        let mut i = Input::default();
        let mut after = vec![];
        for a in &acts {
            let p: Vec<&str> = a.split(',').collect();
            let n = |k: usize| p.get(k).and_then(|v| v.parse().ok()).unwrap_or(0);
            match p[0] {
                "click" => {
                    if p.len() > 2 {
                        mouse = (n(1), n(2))
                    }
                    i.click = true
                }
                // Picks a pseudo-random choice; the argument selects the sequence.
                "pick" => {
                    let c = e.choice_positions();
                    if !c.is_empty() {
                        picks += 1;
                        let r = (picks + n(1) as u64 * 7919).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33;
                        let k = r as usize % c.len();
                        println!("{t:>8} pick {k} of {}", c.len());
                        (mouse, i.click) = ((c[k].0 + 8, c[k].1 + 8), true);
                    }
                }
                "move" => mouse = (n(1), n(2)),
                "wheel" => i.wheel = n(1),
                "key" => i.keys |= 1 << n(1).clamp(0, 31),
                "ctrl" => i.ctrl = true,
                "hold" => i.held |= 1 << n(1).clamp(0, 31),
                "type" => i.typed += &p[1..].join(","),
                "poke" => {
                    if !e.poke(n(1), n(2), n(3)) {
                        return Err(format!("bad address in {a}"));
                    }
                }
                "dump" | "view" => after.push(a.clone()),
                "right" => i.right = true,
                "down" => i.keys |= softpal_core::engine::keys::DOWN,
                "enter" => i.keys |= softpal_core::engine::keys::ENTER,
                "screen" => e.toggle_screen(n(1) != 0),
                "press" => {
                    mouse = (n(1), n(2));
                    (down, i.click) = (true, true)
                }
                "release" => down = false,
                "skip" => e.force_skip(),
                "load" => println!("load {}: {}", n(1), e.load(n(1))),
                "save" => println!("save {}: {}", n(1), e.save(n(1))),
                _ => after.push(p[0].to_string()),
            }
        }
        (i.mouse, i.mouse_down) = (mouse, down);
        e.trace = trace.is_some_and(|f| t >= f);
        let c = Instant::now();
        e.tick(t, i);
        ticks.push(c.elapsed().as_secs_f64() * 1e3);
        for ev in std::mem::take(&mut e.events) {
            if let Event::Pointer(x, y) = ev {
                mouse = (x, y)
            }
            if events {
                let s = format!("{ev:?}");
                println!("{t:>8} {}", s.chars().take(160).collect::<String>())
            }
        }
        // --lazy draws only what is captured: long logic runs do not need pixels.
        if !lazy || after.iter().any(|a| a == "shot") {
            let c = Instant::now();
            e.render(&mut frame);
            draws.push(c.elapsed().as_secs_f64() * 1e3);
            if let Some(g) = &mut gpu {
                g.frame(t, &e.frame(), &frame)?
            }
            if between > 0 {
                moved.step(
                    t,
                    &mut motion,
                    &std::mem::replace(&mut before, e.frame()),
                    &e.frame(),
                    between,
                    gpu.as_mut().map(|g| &mut g.gpu),
                )?
            }
            if let Some(f) = &mut hash {
                use std::io::Write;
                let h = frame.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, p| {
                    (h ^ (*p & 0xff_ffff) as u64).wrapping_mul(0x100_0000_01b3)
                });
                writeln!(f, "{t} {h:016x}").map_err(|e| e.to_string())?;
            }
        }
        for a in after {
            match a.as_str() {
                "shot" => {
                    std::fs::create_dir_all(&shots).map_err(|e| e.to_string())?;
                    write_png(&Path::new(&shots).join(format!("{t:08}.png")), &frame)?;
                    if let (Some(g), Some((w, h))) = (&mut gpu, big) {
                        for (n, s) in [("bilinear", Scaler::Bilinear), ("fsr", Scaler::Fsr)] {
                            write_png_of(
                                &Path::new(&shots).join(format!("{t:08}-{n}.png")),
                                &g.gpu.read(Some((w, h, s, SHARP)))?,
                                (w, h),
                            )?;
                        }
                    }
                }
                "status" => println!("{t:>8} {}", e.status()),
                "sprites" => e.sprite_list().iter().for_each(|s| println!("{t:>8} {s}")),
                "buttons" => e.button_list().iter().for_each(|b| println!("{t:>8} {b}")),
                v if v.starts_with("view,") => {
                    // The debug view as the player shows it, a page over the picture.
                    let p = v[5..].parse().map_err(|_| "bad view")?;
                    std::fs::create_dir_all(&shots).map_err(|e| e.to_string())?;
                    let mut f = (*e.frame()).clone();
                    e.draw_inspect(&mut f, p, 0);
                    write_png(&Path::new(&shots).join(format!("{t:08}-{p}.png")), &f.pixels())?;
                }
                _ => match a.strip_prefix("dump,").and_then(|p| p.parse().ok()) {
                    Some(p) => e.inspect(p).iter().for_each(|l| println!("{t:>8} {l}")),
                    None => return Err(format!("unknown action {a}")),
                },
            }
        }
        t += step;
    }
    println!("end {t} ms: {}", e.status());
    for (n, v) in [("tick", &mut ticks), ("render", &mut draws)] {
        if v.is_empty() {
            continue;
        }
        v.sort_by(f64::total_cmp);
        println!(
            "{n:>6}: mean {:.3} ms, p50 {:.3}, p99 {:.3}, max {:.3} ({} frames)",
            v.iter().sum::<f64>() / v.len() as f64,
            v[v.len() / 2],
            v[v.len() * 99 / 100],
            v[v.len() - 1],
            v.len()
        );
    }
    if let Some(g) = &gpu {
        g.report()
    }
    if between > 0 {
        moved.report()
    }
    for ((c, f), n) in &e.unimplemented {
        println!("unimplemented {c:x}:{f:x} {} x{n}", e.syscall_name(*c, *f))
    }
    e.fault.map_or(Ok(()), Err)
}
