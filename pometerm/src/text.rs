// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! Every text that is shown. The words are those of a glossary; other source
//! files have no Japanese of their own.

pub const USAGE: &str = "\
使い方:
  pometerm [-S 名前]              新しいセッションを開始する
  pometerm -ls                    セッション一覧を表示する
  pometerm -r [名前]              デタッチ中のセッションに再接続する
  pometerm -d -r [名前]           他の端末で接続中のセッションをデタッチして再接続する
  pometerm [-S 名前] claude       設定の claude_command を新しいタブで実行する
  pometerm --stats [名前]         キー入力などの統計情報を表示する
  pometerm --version, --help      バージョン・ヘルプを表示する

プレフィックスキー（Pomera 本体: menu / 文字モード: Ctrl+a）の後に
各キーを押して操作します（? でキー一覧を表示。文字モードのキー操作は GNU screen と同様）。
設定ファイル: ~/.config/pometerm/config";

/// A text with something in it, as a function.
macro_rules! texts {
    ($($name:ident($($arg:ident: $type:ty),*) $text:literal $(, $more:expr)*;)*) => {
        $(pub fn $name($($arg: $type),*) -> String {
            format!($text $(, $more)*)
        })*
    };
}

// ---- the command line

pub const NAME_NEEDED: &str = "-S の後にセッション名を指定してください";
pub const NOT_SHARED: &str = "-x（複数端末からの同時接続）は使用できません。他の端末をデタッチして再接続するには pometerm -d -r を実行してください";
pub const D_WITH_R: &str = "-d は -r と併用してください（pometerm -d -r）";
pub const NO_ANSWER: &str = "応答がありません";
pub const NO_CLAUDE: &str = "設定ファイル ~/.config/pometerm/config に claude_command = <コマンド> を設定してください";
pub const INSIDE: &str = "すでに pometerm 内で実行中です。新しいタブはプレフィックスキーの後に c で作成できます";
pub const NO_TERMINAL: &str = "端末上で実行してください";
pub const CUT_OFF: &str = "セッションから応答がなく切断されました";
pub const OTHER_VERSION: &str = "異なるバージョンの pometerm のセッションです。同じバージョンで開いてください";
pub const ATTACHED: &str = "接続中";
pub const DETACHED: &str = "デタッチ中";
pub const NO_SESSIONS: &str = "セッションはありません";
pub const NONE_DETACHED: &str = "デタッチ中のセッションはありません。他の端末で接続中のセッションは pometerm -d -r で再接続できます";
pub const TOO_MANY_SESSIONS: &str = "セッション数が上限に達しています";
pub const STRANGE_ANSWER: &str = "セッションからの応答を解釈できません";
pub const LONG_PATH: &str = "ソケットのパスが長すぎます";
pub const OTHER_USER: &str = "他のユーザーの pometerm です";
pub const COMMAND_NEEDED: &str = "run の後にコマンドを指定してください";

texts! {
    unknown_argument(a: &str) "不明な引数です: {a}\n{USAGE}";
    bad_name(n: &str) "「{n}」はセッション名に使用できません";
    silent(e: std::io::Error) "セッションから応答がありません（{e}）";
    listed(name: &str, windows: u32, state: &str) "  {name}\tタブ {windows}\t{}", state;
    no_session(n: &str) "セッション {n} が見つかりません（一覧表示: pometerm -ls）";
    several(others: &str, n: &str) "セッションが複数あります。セッション名を指定してください: pometerm -r <名前>\n  {}\n  {n}", others;
    exists(n: &str) "セッション {n} はすでに存在します。再接続: pometerm -r {n}";
    not_started(e: std::io::Error) "セッションを開始できません: {e}";
    not_connected(name: &str, e: std::io::Error) "セッション {name} に接続できません: {e}";
    not_ours(dir: std::path::Display) "{} の所有者またはパーミッションが適切ではありません（所有者と 0700 を確認してください）", dir;
    text_instead(e: &str) "文字モードで開始します（{e}）";
    no_command(name: &str) "{name}: コマンドが見つかりません";
    bad_value(option: &str) "{option} の値が正しくありません";
}

// ---- the configuration

texts! {
    bad_line(n: usize) "{} 行目が「名前 = 値」の形式ではありません", n;
    bad_prefix(n: usize) "{} 行目: prefix は ctrl-a の形式で指定してください", n;
    bad_setting(n: usize, name: &str) "{n} 行目: {name} の値が正しくありません";
    config_note(path: std::path::Display, e: &str) "{path}: {e}";
}

// ---- the session

pub const SESSION_OVER: &str = "セッションが終了しました";
pub const TOO_MANY_TABS: &str = "タブ数が上限に達しています";
pub const TAKEN_OVER: &str = "他の端末へ接続が移りました";
pub const RENEWED: &str = "[pometerm: 画面処理に失敗したため、この画面を再初期化しました]\r\n";
/// For printf in a shell.
pub const COMMAND_OVER: &str = "[終了しました（ステータス %s）。Enter で閉じます]";
pub const LENT_ALREADY: &str = "他のタブのプログラムが画面を使用しています";

