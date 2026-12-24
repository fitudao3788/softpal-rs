//! The command line.
use super::*;

pub(super) struct Options {
    pub(super) game: PathBuf,
    pub(super) save: PathBuf,
    pub(super) fullscreen: bool,
    pub(super) exit_after: Option<u64>,
    pub(super) behind: bool,
    pub(super) debug: bool,
    pub(super) gpu: Option<Choice>,
    pub(super) scaler: Option<Scaler>,
    pub(super) rate: Option<Rate>,
    pub(super) sync: Option<bool>,
    pub(super) todo: Vec<(u64, String)>,
}

pub(super) fn options() -> Result<Options, String> {
    let (mut game, mut save, mut fullscreen, mut exit_after, mut debug, mut gpu, mut scaler) =
        (None, None, false, None, false, None, None);
    let mut behind = false;
    let (mut todo, mut rate, mut sync) = (vec![], None, None);
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--save") => {
                save = Some(PathBuf::from(
                    args.next().ok_or("--save にはフォルダーが必要です")?,
                ))
            }
            Some("--fullscreen") => fullscreen = true,
            Some("--debug") => debug = true,
            Some("--size") => {
                let size = args
                    .next()
                    .and_then(|v| {
                        let (w, h) = v.to_str()?.split_once('x')?;
                        Some((w.parse().ok()?, h.parse().ok()?))
                    })
                    .ok_or("--size には 1280x720 のような大きさが必要です")?;
                force_size(size.0, size.1);
            }
            Some("--gpu") => {
                gpu = Some(Choice::parse(
                    args.next()
                        .ok_or("--gpu には auto、cpu、または GPU の名前が必要です")?
                        .to_str()
                        .unwrap_or("auto"),
                ))
            }
            Some("--scale") => {
                scaler = Some(
                    args.next()
                        .and_then(|v| parse_scaler(v.to_str()?))
                        .ok_or("--scale には bilinear か fsr が必要です")?,
                )
            }
            Some("--fps") => {
                rate = Some(
                    args.next()
                        .and_then(|v| Rate::parse(v.to_str()?))
                        .ok_or("--fps には auto か 60 以上の数が必要です")?,
                )
            }
            Some("--vsync") => {
                sync = Some(
                    args.next()
                        .and_then(|v| parse_switch(v.to_str()?))
                        .ok_or("--vsync には on か off が必要です")?,
                )
            }
            Some("--list-gpus") => {
                let lines = softpal_gpu::list();
                message(
                    &if lines.is_empty() {
                        "使えるGPUがありません(CPUで描画します)".into()
                    } else {
                        format!("使えるGPU (先頭が自動選択):\n{}", lines.join("\n"))
                    },
                    false,
                );
                std::process::exit(0);
            }
            // For tests: MS:scaler, MS:painter, MS:screen, MS:fail or MS:X,Y (a click).
            Some("--do") => todo.push(
                args.next()
                    .and_then(|v| {
                        let (t, d) = v.to_str()?.split_once(':')?;
                        Some((t.parse().ok()?, d.to_string()))
                    })
                    .ok_or("--do には 3000:scaler のような指定が必要です")?,
            ),
            // For measuring: the window does not take the focus.
            Some("--behind") => behind = true,
            Some("--exit-after") => {
                exit_after = Some(
                    args.next()
                        .and_then(|v| v.to_str()?.parse().ok())
                        .ok_or("--exit-after にはミリ秒が必要です")?,
                )
            }
            _ => game = Some(PathBuf::from(arg)),
        }
    }
    let is_game = |p: &Path| {
        std::fs::read_dir(p).is_ok_and(|d| {
            d.flatten().any(|e| {
                e.path()
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("pac"))
            })
        })
    };
    let game = game
        .or_else(|| {
            std::env::current_exe()
                .ok()?
                .parent()
                .map(Path::to_path_buf)
                .filter(|p| is_game(p))
        })
        .or_else(|| std::env::current_dir().ok().filter(|p| is_game(p)))
        .ok_or("ゲームのフォルダー(.pac ファイルがある場所)を引数に指定してください")?;
    Ok(Options {
        save: save.unwrap_or_else(|| game.join("save")),
        game,
        fullscreen,
        exit_after,
        behind,
        debug,
        gpu,
        scaler,
        rate,
        sync,
        todo,
    })
}
