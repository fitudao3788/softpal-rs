//! Plays a game without a window: `run <game> [options]`.
//!
//! * `--ms N`, `--step N`: how long, and how much time passes with each step
//! * `--size WxH`: size of the game's screen
//! * `--save DIR`, `--shots DIR`: where saves and pictures go
//! * `--do MS:ACTION`, `--every MS:ACTION`: input at a time, or again and again
//! * `--trace`, `--trace-from MS`: lists the system calls
//! * `--events`: lists sounds and other requests to the player
//! * `--hash FILE`: lists a hash of every picture
//! * `--lazy`: draws only what is captured
//! * `--debug`: turns on the debug functions of the script
//! * `--gpu NAME`: paints with a graphics card too and compares (`-` for the first one)
//! * `--big WxH`: captures enlarged with both scalers (needs `--gpu`)
//! * `--between N`: also makes and checks N pictures between two steps
//!
//! Actions:
//! * mouse: `click[,X,Y]` `press,X,Y` `release` `move,X,Y` `right` `wheel,N`
//! * keys: `key,BIT` `hold,BIT` `ctrl` `enter` `down` `type,TEXT`
//! * game: `pick[,SEED]` `skip` `load,N` `save,N` `screen,ON` `poke,REGION,INDEX,VALUE`
//! * output: `shot` `status` `sprites` `buttons` `dump,PAGE` `view,PAGE`
use softpal_core::tween::Motion;
use softpal_core::{
    engine::{Engine, Event, Input},
    render::{Frame, Layer},
    scene::{height, width},
};
use softpal_gpu::{Gpu, Scaler};
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
    time::Instant,
};

mod between;
mod compare;

use between::*;
use compare::*;

pub fn write_png(path: &Path, px: &[u32]) -> Result<(), String> {
    write_png_of(path, px, (width(), height()))
}

fn write_png_of(path: &Path, px: &[u32], (w, h): (u32, u32)) -> Result<(), String> {
    let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_compression(png::Compression::Fast);
    let d: Vec<u8> = px
        .iter()
        .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
        .collect();
    encoder
        .write_header()
        .and_then(|mut w| w.write_image_data(&d))
        .map_err(|e| e.to_string())
}

const SHARP: f32 = 0.8;

/// What the command line asks for.
struct Options {
    ms: u64,
    step: u64,
    /// Lists the system calls from this time on.
    trace: Option<u64>,
    events: bool,
    lazy: bool,
    debug: bool,
    hashes: Option<BufWriter<File>>,
    gpu: Option<Compare>,
    big: Option<(u32, u32)>,
    between: u32,
    shots: String,
    save: String,
    /// Actions at a time, and actions that repeat after it.
    todo: Vec<(u64, String)>,
    every: Vec<(u64, String)>,
}

fn parse_size(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

fn parse_action(text: &str) -> Result<(u64, String), String> {
    text.split_once(':')
        .and_then(|(at, action)| Some((at.parse().ok()?, action.to_string())))
        .ok_or(format!("bad action {text}"))
}

impl Options {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut options = Self {
            ms: 10_000,
            step: 16,
            trace: None,
            events: false,
            lazy: false,
            debug: false,
            hashes: None,
            gpu: None,
            big: None,
            between: 0,
            shots: "shots".into(),
            save: std::env::temp_dir()
                .join("softpal-headless")
                .display()
                .to_string(),
            todo: vec![],
            every: vec![],
        };
        let mut it = args.iter();
        while let Some(arg) = it.next() {
            let mut value = || it.next().cloned().ok_or(format!("{arg} needs a value"));
            match arg.as_str() {
                "--ms" => options.ms = value()?.parse().map_err(|_| "bad --ms")?,
                "--step" => options.step = value()?.parse::<u64>().map_err(|_| "bad --step")?.max(1),
                "--trace" => options.trace = Some(0),
                "--trace-from" => options.trace = Some(value()?.parse().map_err(|_| "bad --trace-from")?),
                "--events" => options.events = true,
                "--lazy" => options.lazy = true,
                "--hash" => {
                    options.hashes = Some(BufWriter::new(File::create(value()?).map_err(|e| e.to_string())?))
                }
                "--gpu" => {
                    let n = value()?;
                    options.gpu = Some(Compare::new(Some(n.as_str()).filter(|n| *n != "-"))?)
                }
                "--between" => options.between = value()?.parse().map_err(|_| "bad --between")?,
                "--big" => options.big = Some(parse_size(&value()?).ok_or("bad --big")?),
                "--debug" => options.debug = true,
                "--size" => {
                    let (w, h) = parse_size(&value()?).ok_or("bad --size")?;
                    softpal_core::engine::force_size(w, h)
                }
                "--shots" => options.shots = value()?,
                "--save" => options.save = value()?,
                "--do" => options.todo.push(parse_action(&value()?)?),
                "--every" => options.every.push(parse_action(&value()?)?),
                _ => return Err(format!("unknown option {arg}")),
            }
        }
        Ok(options)
    }

    /// The actions between the step before and this one.
    fn actions(&self, now: u64) -> Vec<String> {
        let mut acts: Vec<String> = self
            .todo
            .iter()
            .filter(|a| a.0 / self.step == now / self.step)
            .map(|a| a.1.clone())
            .collect();
        acts.extend(
            self.every
                .iter()
                .filter(|a| now > 0 && now / a.0 != (now - self.step.min(now)) / a.0)
                .map(|a| a.1.clone()),
        );
        acts
    }
}

