//! naui の UI を種別ごとに試すギャラリー。
//!
//! 表示されるコントロールはすべて OS (またはブラウザ) の実ウィジェット。
//! macOS なら NSButton / NSTextField、Web なら `<button>` / `<input>`。

mod basics;
mod canvas;
mod commands;
mod dialog;
mod files;
mod input;
mod layout;
mod list;
mod media;
mod navigation;
mod parts;
mod table;
mod tasks;

use std::cell::Cell;
use std::rc::Rc;

use naui::{
    AppIcon, GridCell, NavItem, Padding, Result, Scroll, ScrollPolicy, Settings, SidebarItem,
    SidebarSection, Sizing, ToolbarIcon, Track, Ui, Widget,
};

/// ギャラリーの区分。サイドバーと「View」メニューの項目はこの順に並ぶので、
/// どちらの通知の通し番号も、そのまま区分の位置として使える。
///
/// アイコンはサイドバーに出す。[`ToolbarIcon`] の中から近いものを選んでいる。
const SECTIONS: [(&str, ToolbarIcon); 11] = [
    ("Basics", ToolbarIcon::Info),
    ("Input", ToolbarIcon::Edit),
    ("Lists", ToolbarIcon::Search),
    ("Tables", ToolbarIcon::Print),
    ("Navigation", ToolbarIcon::Forward),
    ("Layout", ToolbarIcon::Copy),
    ("Drawing", ToolbarIcon::Cut),
    ("Files", ToolbarIcon::Open),
    ("Media", ToolbarIcon::Share),
    ("Dialogs", ToolbarIcon::New),
    ("Async", ToolbarIcon::Refresh),
];

/// サイドバーで見出しなしの先頭にまとめる数。残りは「More」へ入れる。
const PRIMARY_SECTIONS: usize = 6;

/// サイドバーの中身。見出しで区切っても通し番号は先頭から数える。
fn sidebar_sections() -> Vec<SidebarSection> {
    let items = SECTIONS.map(|(title, icon)| SidebarItem::new(title).icon(icon));
    let (primary, rest) = items.split_at(PRIMARY_SECTIONS);
    vec![
        SidebarSection::untitled(primary.to_vec()),
        SidebarSection::new("More", rest.to_vec()),
    ]
}

/// これより狭い窓では余白を詰める。
const NARROW: f64 = 600.0;

