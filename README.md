# softpal-rs

Softpal ADV System(`Sv20` スクリプト / `Pal.dll`)互換エンジンの Rust 実装です。
ゲームデータは含みません。

## 動作確認済みのゲーム

| ゲーム | 状態 |
|---|---|
| ナツイロココロログ | 動作確認済み |
| ナツイロココロログ ～Happy Summer～ | 動作確認済み |
| 零れ落ちる少女たち | 本編のみ確認済み |

## 使い方

    cargo build --release
    target/release/softpal-player <ゲームのフォルダー>

原作のセーブに上書きするので、**先にゲームの `save` フォルダーのバックアップを取ってください。**

Linux でのビルドには ALSA の開発パッケージ(`libasound2-dev` など)と `pkg-config` が必要です。

## 詳しい説明

| 文書 | 内容 |
|---|---|
| [使い方](docs/usage.md) | 起動オプション、設定、セーブデータ、原作との違い |
| [他のゲームを試す・デバッグ](docs/debugging.md) | 命令の検査、デバッグ用のキー、逆アセンブル |
| [開発](docs/development.md) | クレートの構成、検証の方法 |
| [Android 版](docs/android.md) | ゲームの追加、操作、ビルドの方法 |

## ライセンス

Copyright 2026 fitudao3788

[Apache License 2.0](LICENSE) で提供します。ただし、次のものにはそれぞれのライセンスが適用されます。

- `crates/gpu/src/scale.wgsl` の `easu` と `rcas`: AMD FidelityFX Super Resolution 1.0 の移植(MIT ライセンス、全文は同ファイル)
- `crates/player/assets/NotoSansJP-Regular.ttf`: Noto Sans JP(SIL Open Font License 1.1、全文は同じフォルダーの `OFL.txt`)
