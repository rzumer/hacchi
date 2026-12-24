//! The texts of the interface in Japanese, with the terms that are the most common in Japan. Those of the hardware come
//! from NEC and the publications of the time, those of emulation from Japanese emulators, and the others from
//! Microsoft's Japanese style guide.
//!
//! Japanese characters have no space next to Latin letters and digits, except around paths, addresses and models.

use super::Texts;
use crate::app::SecondaryWindow;
use crate::crt;
use crate::error::{Error, FileError};
use crate::expansion::ExpansionUnit;
use crate::machine::PrinterPort;
use crate::roms::Kind;
use crate::serial::SerialPort;
use hacchi::disk::{d88, imd};
use hacchi::disk_unit::Model;
use hacchi::pc8001::{Pc8011ResetMode, SerialRate, SnapshotError, StateError};
use hacchi::pcg::Voices;
use hacchi::tape::{self, T88Error, WavError};

pub static JAPANESE: Texts = Texts {
    window_title: |window| match window {
        SecondaryWindow::Settings => "設定",
        SecondaryWindow::KeyboardLayout => "キー割り当て",
        SecondaryWindow::Printer(PrinterPort::Machine) => "プリンター",
        SecondaryWindow::Printer(PrinterPort::DiskUnit) => "ディスクユニットのプリンター",
        SecondaryWindow::Plotter => "プロッター",
        SecondaryWindow::Multimeter => "マルチメーター",
        SecondaryWindow::CassetteRecorder => "データレコーダー",
        SecondaryWindow::DiskUnit => "ディスクユニット",
        SecondaryWindow::SerialPorts => "シリアルポート",
    },
    show_window: |window| match window {
        SecondaryWindow::Settings => "設定...",
        SecondaryWindow::KeyboardLayout => "キー割り当て...",
        SecondaryWindow::Printer(PrinterPort::Machine) => "プリンターを表示...",
        SecondaryWindow::Printer(PrinterPort::DiskUnit) => "ディスクユニットのプリンターを表示...",
        SecondaryWindow::Plotter => "プロッターを表示...",
        SecondaryWindow::Multimeter => "マルチメーターを表示...",
        SecondaryWindow::CassetteRecorder => "データレコーダーを表示...",
        SecondaryWindow::DiskUnit => "ディスクユニットを表示...",
        SecondaryWindow::SerialPorts => "シリアルポートを表示...",
    },

    ok: "OK",
    cancel: "キャンセル",
    close: "閉じる",
    open: "開く...",
    save: "保存...",
    save_as: "名前を付けて保存...",
    none: "なし",
    motor_on: "モーターON",
    motor_off: "モーターOFF",

    machine: "システム",
    pause: "一時停止",
    turbo: "ノーウェイト",
    reset: "リセット",
    hard_reset: "電源を入れ直す",
    save_state: "ステートセーブ...",
    save_state_title: "ステートセーブ",
    load_state: "ステートロード...",
    load_state_title: "ステートロード",
    state_files: "ステートファイル",
    sound: "サウンド",
    printer_sound: "プリンターの音",
    drive_sound: "ドライブの音",
    tape_sound: "テープの音",
    pcg_sound: "PCG-8100の音",
    no_sound: "オフ",
    quit: "終了",

    view: "表示",
    picture_size: |scale| format!("表示サイズ {scale}倍"),
    aspect_ratio_correction: "アスペクト比を補正",
    monitor: "ディスプレイ",
    direct_output: "直接出力",
    monitor_model: |model| match model {
        crt::Model::Pc8041 => "PC-8041 (グリーン)",
        crt::Model::Pc8042 => "PC-8042 (カラー)",
        crt::Model::Pc8043 => "PC-8043 (カラー)",
    },
    renderer: "レンダラー",
    automatic_renderer: "自動",
    current_renderer: |api, card| format!("使用中: {api} ({card})"),
    renderer_change: "変更は次回の起動時に有効になります。",
    full_screen: "フルスクリーン",

    peripherals: "周辺機器",
    pcg_switch: "PCG-8100のスイッチ",

    keyboard: "キーボード",
    kana: "カナ",
    show_keyboard: "キーボードを表示",

    missing_roms: "PC-8001のROMイメージが設定されていません",
    launch_error: |error| {
        format!(
            "ウィンドウを作成できませんでした: {error}\n\
             グラフィックスカードのドライバーがインストールされていない可能性があります。"
        )
    },
    missing_graphics_card: "ウィンドウを描画できるグラフィックスカードがありません。",
    error: |error| match error {
        Error::File(path, error) => {
            format!("{} を使用できません: {}", path.display(), file_error(error))
        }
        Error::Write(path, error) => format!("{} に書き込めません: {error}", path.display()),
        Error::Rom(path, error) => format!("{} を読み取れません: {error}", path.display()),
        Error::RomSize { path, size, kind } => {
            let sizes = match kind {
                Some(Kind::Program) => "24 KB",
                Some(Kind::Characters | Kind::DiskUnit | Kind::Pc8012Prom) => "2 KB",
                Some(Kind::ExpansionRom) => "8 KB",
                Some(Kind::Pc8011Proms) => "2 KB、4 KB、6 KB、8 KB",
                None => "N-BASICは24 KB、キャラクタージェネレーターは2 KB",
            };
            let size = match size {
                1.. if size % 1024 == 0 => format!("{} KB", size / 1024),
                _ => format!("{size}バイト"),
            };
            format!(
                "{}として使用できません: {} (サイズ: {size}、正しいサイズ: {sizes})",
                kind.map_or("ROM", rom),
                path.display()
            )
        }
        Error::StateWithoutRoms => {
            "ステートをロードするには、先にROMイメージを設定してください。".to_string()
        }
        Error::SnapshotWithoutRoms => {
            "スナップショットをロードするには、先にROMイメージを設定してください。".to_string()
        }
        Error::MissingDiskUnit => {
            "ディスクを入れるには、先にディスクユニットを接続してください。".to_string()
        }
        Error::MissingDrive(drive) => {
            format!("ディスクユニットにドライブ{}はありません。", drive + 1)
        }
        Error::DiskInDrive(path, drive) => {
            format!("{} はドライブ{}に入っています。", path.display(), drive + 1)
        }
        Error::LostDisk { drive, path, error } => format!(
            "ドライブ{}のディスクを {} から読み込めませんでした: {}",
            drive + 1,
            path.display(),
            file_error(error)
        ),
        Error::Connect(address, error) => format!("{address} に接続できません: {error}"),
        Error::Listen(address, error) => format!("{address} で待ち受けできません: {error}"),
        Error::Connection(address, error) => {
            format!("{address} との接続を使用できません: {error}")
        }
        Error::LostConnection(address, error) => {
            format!("{address} との接続が切断されました: {error}")
        }
        Error::Window(error) => format!("ウィンドウを開けません: {error}"),
    },

    language: "言語",
    system_language: "OSに合わせる",
    rom_images: "ROMイメージ",
    rom,
    browse: "参照...",
    choose_rom: |kind| format!("{}を選択", rom(kind)),
    serial_port: "シリアルポート",
    serial_rate: |rate| match rate {
        SerialRate::Baud300 => "300ボー",
        SerialRate::Baud600 => "600ボー",
        SerialRate::Baud1200 => "1200ボー",
        SerialRate::Baud2400 => "2400ボー",
        SerialRate::Baud4800 => "4800ボー",
    },
    expansion_unit: "拡張ユニット",
    expansion_unit_kind: |unit| match unit {
        ExpansionUnit::None => "",
        ExpansionUnit::Pc8033 => "FDC I/Oポート",
        ExpansionUnit::Pc8011 => "拡張ユニット",
        ExpansionUnit::Pc8012 | ExpansionUnit::Pc8013 => "I/Oユニット",
    },
    reset_memory: "リセット時のメモリ",
    reset_mode: |mode| match mode {
        Pc8011ResetMode::Mode0 => "PC-8001のROM",
        Pc8011ResetMode::Mode1 => "PROM (0000-1FFF)",
        Pc8011ResetMode::Mode3 => "PROM (6000-7FFF)",
    },
    needs_pc8011_proms: "PC-8011のPROMが必要です",
    serial_channel: |channel| format!("シリアルチャネル{channel}"),
    ieee488_address: "IEEE-488アドレス",
    ieee488_mode: "IEEE-488モード",
    master: "マスター",
    slave: "スレーブ",
    ram_cards: "PC-8012-02 増設RAMボード",
    ram_size: |size| format!("RAM {size} KB"),

    printer: "プリンター",
    country: "国別仕様",
    options: "オプション",
    page_length: "ページ長",
    page_lines: |lines| format!("{lines}行"),
    zero: "数字の0",
    slashed_zero: "斜線あり",
    plain_zero: "斜線なし",
    initial_pitch: "電源ON時の印字モード",
    pica: "パイカ",
    proportional: "プロポーショナル",
    data_bits: "データビット",
    device_number: "機器アドレス",
    no_device_number: "無効",
    return_feed: "復帰時に改行する",
    full_line_feed: "1行分を印字したら改行する",
    feed_print_command: "紙送りの前に行を印字する",
    selection_codes: "プログラムからセレクト/ディセレクトできる",
    initial_selection: "電源ON時にセレクト状態にする",
    plotter: "プロッター",
    printer_port: "プリンターポート",
    pc8011_parallel_port: "PC-8011のパラレルポート",
    printer_mode: "プリンターモード",
    multimeter: "マルチメーター",
    needs_pc8011: "PC-8011が必要です",
    voices: |voices| match voices {
        Voices::One => "1声",
        Voices::Three => "3声",
    },
    cassette_recorder: "データレコーダー",
    disk_unit: "ディスクユニット",
    needs_expansion_unit: "拡張ユニットが必要です",
    needs_disk_unit_rom: "ディスクユニットのROMが必要です",
    disk_unit_drives: |model| match model {
        Model::Pc8031 | Model::Pc8031_1W => "2ドライブ、片面、35トラック",
        Model::Pc8031_1V => "1ドライブ、片面、35トラック",
        Model::Pc8031_2W => "2ドライブ、両面、40トラック",
    },
    added_drives: |count| format!("{count}ドライブ増設"),
    on_disk_unit_port: "ユニットに接続",

    choose_key: "キーをクリックすると、割り当てを確認、変更できます。",
    press_key: "割り当てるキーを押してください。",
    inverted_shift: " (SHIFT反転)",
    invert_shift: "SHIFTの状態を反転する",
    rebind_key: |key, current, new| {
        format!("{key} は {current} に割り当てられています。{new} に変更しますか?")
    },
    yes: "はい",
    no: "いいえ",
    reset_bindings: "既定値に戻す",
    space_key: "スペース",
    up_down_key: "↑ / ↓",
    right_left_key: "→ / ←",

    tear_off: "切り離す",
    save_print_title: "印字した内容を保存",
    pdf_files: "PDF文書",
    left: "左",
    up: "上",
    down: "下",
    right: "右",
    new_sheet: "新しい用紙",
    save_drawing_title: "描いた図を保存",
    svg_files: "SVG画像",

    function: "ファンクション",
    range: "レンジ",
    input: "入力",

    blank_tape: "空のテープ",
    new_tape: "新しいテープ",
    open_tape_title: "テープを開く",
    tape_files: "テープのイメージと録音",
    save_tape_title: "テープを保存",
    t88_files: "T88イメージ",
    cmt_files: "CMTイメージ",
    wav_files: "WAV録音",
    rewind: "巻き戻し",
    play: "再生",
    record: "録音",
    stop: "停止",
    load_level: "ロードレベル",

    drive: |drive| format!("ドライブ{drive}"),
    drive_lamp: |drive| format!("ドライブ{drive}のランプ"),
    no_disk: "ディスクなし",
    unnamed_disk: "ディスク",
    eject: "取り出し",
    write_protected: "書き込み禁止",
    open_disk_title: "ディスクイメージを開く",
    disk_files: "ディスクイメージ",
    save_disk_title: "ディスクをイメージとして保存",
    d88_files: "D88イメージ",

    serial_port_name: |port| match port {
        SerialPort::Machine => "PC-8001".to_string(),
        // The manual of the PC-8011 numbers its channels from 1.
        SerialPort::Pc8011(channel) => format!("PC-8011 チャネル{}", channel + 1),
    },
    connect_to: "接続",
    listen_on: "待ち受け",
    host_and_port: "ホスト:ポート",
    port: "ポート",
    connect: "接続",
    listen: "待ち受け",
    disconnect: "切断",
    not_connected: "未接続",
    connecting: |address| format!("{address} に接続中..."),
    listening: |address| format!("{address} で待ち受け中"),
    connected: |address| format!("{address} に接続済み"),
};