/// Plays the game by the actions of the command line.
#[derive(Default)]
struct Player {
    mouse: (i32, i32),
    down: bool,
    picks: u64,
}

impl Player {
    /// Does what concerns the game and gives back what has to wait for its picture.
    fn act(
        &mut self,
        engine: &mut Engine,
        now: u64,
        actions: &[String],
        input: &mut Input,
    ) -> Result<Vec<String>, String> {
        let mut after = vec![];
        for action in actions {
            let p: Vec<&str> = action.split(',').collect();
            let number = |k: usize| p.get(k).and_then(|v| v.parse().ok()).unwrap_or(0);
            match p[0] {
                "click" => {
                    if p.len() > 2 {
                        self.mouse = (number(1), number(2))
                    }
                    input.click = true
                }
                // Picks a pseudo-random choice; the argument selects the sequence.
                "pick" => {
                    let choices = engine.choice_positions();
                    if !choices.is_empty() {
                        self.picks += 1;
                        let r =
                            (self.picks + number(1) as u64 * 7919).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33;
                        let k = r as usize % choices.len();
                        println!("{now:>8} pick {k} of {}", choices.len());
                        (self.mouse, input.click) = ((choices[k].0 + 8, choices[k].1 + 8), true);
                    }
                }
                "move" => self.mouse = (number(1), number(2)),
                "wheel" => input.wheel = number(1),
                "key" => input.keys |= 1 << number(1).clamp(0, 31),
                "ctrl" => input.ctrl = true,
                "hold" => input.held |= 1 << number(1).clamp(0, 31),
                "type" => input.typed += &p[1..].join(","),
                "poke" => {
                    if !engine.poke(number(1), number(2), number(3)) {
                        return Err(format!("bad address in {action}"));
                    }
                }
                "dump" | "view" => after.push(action.clone()),
                "right" => input.right = true,
                "down" => input.keys |= softpal_core::engine::keys::DOWN,
                "enter" => input.keys |= softpal_core::engine::keys::ENTER,
                "screen" => engine.toggle_screen(number(1) != 0),
                "press" => {
                    self.mouse = (number(1), number(2));
                    (self.down, input.click) = (true, true)
                }
                "release" => self.down = false,
                "skip" => engine.force_skip(),
                "load" => println!("load {}: {}", number(1), engine.load(number(1))),
                "save" => println!("save {}: {}", number(1), engine.save(number(1))),
                _ => after.push(p[0].to_string()),
            }
        }
        (input.mouse, input.mouse_down) = (self.mouse, self.down);
        Ok(after)
    }
}

/// Shows or stores what an action asks for.
fn answer(
    request: &str,
    engine: &mut Engine,
    now: u64,
    frame: &[u32],
    options: &mut Options,
) -> Result<(), String> {
    match request {
        "shot" => {
            std::fs::create_dir_all(&options.shots).map_err(|e| e.to_string())?;
            write_png(&Path::new(&options.shots).join(format!("{now:08}.png")), frame)?;
            if let (Some(g), Some((w, h))) = (&mut options.gpu, options.big) {
                for (n, scaler) in [("bilinear", Scaler::Bilinear), ("fsr", Scaler::Fsr)] {
                    write_png_of(
                        &Path::new(&options.shots).join(format!("{now:08}-{n}.png")),
                        &g.gpu.read(Some((w, h, scaler, SHARP)))?,
                        (w, h),
                    )?;
                }
            }
        }
        "status" => println!("{now:>8} {}", engine.status()),
        "sprites" => engine.sprite_list().iter().for_each(|s| println!("{now:>8} {s}")),
        "buttons" => engine.button_list().iter().for_each(|b| println!("{now:>8} {b}")),
        v if v.starts_with("view,") => {
            // The debug view as the player shows it, a page over the picture.
            let page = v[5..].parse().map_err(|_| "bad view")?;
            std::fs::create_dir_all(&options.shots).map_err(|e| e.to_string())?;
            let mut view = (*engine.frame()).clone();
            engine.draw_inspect(&mut view, page, 0);
            write_png(
                &Path::new(&options.shots).join(format!("{now:08}-{page}.png")),
                &view.pixels(),
            )?;
        }
        _ => match request.strip_prefix("dump,").and_then(|p| p.parse().ok()) {
            Some(p) => engine.inspect(p).iter().for_each(|l| println!("{now:>8} {l}")),
            None => return Err(format!("unknown action {request}")),
        },
    }
    Ok(())
}

