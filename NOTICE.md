# NOTICE

pometerm: Copyright (C) 2026 yasoteien. GPL-2.0-or-later (LICENSE).

使用しているライブラリとソースコードの一覧です。

| 名前 | 利用方法 | ライセンス |
|---|---|---|
| `vop.c`・`vop.h`（表示コントローラーの制御） | ソースコードを組み込み（`pometerm/c`） | MIT |
| `rk_rga1.h`（2D 転送回路のインターフェース） | 同上 | GPL-2.0 WITH Linux-syscall-note |
| [libc](https://crates.io/crates/libc) 0.2.192 | Rust クレートとして組み込み | MIT または Apache-2.0 |
| [unicode-width](https://crates.io/crates/unicode-width) 0.2.3 | 同上 | MIT または Apache-2.0 |
| [FreeType](https://freetype.org/) | 文字の描画（Debian パッケージを実行時に使用） | FTL または GPL-2.0-or-later |
| libjpeg-turbo、libpng | 壁紙の読み込み（同上） | IJG・BSD-3-Clause、libpng |
| libdrm | 画面の制御（同上） | MIT |
| [uim](https://github.com/uim/uim)（libuim） | 日本語入力（同上、インストールされていない場合は使用しません） | BSD-3-Clause ほか |

付属の壁紙は画像生成 AI で作成しました。`fantasy` は作者のゲーム「転生魔法少女は忙しい」の背景画像です。`forest` はヨセミテ渓谷をもとにした架空の風景で、`castle` は実在の城ではありません。

画面の構成は [Zellij](https://zellij.dev/) を参考にしました。Zellij のソースコードは使用していません。

Portions of this software are copyright (C) The FreeType Project (https://freetype.org). All rights reserved.
This software is based in part on the work of the Independent JPEG Group.
