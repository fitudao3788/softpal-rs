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
    target/release/softpal-player <ゲームのフォルダー>

- `Alt+S` で設定を開閉します。描画エンジン、拡大方式、フレームレートなどを選べます。
- 原作のセーブをそのまま読み書きします。先にゲームの `save` フォルダーのバックアップを取ってください。
- 動画は内蔵デコーダーで再生します。外部プログラムは不要です。
- Linux でのビルドには ALSA の開発パッケージ(`libasound2-dev` など)と `pkg-config` が必要です。

起動オプション、各設定の説明、セーブデータ、原作との違いは [docs/usage.md](docs/usage.md) にあります。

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

## 検証

    cargo test --release --workspace
    SOFTPAL_GAME=<dir> cargo test --release -p softpal-player -- --ignored
    SOFTPAL_SAVES=<原作の save フォルダー> cargo test --release -p softpal-core -- --ignored
    target/release/softpal verify <dir>
    target/release/softpal run <dir> --between 2         60 fps を超えるときに足す絵を検査する
    target/release/softpal run <dir> --gpu -              GPU と CPU の描画結果を比べる(`-` の代わりに GPU の名前も可)
    target/release/softpal movie <file.mpg> [out.yuv]
    target/release/softpal run <dir> --lazy --ms 1500000 --step 50 --do 28350:click,144,247 --do 36000:skip --every 1130:pick,1 --every 950:enter --every 5030:skip

## ライセンス

Copyright 2026 fitudao3788

[Apache License 2.0](LICENSE) で提供します。次の「他者の著作物」には、それぞれのライセンスが適用されます。

## 他者の著作物

`crates/gpu/src/scale.wgsl` の `easu` と `rcas` は AMD FidelityFX Super Resolution 1.0(MIT ライセンス)の移植です。著作権表示とライセンス文は同ファイルにあります。

`crates/player/assets/NotoSansJP-Regular.ttf` は Noto Sans JP(SIL Open Font License 1.1)です。ライセンス文は同じフォルダーの `OFL.txt` にあります。設定などの画面の文字に使い、ゲームの文章には使いません。