pub fn run(game: &str, args: &[String]) -> Result<(), String> {
    let mut options = Options::parse(args)?;
    let launched = Instant::now();
    let mut engine = Engine::new(Path::new(game), Path::new(&options.save))?;
    engine.debug = options.debug;
    println!("startup {:.1} ms", launched.elapsed().as_secs_f64() * 1e3);
    let mut frame = vec![0u32; (width() * height()) as usize];
    let (mut player, mut ticks, mut draws) = (Player::default(), vec![], vec![]);
    let (mut motion, mut before, mut moved) = (Motion::default(), engine.frame(), Moved::default());
    let mut t = 0;
    while t < options.ms && !engine.finished() {
        let mut input = Input::default();
        let after = player.act(&mut engine, t, &options.actions(t), &mut input)?;
        engine.trace = options.trace.is_some_and(|from| t >= from);
        let started = Instant::now();
        engine.tick(t, input);
        ticks.push(started.elapsed().as_secs_f64() * 1e3);
        for event in std::mem::take(&mut engine.events) {
            if let Event::Pointer(x, y) = event {
                player.mouse = (x, y)
            }
            if options.events {
                let line = format!("{event:?}");
                println!("{t:>8} {}", line.chars().take(160).collect::<String>())
            }
        }
        // --lazy draws only what is captured: long logic runs do not need pixels.
        if !options.lazy || after.iter().any(|a| a == "shot") {
            let painting = Instant::now();
            engine.render(&mut frame);
            draws.push(painting.elapsed().as_secs_f64() * 1e3);
            if let Some(compare) = &mut options.gpu {
                compare.frame(t, &engine.frame(), &frame)?
            }
            if options.between > 0 {
                moved.step(
                    t,
                    &mut motion,
                    &std::mem::replace(&mut before, engine.frame()),
                    &engine.frame(),
                    options.between,
                    options.gpu.as_mut().map(|g| &mut g.gpu),
                )?
            }
            if let Some(hashes) = &mut options.hashes {
                let h = frame.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, p| {
                    (h ^ (*p & 0xff_ffff) as u64).wrapping_mul(0x100_0000_01b3)
                });
                writeln!(hashes, "{t} {h:016x}").map_err(|e| e.to_string())?;
            }
        }
        for request in after {
            if request == "resume" {
                // As if the player had been stopped here.
                let place = engine.place().ok_or("nothing to resume")?;
                engine = Engine::new(Path::new(game), Path::new(&options.save))?;
                println!("{t:>8} resumed after {} ms", engine.go_to(&place)?);
                continue;
            }
            answer(&request, &mut engine, t, &frame, &mut options)?
        }
        t += options.step;
    }
    println!("end {t} ms: {}", engine.status());
    for (name, v) in [("tick", &mut ticks), ("render", &mut draws)] {
        if v.is_empty() {
            continue;
        }
        v.sort_by(f64::total_cmp);
        println!(
            "{name:>6}: mean {:.3} ms, p50 {:.3}, p99 {:.3}, max {:.3} ({} frames)",
            v.iter().sum::<f64>() / v.len() as f64,
            v[v.len() / 2],
            v[v.len() * 99 / 100],
            v[v.len() - 1],
            v.len()
        );
    }
    if let Some(g) = &options.gpu {
        g.report()
    }
    if options.between > 0 {
        moved.report()
    }
    for ((c, f), n) in &engine.unimplemented {
        println!("unimplemented {c:x}:{f:x} {} x{n}", engine.syscall_name(*c, *f))
    }
    engine.fault.map_or(Ok(()), Err)
}
