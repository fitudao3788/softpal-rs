# softpal-rs

Softpal ADV System(`Sv20` スクリプト / `Pal.dll`)互換エンジンの Rust 実装です。
「ナツイロココロログ」のデータで動作を確認しています。同じエンジンの他のゲームでは未確認です。ゲームデータは含みません。

## 使い方

    cargo build --release
    target/release/softpal-player <ゲームのフォルダー>

- `Alt+S` で設定を開閉します。描画エンジン、拡大方式、フレームレートなどを選べます。
- 原作のセーブをそのまま読み書きします。先にゲームの `save` フォルダーのバックアップを取ってください。
- 動画は内蔵デコーダーで再生します。外部プログラムは不要です。
- Linux でのビルドには ALSA の開発パッケージ(`libasound2-dev` など)と `pkg-config` が必要です。

## 詳しい説明

| 文書 | 内容 |
|---|---|
| [使い方](docs/usage.md) | 起動オプション、設定、セーブデータ、原作との違い |
| [他のゲームを試す・デバッグ](docs/debugging.md) | 命令の検査、デバッグ用のキー、逆アセンブル |
| [開発](docs/development.md) | クレートの構成、検証の方法 |
| [Android 版](docs/android.md) | ビルドの方法(開発中) |
| [変更履歴](CHANGELOG.md) | これまでの変更 |

## ライセンス

Copyright 2026 fitudao3788

[Apache License 2.0](LICENSE) で提供します。次の「他者の著作物」には、それぞれのライセンスが適用されます。

## 他者の著作物

`crates/gpu/src/scale.wgsl` の `easu` と `rcas` は AMD FidelityFX Super Resolution 1.0(MIT ライセンス)の移植です。著作権表示とライセンス文は同ファイルにあります。

`crates/player/assets/NotoSansJP-Regular.ttf` は Noto Sans JP(SIL Open Font License 1.1)です。ライセンス文は同じフォルダーの `OFL.txt` にあります。設定などの画面の文字に使い、ゲームの文章には使いません。
