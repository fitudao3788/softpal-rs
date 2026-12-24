# softpal-rs

Softpal ADV System(`Sv20` スクリプト / `Pal.dll`)互換エンジンの Rust 実装です。
「ナツイロココロログ」のデータで動作を確認しています。同じエンジンの他のゲームでは未確認です。ゲームデータは含みません。

## 構成

| クレート | 内容 |
|---|---|
| `crates/core` | PAC/PGD/ANI などの読み込み、スクリプト VM、描画、セーブ、MPEG-1 動画(OS 非依存) |
| `crates/gpu` | GPU での描画と拡大(wgpu。Windows は DirectX 12、macOS は Metal、Linux は Vulkan を優先) |
| `crates/player` | ウィンドウ・入力・音声(winit / softbuffer / kira / egui) |
| `crates/tools` | データ検証、スクリプトの検査と逆アセンブル、画面なしでの自動実行(`softpal`) |

## 使い方

    cargo build --release
    target/release/softpal-player <ゲームのフォルダー> [--save DIR] [--fullscreen] [--size 1280x720] [--gpu auto] [--scale bilinear] [--fps auto] [--debug]

- 画面の大きさはゲームの `SYSTEM.INI` から決めます。合わないときは `--size` で指定します。
- 動画は `movie.pac` の MPEG を内蔵デコーダーで再生します。外部プログラムは不要です。
- Linux でのビルドには ALSA の開発パッケージ(`libasound2-dev` など)と `pkg-config` が必要です。
- `Alt+Enter` で全画面を切り替えます。ほかのキーはゲーム内の設定に従います。
- **設定:** `Alt+S` で開閉します。描画エンジン、拡大方式、シャープネス(FSR のとき)、フレームレート、垂直同期、全画面を選べます。以下のキーでも切り替えられます。
- 設定、終了の確認、お知らせを開いている間、ゲームは止まります(BGM は続きます)。画面はどの OS でも同じです。
- 描画には GPU を使います。使えない環境や、途中で使えなくなったときは CPU で描画します。
- `Alt+G` で描画エンジンを 自動 → 各 GPU → CPU の順に切り替えます(ウィンドウを開き直します)。`--gpu <auto|cpu|名前の一部>` でも指定でき、`--list-gpus` で名前を表示します。
- `Alt+F` で拡大方式を バイリニア(標準)/ FSR に切り替えます。`--scale <bilinear|fsr>` でも指定できます。FSR は GPU 描画で、ゲームの画面より大きく表示するときだけ効きます。
- `Alt+H` でフレームレートを画面の最大(標準)と 60 fps(原作と同じ)で切り替えます。60 fps を超える分は、動いている間だけ途中の絵を足します。`--fps <auto|60 以上の数>` で上限も指定できます。
  - GPU 描画で、70 Hz 以上の画面のときだけ効きます。ゲームの進行は変わりませんが、動いている間の表示は 1/60 秒遅れます。
  - 画面の揺れ、コマ送りの絵、動画、一度に大きく飛ぶ動きには絵を足しません。
- 垂直同期(標準は入)を切ると、画面の切り替わりを待たずに表示します。遅れがわずかに減る代わりに、絵が横にずれて見えることがあります。`--vsync <on|off>` でも指定できます。CPU 描画のときと、GPU が対応しないときは選べません。
- 選んだ設定は、セーブの保存先の `softpal-rs.cfg` に残ります。指定した GPU が無いときは自動で選びます。
- セーブの保存先: Windows `%APPDATA%\softpal-rs`、macOS `~/Library/Application Support/softpal-rs`、Linux `~/.local/share/softpal-rs`

## 他のゲームを試す

    target/release/softpal check <ゲームのフォルダー>

スクリプトが使う命令を一覧にし、知らない命令に `!!` を付けます。実行中に知らない命令が来た場合は無視して続け、デバッグ表示の「状態」に出します。
`Sv20` 以外の版のスクリプトは警告を出して読み込みを試みます。

## デバッグ

`--debug` を付けると、スクリプト側のデバッグ命令(出力、タイトルバーへの表示など)が有効になり、次のキーが使えます。
これらのキーはゲームには渡りません。

| キー | 動作 |
|---|---|
| `Insert` | デバッグ表示の開閉 |
| `Home` / `End` | 前 / 次のページ(状態、スプライト、ボタン、音、各メモリ、履歴、出力) |
| `PageUp` / `PageDown` | スクロール |
| `Pause` または `P` / `.` | 一時停止 / 一コマ進める(音は止まりません) |
| `T` | 実行した命令を標準エラー出力へ流す |

    target/release/softpal dis <dir> [開始:終了]          逆アセンブル(単位は 4 バイト)
    target/release/softpal run <dir> --do 5000:dump,0     指定時刻の状態を表示(番号は 0 から)
    target/release/softpal run <dir> --do 5000:poke,1,10,3  メモリを書き換える(1 ユーザー、2 システム、5 一時)

## セーブデータ

原作と同じ形式のファイル(`save001.dat`~、`continue.dat`、`system.dat`、`access.dat`)を読み書きします。
原作のセーブを引き継ぐには、ゲームの `save` フォルダーの中身を上記の保存先へコピーします。
`--save "<ゲームのフォルダー>\save"` で直接共有もできますが、その場合は先にバックアップを取ってください。
以前の版の独自形式のセーブは読み込めません。

## 原作との違い

- 設定の「ゴシック」「明朝」は OS に入っている書体を使うので、環境によって見た目が変わります。「デフォルト」はゲーム同梱の書体です。
- スクリプトから外部プログラムを起動する命令は、安全のため実行せずに記録だけします。
- スクリプトが書き出す設定ファイルは、セーブの保存先に置きます(`.dat` は拒否します)。
- 縦横比の設定、設定の保存場所など、値を覚えるだけで表示に反映しない命令があります。
- アニメーションするマウスカーソル(`.ani`)は最初の絵だけを使います。

## 検証

    cargo test --release --workspace
    SOFTPAL_GAME=<dir> cargo test --release -p softpal-player -- --ignored
    SOFTPAL_SAVES=<原作の save フォルダー> cargo test --release -p softpal-core -- --ignored
    target/release/softpal verify <dir>
    target/release/softpal run <dir> --between 2         60 fps を超えるときに足す絵を検査する
    target/release/softpal run <dir> --gpu -              GPU と CPU の描画結果を比べる(`-` の代わりに GPU の名前も可)
    target/release/softpal movie <file.mpg> [out.yuv]
    target/release/softpal run <dir> --lazy --ms 1500000 --step 50 --do 28350:click,144,247 --do 36000:skip --every 1130:pick,1 --every 950:enter --every 5030:skip

## 他者の著作物

`crates/gpu/src/scale.wgsl` の `easu` と `rcas` は AMD FidelityFX Super Resolution 1.0(MIT ライセンス)の移植です。著作権表示とライセンス文は同ファイルにあります。

`crates/player/assets/NotoSansJP-Regular.ttf` は Noto Sans JP(SIL Open Font License 1.1)です。ライセンス文は同じフォルダーの `OFL.txt` にあります。設定などの画面の文字に使い、ゲームの文章には使いません。
