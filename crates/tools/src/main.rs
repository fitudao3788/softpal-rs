mod run;
mod script;
use rayon::prelude::*;
use softpal_core::{
    pac::Assets,
    pgd,
    scene::{height, width},
    tables::Tables,
};
use std::{path::Path, time::Instant};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let r = match &a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["verify", dir] => verify(Path::new(dir)),
        ["run", dir, ..] => run::run(dir, &a[2..]).map_err(Into::into),
        ["check", dir] => script::check(Path::new(dir)),
        ["dis", dir, ..] => script::dis(Path::new(dir), a.get(2)),
        ["movie", file, ..] => movie(Path::new(file), a.get(2)),
        ["png", dir, name, out] => png_out(Path::new(dir), name, Path::new(out)),
        _ => Err("usage: softpal verify <game> | check <game> | dis <game> [from:to] | run <game> [options] | png <game> <name> <out.png> | movie <file.mpg> [out.yuv]".into()),
    };
    if let Err(e) = r {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

type R = Result<(), Box<dyn std::error::Error>>;

fn verify(dir: &Path) -> R {
    let a = Assets::open(dir)?;
    let t = Tables::load(&a)?;
    println!(
        "script {} words, entry {}, files {}, labels {}",
        t.code.len(),
        t.entry(),
        (t.files.len() - 16) / 32,
        t.points.len() - 4
    );
    let mut bad = 0;
    for (name, p) in a.archives() {
        let start = Instant::now();
        let imgs: Vec<&str> = p
            .names()
            .filter(|n| [".PGD", ".TGA", ".BMP"].iter().any(|x| n.ends_with(x)))
            .collect();
        let (px, errs) = imgs
            .par_iter()
            .map(|n| match pgd::decode_any(p.get(n).unwrap(), &|b| a.get(b)) {
                Ok(i) => (i.bgra.len() as u64, vec![]),
                Err(e) => (0, vec![format!("{n}: {e}")]),
            })
            .reduce(
                || (0, vec![]),
                |mut x, mut y| {
                    x.1.append(&mut y.1);
                    (x.0 + y.0, x.1)
                },
            );
        println!(
            "{name:8} {:6} entries {:5} images {:7} MB decoded in {:?}, {} failed",
            p.names().count(),
            imgs.len(),
            px >> 20,
            start.elapsed(),
            errs.len()
        );
        errs.iter().take(5).for_each(|e| println!("   {e}"));
        bad += errs.len();
    }
    if bad > 0 {
        Err(format!("{bad} images failed").into())
    } else {
        Ok(())
    }
}

fn png_out(dir: &Path, name: &str, out: &Path) -> R {
    let a = Assets::open(dir)?;
    let (_, d) = a.find(name, &["PGD", "TGA", "BMP"]).ok_or("not found")?;
    let i = pgd::decode_any(d, &|b| a.get(b))?;
    let mut e = png::Encoder::new(
        std::io::BufWriter::new(std::fs::File::create(out)?),
        i.width,
        i.height,
    );
    e.set_color(png::ColorType::Rgba);
    let mut rgba = i.bgra;
    rgba.chunks_exact_mut(4).for_each(|c| c.swap(0, 2));
    e.write_header()?.write_image_data(&rgba)?;
    Ok(())
}

/// Decodes a movie as fast as possible and optionally writes raw 4:2:0 pictures.
fn movie(p: &Path, out: Option<&String>) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write;
    let input = softpal_core::movie::MovieInput::file(p.to_path_buf())?;
    let mut v = softpal_core::mpeg::Video::new(input.open()?);
    let mut o = out
        .map(std::fs::File::create)
        .transpose()?
        .map(std::io::BufWriter::new);
    let (mut n, t) = (0, std::time::Instant::now());
    while let Some(p) = v.next_picture() {
        n += 1;
        let Some(o) = &mut o else {
            p.to_bgrx(width() as usize, height() as usize);
            continue;
        };
        for (i, d) in p.planes.iter().enumerate() {
            let k = (i > 0) as usize;
            for l in d.chunks_exact(p.stride >> k).take(p.height >> k) {
                o.write_all(&l[..p.width >> k])?
            }
        }
    }
    let s = t.elapsed().as_secs_f64();
    println!(
        "{:?} {} fps: {n} pictures in {s:.2} s ({:.0}/s), {} bytes of audio",
        v.size,
        v.rate as f64 / 1000.0,
        n as f64 / s,
        input.audio()?.len()
    );
    Ok(())
}
