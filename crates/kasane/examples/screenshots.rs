//! 文書で使う画像を作る。
//!
//! GPUI のヘッドレスの描画を使うため、画面収録の許可は不要である。変換の結果と候補は、
//! 実際の変換エンジンの出力である。入力先のアプリの部分は、例として描いている。
//! 実行の前に `script/fetch-assets` を実行する。
//!
//! ```sh
//! cargo run --release --package kasane --example screenshots -- docs/images
//! ```

use std::{fs::File, io::BufWriter, path::Path, sync::Arc, thread, time::Duration};

use anyhow::{Context as _, Result};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Context, Entity, HeadlessAppContext, Pixels, Render,
    SharedString, Window, base::Root, div, prelude::*, px, relative, size,
};
use image::{
    DynamicImage,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use kasane::{
    assets::Assets,
    host::{Host, Resources},
    settings_window::{self, InputSourceMonitor, Section, SettingsWindow, WINDOW_SIZE},
    storage::{CandidateSize, Storage},
    theme::{ActiveTheme as _, Theme},
    ui::candidate_panel::{CandidatePanel, Layout},
};
use kasane_engine::{
    history::History,
    session::{Key, KeyEvent, Session, View},
    user_dictionary::{UserDictionary, UserWord, WordClass},
    worker::ModelBackend,
};

const EDITOR_WIDTH: Pixels = px(760.);
const EDITOR_FONT_SIZE: Pixels = px(20.);
const EDITOR_LINE_HEIGHT: Pixels = px(34.);
const EDITOR_PADDING: Pixels = px(48.);

/// 言語モデルの状態を調べる間隔。
const POLLING_INTERVAL: Duration = Duration::from_millis(50);

/// 入力ソースに追加する手順を表示した、設定画面の画像の名前。
const INPUT_SOURCE_GUIDE: &str = "settings-input-source-light";

/// 入力の例。
struct Typing {
    name: &'static str,
    /// 画像の高さ。
    height: Pixels,
    theme: fn() -> Theme,
    /// 確定済みの文字列。
    before: &'static str,
    /// 入力するローマ字。
    keys: &'static str,
    /// ローマ字の後に押すキー。
    commands: &'static [Key],
}

const TYPINGS: &[Typing] = &[
    Typing {
        name: "live-conversion-light",
        height: px(130.),
        theme: Theme::light,
        before: "昨日の打ち合わせでは、",
        keys: "shinkinounosekkeiwosaikentousurukotoninatta",
        commands: &[],
    },
    Typing {
        name: "live-conversion-dark",
        height: px(130.),
        theme: Theme::dark,
        before: "昨日の打ち合わせでは、",
        keys: "shinkinounosekkeiwosaikentousurukotoninatta",
        commands: &[],
    },
    Typing {
        name: "candidates-light",
        height: px(410.),
        theme: Theme::light,
        before: "川に橋を",
        keys: "kakeru",
        commands: &[Key::Space, Key::Space, Key::Up],
    },
    Typing {
        name: "candidates-dark",
        height: px(410.),
        theme: Theme::dark,
        before: "川に橋を",
        keys: "kakeru",
        commands: &[Key::Space, Key::Space, Key::Up],
    },
    Typing {
        name: "suggestions-light",
        height: px(180.),
        theme: Theme::light,
        before: "",
        keys: "arigatou",
        commands: &[],
    },
];

/// ローマ字の追加の割り当ての例。
const ROMAJI_RULES: &str = "kz\tかん\nla\tら\n;\tっ\n";

/// 学習履歴の例。読み、表記、回数を並べる。
const HISTORY: &[(&str, &str, u32)] = &[
    ("かさね", "襲", 2),
    ("こうてい", "工程", 5),
    ("かいてい", "改定", 3),
    ("せっけい", "設計", 12),
];

/// 入力先のアプリの例。
struct Editor {
    before: SharedString,
    view: View,
    panel: Option<(Entity<CandidatePanel>, Layout)>,
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let width = |text: &str| {
            let style = window.text_style();
            let run = gpui_kit::TextRun {
                len: text.len(),
                font: style.font(),
                color: style.color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_line(text.to_owned().into(), EDITOR_FONT_SIZE, &[run], None)
                .width()
        };
        let left = EDITOR_PADDING + width(&self.before);
        div()
            .relative()
            .size_full()
            .bg(theme.surface)
            .text_color(theme.text)
            .text_size(EDITOR_FONT_SIZE)
            .line_height(EDITOR_LINE_HEIGHT)
            .p(EDITOR_PADDING)
            .child(
                div()
                    .flex()
                    .child(self.before.clone())
                    .children(self.view.clauses.iter().map(|clause| {
                        div()
                            .mr(px(1.))
                            .border_color(theme.focus_ring.unwrap_or(theme.text))
                            .map(|this| {
                                if clause.is_focused {
                                    this.border_b_2()
                                } else {
                                    this.border_b_1()
                                }
                            })
                            .child(clause.text.clone())
                    })),
            )
            .children(self.panel.clone().map(|(panel, layout)| {
                div()
                    .absolute()
                    .top(EDITOR_PADDING + EDITOR_LINE_HEIGHT + px(6.))
                    .left(left - layout.text_inset)
                    .w(layout.size.width)
                    .h(layout.size.height)
                    .line_height(relative(1.))
                    .child(panel)
            }))
    }
}

fn main() -> Result<()> {
    let directory = std::env::args().nth(1).context("画像の出力先を指定する")?;
    let directory = Path::new(&directory);
    let data = tempfile::tempdir()?;

    let host = Host::new(
        &Resources::locate(),
        Storage::new(data.path().join("typing")),
        |_| {},
    )?;
    load_model(&host);
    for typing in TYPINGS {
        render_typing(typing, &host, directory)
            .with_context(|| format!("{} を描画できない", typing.name))?;
    }
    host.shut_down();

    let storage = Storage::new(data.path().join("settings"));
    let words = [
        ("かさね", "襲", WordClass::Noun),
        ("ぐいぴー", "GPUI", WordClass::ProperNoun),
        (
            "おせわ",
            "お世話になっております。",
            WordClass::Abbreviation,
        ),
    ];
    let words = words
        .into_iter()
        .map(|(reading, surface, class)| UserWord::new(reading, surface, class))
        .collect::<Result<Vec<_>, _>>()?;
    storage.change_user_dictionary(|dictionary| *dictionary = UserDictionary::from_iter(words))?;
    storage.change_romaji_rules(|rules| rules.import(ROMAJI_RULES).added > 0)?;
    let lines: Vec<String> = (0_u64..)
        .zip(HISTORY)
        .map(|(last_used, (reading, surface, count))| {
            serde_json::json!({
                "reading": reading,
                "surface": surface,
                "count": count,
                "last_used": last_used,
                "is_selected": true,
                "is_phrase": false,
            })
            .to_string()
        })
        .collect();
    storage.change_history(|history| *history = History::from_json_lines(&lines.join("\n")))?;
    for (name, section, theme) in [
        (
            "settings-light",
            Section::General,
            Theme::light as fn() -> Theme,
        ),
        (INPUT_SOURCE_GUIDE, Section::General, Theme::light),
        ("settings-model-dark", Section::LanguageModel, Theme::dark),
        ("settings-romaji-light", Section::Romaji, Theme::light),
        ("settings-words-light", Section::Words, Theme::light),
        ("settings-history-dark", Section::History, Theme::dark),
    ] {
        render_settings(name, section, theme, &storage, directory)
            .with_context(|| format!("{name} を描画できない"))?;
    }
    Ok(())
}

/// 画面を使わないアプリを作る。
fn app(theme: fn() -> Theme) -> HeadlessAppContext {
    let text_system = gpui_kit::platform::current_platform(true).text_system();
    let mut cx = HeadlessAppContext::with_platform(text_system, Arc::new(Assets), || {
        gpui_kit::platform::current_headless_renderer()
    });
    cx.update(|cx| settings_window::init(theme(), cx));
    cx
}

/// 言語モデルの読み込みを待つ。1 文字の読みはモデルに渡さないため、単語を入力する。
fn load_model(host: &Host) {
    let (_, mut session) = host.session();
    type_keys(&mut session, "kyou");
    while !host.is_model_ready() {
        thread::sleep(POLLING_INTERVAL);
    }
}

fn type_keys(session: &mut Session<ModelBackend>, keys: &str) {
    for character in keys.chars() {
        let _ = session.handle(KeyEvent::new(Key::Character(character)));
    }
}

fn render_typing(typing: &Typing, host: &Host, directory: &Path) -> Result<()> {
    let (_, mut session) = host.session();
    session.set_left_context(typing.before);
    type_keys(&mut session, typing.keys);
    for &key in typing.commands {
        let _ = session.handle(KeyEvent::new(key));
    }
    let view = session.view();
    println!("{}: {}", typing.name, view.text());

    let mut cx = app(typing.theme);
    let window = cx.open_window(size(EDITOR_WIDTH, typing.height), |window, cx| {
        let panel = view.panel.as_ref().map(|content| {
            let panel = cx.new(|cx| CandidatePanel::new(|_, _| {}, window, cx));
            let layout = panel.update(cx, |panel, cx| {
                panel.show(content, CandidateSize::default(), Pixels::MAX, window, cx)
            });
            (panel, layout)
        });
        cx.new(|_| Editor {
            before: typing.before.into(),
            view,
            panel,
        })
    })?;
    save(&mut cx, window.into(), typing.theme, typing.name, directory)
}

fn render_settings(
    name: &str,
    section: Section,
    theme: fn() -> Theme,
    storage: &Storage,
    directory: &Path,
) -> Result<()> {
    let mut cx = app(theme);
    let storage = storage.clone();
    let window = cx.open_window(WINDOW_SIZE, |window, cx| {
        let settings = cx.new(|cx| {
            let mut settings = SettingsWindow::new(storage, section, window, cx);
            if name == INPUT_SOURCE_GUIDE {
                let monitor = InputSourceMonitor {
                    is_added: Box::new(|| false),
                    is_covered: Box::new(|| false),
                    asks_for_permission: false,
                };
                settings.guide_until_added(monitor, cx);
            }
            settings
        });
        cx.new(|cx| Root::new(settings, window, cx))
    })?;
    // 手前にあるウィンドウの色で描く。
    cx.update_window(window.into(), |_, window, _| window.activate_window())?;
    save(&mut cx, window.into(), theme, name, directory)
}

/// ウィンドウを描画し、画像を書き込む。
fn save(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    theme: fn() -> Theme,
    name: &str,
    directory: &Path,
) -> Result<()> {
    cx.run_until_parked();
    // GPUI は、新しいウィンドウの外観を通知する。通知は配色を置き換える。
    cx.update(|cx| cx.set_global(theme()));
    // 最初のフレームで画像を要求し、次のフレームで表示する。
    for _ in 0..2 {
        cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))?;
        cx.run_until_parked();
    }
    let path = directory.join(format!("{name}.png"));
    let image = DynamicImage::from(cx.capture_screenshot(window)?).into_rgb8();
    let file = BufWriter::new(File::create(&path)?);
    image.write_with_encoder(PngEncoder::new_with_quality(
        file,
        CompressionType::Best,
        FilterType::Adaptive,
    ))?;
    println!("{}", path.display());
    Ok(())
}
