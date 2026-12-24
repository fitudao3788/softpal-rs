# 開発

## 構成

| クレート | 内容 |
|---|---|
| `crates/core` | PAC/PGD/ANI などの読み込み、スクリプト VM、描画、セーブ、MPEG-1 動画(OS 非依存) |
| `crates/gpu` | GPU での描画と拡大(wgpu。Windows は DirectX 12、macOS は Metal、Linux は Vulkan を優先) |
| `crates/player` | ウィンドウ・入力・音声(winit / softbuffer / kira / egui) |
| `crates/android` | Android での起動の入口。APK は `android/build.py` で作る |
| `crates/tools` | データ検証、スクリプトの検査と逆アセンブル、画面なしでの自動実行(`softpal`) |

## 検証

    cargo test --release --workspace
    SOFTPAL_GAME=<dir> cargo test --release -p softpal-player -- --ignored
    SOFTPAL_SAVES=<原作の save フォルダー> cargo test --release -p softpal-core -- --ignored
    target/release/softpal verify <dir>
    target/release/softpal run <dir> --between 2         60 fps を超えるときに足す絵を検査する
    target/release/softpal run <dir> --gpu -              GPU と CPU の描画結果を比べる(`-` の代わりに GPU の名前も可)
    target/release/softpal movie <file.mpg> [out.yuv]
    target/release/softpal run <dir> --lazy --ms 1500000 --step 50 --do 28350:click,144,247 --do 36000:skip --every 1130:pick,1 --every 950:enter --every 5030:skip

## スマホ用の画面

ゲーム一覧はスマホ専用です(スマホ版は開発中)。PC では次のように確認できます。

    softpal-player --library <一覧と設定を置くフォルダー>

一覧から始めたゲームのセーブは、そのゲームのフォルダーの `save` に書かれます。試す前にバックアップを取ってください。