texts! {
    is_other_version(name: &str, ours: u32, version: u32) "セッション {} は異なるバージョンの pometerm で実行中です（通信バージョン: セッション {ours}、現在の pometerm {version}）。既存のセッションを終了し、新しいセッションを開始してください", name;
    is_attached(name: &str) "セッション {0} は他の端末で接続中です。そちらをデタッチして再接続するには: pometerm -d -r {0}", name;
    stats(received: u64, written: u64, waiting: usize, late: u64, failures: u32)
        "受信したキー {}\nプログラムへ送信したキー {}\n送信待ちのキー {waiting}\n終了したタブ宛てのキー {}\n画面処理の失敗 {}", received, written, late, failures;
    no_tab(e: std::io::Error) "\r\n[pometerm: タブを作成できません: {e}]\r\n";
}

// ---- the picture around a window

pub const LOST: &str = "セッションとの接続が切れました";
pub const NOT_ASSIGNED: &str = "割り当てられていないキーです（? でキー一覧）";
pub const NO_WALLPAPER_HERE: &str = "壁紙はこの端末では使用できません";
pub const TAB_LIST: &str = " タブ一覧（↑↓・Enter で選択、Esc で閉じる）";
pub const ENTER_COPIES: &str = "Enter コピー";
pub const ENTER_MARKS: &str = "Enter 選択開始";
pub const NOT_READING: &str = " 実行中のプログラムが入力を受け付けていません。貼り付けを待機しています";

texts! {
    detached(session: &str) "デタッチしました。再接続: pometerm -r {}", session;
    no_such_tab(n: u32) "{n} 番のタブはありません";
    copied(n: usize) "{} 文字をコピーしました", n;
    help_name(menu: &str) " {} に続くキー（いずれかのキーで閉じます）", menu;
    tab_name(name: &str) " タブ名: {name}";
    close_tab(name: &str) " タブ {name} を閉じますか？ 実行中のプログラムは終了します (y/n)";
    history(above: i32, act: &str) " スクロールバック {above} 行前  ↑↓ PgUp PgDn g G  {act}  q 終了";
    battery(b: &str) " バッテリー {b}%";
}

/// The actions: for the line at the bottom ("" leaves it out there; not more
/// than 5 wide characters), and for the list of keys.
pub struct Label(pub &'static str, pub &'static str);

pub const LITERAL: Label = Label("", "プレフィックスキー自体を送信");
pub const NEW: Label = Label("新規", "新しいタブを作成");
pub const GOTO: Label = Label("切替", "指定番号のタブへ切り替え（0 と F10 は 10 番）");
pub const GOTO_F: Label = Label("タブ切替", "対応する番号のタブへ切り替え（1〜10 番）");
pub const NEXT: Label = Label("次", "次のタブへ切り替え");
pub const PREVIOUS: Label = Label("前", "前のタブへ切り替え");
pub const LAST: Label = Label("", "直前のタブへ切り替え");
pub const LIST: Label = Label("", "タブ一覧から選択");
pub const NAMES: Label = Label("", "タブ一覧を表示");
pub const WALLPAPER: Label = Label("壁紙切替", "壁紙の表示を切り替え");
pub const BRIGHTNESS: Label = Label("明るさ", "壁紙の明るさを調整");
pub const SIZE: Label = Label("文字サイズ", "文字サイズを拡大・縮小");
pub const DETACH: Label = Label("デタッチ", "デタッチ（実行中のプログラムは継続）");
pub const HISTORY: Label = Label("履歴", "スクロールバックを表示・コピー");
pub const PASTE: Label = Label("貼り付け", "コピーした内容を貼り付け");
pub const RENAME: Label = Label("名前", "タブ名を変更");
pub const CLOSE: Label = Label("閉じる", "タブを閉じる");
pub const REDRAW: Label = Label("", "画面を再描画");
pub const HELP: Label = Label("キー一覧", "このキー一覧を表示");

// ---- the screen of the Pomera

pub const WALLPAPER_ON: &str = "壁紙: 表示";
pub const WALLPAPER_OFF: &str = "壁紙: 非表示";
pub const NO_WALLPAPER: &str = "壁紙が設定されていません";
pub const NO_IME: &str = "日本語入力を使用できません";
pub const IME_ENDED: &str = "日本語入力が終了しました（半角/全角で再開）";
pub const NOT_THE_CONSOLE: &str = "表示中のコンソールではありません";
pub const NO_FONT: &str = "日本語フォントが見つかりません";
pub const NO_KEYBOARD: &str = "キーボードを開けません";

texts! {
    no_screen(e: std::io::Error) "画面を開けません: {e}";
    brightness(percent: u8) "壁紙の明るさ {percent}%";
    font_size(size: usize, cols: usize, rows: usize) "文字サイズ {size}（{cols}×{rows}）";
    bad_picture(path: &str, e: &str) "壁紙を読み込めません: {path}（{e}）";
}