/// 共通の UI 構築。バックエンドによらず同じコードが動く。
pub fn build(ui: &Ui) -> Result<()> {
    // 幅はサイドバー (既定 220) を付けても、中身が従来の 800 を保てる大きさ。
    let window = ui.window("naui UI gallery", 1020.0, 860.0)?;
    let root = ui.grid()?;
    root.set_spacing(0.0, 10.0);
    root.set_column_track(0, Track::FILL);
    // 画面の中身は Grid の Fill 行へ直接置く。Windows の StackPanel は主軸方向の
    // Fill に残りの高さを配らないため、Stack へ入れると下まで伸びない。
    root.set_row_track(0, Track::Auto);
    root.set_row_track(1, Track::FILL);

    // パンくずは画面全体の現在地を示すため、どの区分でも左上に置く。
    // 区分の名前はここに出るので、各画面には題を置かない。
    let crumbs = ui.breadcrumbs()?;
    crumbs.set_items(&NavItem::list(["naui gallery", SECTIONS[0].0]));
    let place = ui.stack(naui::Orientation::Horizontal)?;
    place.append(&crumbs);
    root.attach(&place, GridCell::new(0, 0));

    // 操作の結果は、画面に Label を並べずトーストで知らせる。
    let notice = parts::Notice::new(ui)?;

    // Sidebar もウィンドウに取り付けるもの。選んだ区分の画面だけを下の行へ
    // 出す。取り外しと開閉は「Navigation」の画面で試せる。
    let sidebar = ui.sidebar()?;
    sidebar.set_sections(&sidebar_sections());

    let (media, stop_media) = media::build(ui, &notice)?;

    // 並びは SECTIONS と同じ。
    let panes = [
        basics::build(ui, &window, &notice)?,
        input::build(ui, &notice)?,
        list::build(ui, &notice)?,
        table::build(ui, &notice)?,
        navigation::build(ui, &window, &sidebar, &notice)?,
        layout::build(ui, &window, &notice)?,
        canvas::build(ui, &window, &notice)?,
        files::build(ui, &notice)?,
        media,
        dialog::build(ui, &notice)?,
        tasks::build(ui, &notice)?,
    ];
    let screens = panes
        .iter()
        .map(|pane| scrollable(ui, pane))
        .collect::<Result<Vec<_>>>()?;

    // 余白は窓の幅で変える。デスクトップ向けの広い余白のままだと、
    // スマートフォンでは中身の幅が足りなくなる。
    let fit: Rc<dyn Fn(f64)> = Rc::new({
        let root = root.clone();
        let current = Cell::new(None);
        move |width| {
            let narrow = width < NARROW;
            if current.replace(Some(narrow)) == Some(narrow) {
                return;
            }
            // 広い窓では上だけ詰める。ツールバーの帯 (WinUI では 48px の
            // CommandBar) がすでにタイトルバーと中身を隔てているので、そこへ
            // さらに 20 足すと空きすぎる。狭い窓では左右と下を空けず、
            // スクロールを画面の端まで届かせる。
            let around = if narrow { 0.0 } else { 20.0 };
            root.set_padding(Padding {
                top: 8.0,
                bottom: around,
                start: around,
                end: around,
            });
            let side = if narrow { 16.0 } else { 0.0 };
            place.set_padding(Padding {
                start: side,
                end: side,
                ..Padding::ZERO
            });
            for pane in &panes {
                pane.set_padding(parts::pane_padding(narrow));
            }
        }
    });
    fit(window.size().0);
    window.on_resize({
        let fit = fit.clone();
        move |(width, _)| fit(width)
    });

    // 区分を移る。サイドバー・「View」メニュー・パンくずのどこから選んでも
    // ここを通るので、ほかの 2 つの表示もここでそろえる。
    // サイドバーの `set_selected` は通知しないので、選び直しが回り続けない。
    let go: Rc<dyn Fn(usize)> = Rc::new({
        let root = root.clone();
        let crumbs = crumbs.clone();
        let sidebar = sidebar.clone();
        let current = Cell::new(None);
        move |index| {
            let (Some(screen), Some((title, _))) = (screens.get(index), SECTIONS.get(index)) else {
                return;
            };
            if current.replace(Some(index)) == Some(index) {
                // 同じ区分なら画面は作り直さない。ただしパンくずの先頭を
                // 押して来たときは、押した先が現在地になっているので、
                // いまいる場所を末尾へ戻す。
                crumbs.set_items(&NavItem::list(["naui gallery", *title]));
                return;
            }
            // 画面から外しても再生は止まらないので、区分を移るたびに止める。
            // 止まっているものを止めても何も起きない。
            stop_media();
            root.replace(screen, GridCell::new(0, 1));
            crumbs.set_items(&NavItem::list(["naui gallery", *title]));
            sidebar.set_selected(index);
        }
    });
    go(0);

    sidebar.on_select({
        let go = go.clone();
        move |index| go(index)
    });

    // パンくずの先頭を選ぶと概要 (先頭の区分) へ戻る。現在地側はそのままにする。
    crumbs.on_select({
        let go = go.clone();
        move |index| {
            if index == 0 {
                go(0);
            }
        }
    });

    // サイドバーを外している間も、「View」メニューから区分を移れる。
    let titles = SECTIONS.map(|(title, _)| title);
    commands::attach(ui, &window, &titles, go, &notice)?;

    window.set_child(&root);
    window.set_sidebar(&sidebar);
    window.show();
    // スマートフォンの窓は、出るときに画面の大きさになる。
    fit(window.size().0);
    Ok(())
}

/// 区分の画面をスクロールに載せる。
///
/// ネイティブのウィンドウは、中身がはみ出しても勝手にはスクロールしない
/// (ページごと縦に伸びるのはブラウザだけ)。ギャラリーは 1 つの画面が縦に
/// 長いので、画面ごとにスクロールへ載せて下まで見られるようにする。
///
/// 横は `Never` にしてある。幅はウィンドウに合わせ、縦だけを送る。
/// `Fill` は窓の最小幅を決めないので、画面の中身より狭い窓では右側が切れる。
/// 最小幅は付けない。付けると Breakpoint やサイドバーの自動の開閉を試せる
/// 幅まで窓を狭められなくなる。
fn scrollable(ui: &Ui, pane: &dyn Widget) -> Result<Scroll> {
    let scroll = ui.scroll()?;
    scroll.set_policy(ScrollPolicy::Never, ScrollPolicy::Auto);
    scroll.set_child(pane);
    // スクロールは中身から高さを決めないので、置かれた行いっぱいを指定する。
    scroll.set_sizing(Sizing::fill());
    Ok(scroll)
}

// ネイティブの `start()` と、Web のブラウザから呼ばれる入口を作る。
// ID は配布物 (packaging/ の .desktop と Info.plist) と揃える。違うと GNOME の
// Dock がウィンドウと .desktop を結び付けられず、汎用アイコンと ID 名で出る。
naui::entry!(
    Settings::new("naui UI gallery")
        .app_id("org.naui.Gallery")
        .icon(AppIcon::from_png(include_bytes!("../packaging/icon.png"))?),
    build
);