/// Words the reason why a file cannot be used. Errors of the system are in its language.
fn file_error(error: &FileError) -> String {
    match error {
        FileError::Io(error) => return error.to_string(),
        FileError::Tape(tape::FileError::T88(error)) => match error {
            T88Error::Header => "T88イメージではありません。",
            T88Error::Truncated => "ファイルが途中で終わっています。",
            T88Error::Unsupported => {
                "600ボー、8ビット、パリティなしで録音されたデータではありません。"
            }
            T88Error::TooLong => "長さが90分を超えています。",
        },
        FileError::Tape(tape::FileError::Wav(error)) => match error {
            WavError::Format => "WAVファイルではありません。",
            WavError::Unsupported => "圧縮されているか、ビット数に対応していません。",
        },
        FileError::D88(d88::Error::Truncated) | FileError::Imd(imd::Error::Truncated) => {
            "ディスクイメージが途中で終わっています。"
        }
        FileError::Imd(imd::Error::Header) => "ImageDiskのイメージではありません。",
        FileError::Imd(imd::Error::Mode(mode)) => {
            return format!("対応していないモードのトラックがあります ({mode})。");
        }
        FileError::Imd(imd::Error::SectorSize(size)) => {
            return format!("不明なサイズのセクターがあります ({size})。");
        }
        FileError::Imd(imd::Error::Record(kind)) => {
            return format!("不明な種類のセクターデータがあります ({kind})。");
        }
        FileError::State(error) => match error {
            StateError::Format => {
                "このバージョンのエミュレーターのステートファイルではありません。"
            }
            StateError::Roms => "別のROMイメージでセーブされたステートです。",
            StateError::Configuration => "構成の異なる本体でセーブされたステートです。",
        },
        FileError::Snapshot(error) => match error {
            SnapshotError::Size => "スナップショットのサイズではありません。",
            SnapshotError::Ram => "32 KBのRAMが必要です。",
            SnapshotError::NBasic => "N-BASICが起動しません。",
        },
        FileError::Sound(_) => "WAVファイルとして読み取れません。",
        FileError::ShortSound => "録音が短すぎます。",
        FileError::EmptySound => "音が入っていません。",
    }
    .to_string()
}

fn rom(kind: Kind) -> &'static str {
    match kind {
        Kind::Program => "N-BASIC ROM",
        Kind::Characters => "キャラクタージェネレーターROM",
        Kind::ExpansionRom => "拡張ROM",
        Kind::DiskUnit => "ディスクユニットROM",
        Kind::Pc8011Proms => "PC-8011 PROM",
        Kind::Pc8012Prom => "PC-8012/PC-8013 PROM",
    }
}
