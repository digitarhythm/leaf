//! プロジェクトを開いている時の Alt+T シート切り替えダイアログ。
//!
//! タブで表示しているものを上段に横 4 列、閉じているシートを下段に
//! 縦横半分のカードで横 8 列に並べ、拡張子に応じた「書類」風のカードで選択させる。
//!
//! 選択位置の計算はグリッド上のインデックス演算だけで完結するため、
//! 純粋関数として切り出して単体テストの対象にしている。

use crate::i18n::{self, Language};
use std::collections::{BTreeMap, HashSet};
use wasm_bindgen::JsCast;
use yew::prelude::*;

/// グリッド 1 行あたりのカード数
pub const GRID_COLUMNS: usize = 4;

/// カーソルキーの方向
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

/// グリッド上で選択を 1 つ動かす。範囲外へは出ず、端では止まる。
///
/// * 左右は行をまたいで連続移動する（行末の次は次行の先頭）
/// * 上下は 1 行（`columns` 個）分移動する
/// * 下に行があるのに移動先が欠けている（最終行が埋まっていない）場合は末尾へ寄せる
pub fn move_selection(current: usize, total: usize, columns: usize, dir: Dir) -> usize {
    if total == 0 {
        return 0;
    }
    let columns = columns.max(1);
    let last = total - 1;
    let current = current.min(last);

    match dir {
        Dir::Left => current.saturating_sub(1),
        Dir::Right => (current + 1).min(last),
        Dir::Up => {
            if current >= columns {
                current - columns
            } else {
                current
            }
        }
        Dir::Down => {
            // 最終行にいる場合は動かさない
            let last_row_start = (last / columns) * columns;
            if current >= last_row_start {
                current
            } else {
                // 真下が存在しない（最終行が途中まで）場合は末尾のカードへ
                (current + columns).min(last)
            }
        }
    }
}

/// 上段（タブで表示中のもの）の 1 行あたりのカード数
pub const OPEN_COLUMNS: usize = GRID_COLUMNS;
/// 下段（閉じているシート）の 1 行あたりのカード数。縦横半分（面積 1/4）のカードを並べる
pub const CLOSED_COLUMNS: usize = GRID_COLUMNS * 2;

/// 上下 2 段のグリッドで選択を 1 つ動かす（docs/SWITCHER_SPLIT_OPEN_CLOSED_SPEC.md §4）。
///
/// `current` は一覧全体の通し番号（上段 `0..open`、下段 `open..open + closed`）。
/// * 左右は通し番号で動き、段をまたぐ
/// * 段の中の上下は `move_selection` と同じ
/// * 上段の最終行で下: 下段 1 行目の列 `c × 2` へ（足りなければ 1 行目の末尾）
/// * 下段の 1 行目で上: 上段の最終行の列 `c ÷ 2` へ（足りなければ上段の末尾）
pub fn move_selection_split(current: usize, open: usize, closed: usize, dir: Dir) -> usize {
    let total = open + closed;
    if total == 0 {
        return 0;
    }
    let last = total - 1;
    let current = current.min(last);

    match dir {
        Dir::Left => current.saturating_sub(1),
        Dir::Right => (current + 1).min(last),
        Dir::Up | Dir::Down if current < open => {
            let open_last_row_start = ((open - 1) / OPEN_COLUMNS) * OPEN_COLUMNS;
            if dir == Dir::Down && current >= open_last_row_start && closed > 0 {
                // 上段の最終行 → 下段の 1 行目（画面上で同じ横位置）
                let col = (current - open_last_row_start) * 2;
                let first_row_last = closed.min(CLOSED_COLUMNS) - 1;
                open + col.min(first_row_last)
            } else {
                move_selection(current, open, OPEN_COLUMNS, dir)
            }
        }
        Dir::Up | Dir::Down => {
            let local = current - open;
            if dir == Dir::Up && local < CLOSED_COLUMNS && open > 0 {
                // 下段の 1 行目 → 上段の最終行（画面上で同じ横位置）
                let open_last_row_start = ((open - 1) / OPEN_COLUMNS) * OPEN_COLUMNS;
                (open_last_row_start + local / 2).min(open - 1)
            } else {
                open + move_selection(local, closed, CLOSED_COLUMNS, dir)
            }
        }
    }
}

/// 拡張子から書類カードの見た目の系統を決める。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocStyle {
    /// Markdown: 見出し行が並ぶ書類
    Markdown,
    /// ソースコード: 行番号付きの書類
    Code,
    /// プレーンテキスト
    Text,
}

impl DocStyle {
    /// シート名（`{guid}.{拡張子}`）や拡張子文字列から判定する
    pub fn from_extension(ext: &str) -> Self {
        let ext = ext.trim().trim_start_matches('.').to_lowercase();
        match ext.as_str() {
            "md" | "markdown" => DocStyle::Markdown,
            "txt" | "text" | "log" | "csv" | "" => DocStyle::Text,
            _ => DocStyle::Code,
        }
    }
}

/// ファイル名から拡張子を取り出す（大文字化した表示用の文字列）。
/// 拡張子が無い場合は空文字。
pub fn display_extension(file_name: &str) -> String {
    match file_name.rfind('.') {
        Some(pos) if pos + 1 < file_name.len() && pos > 0 => {
            file_name[pos + 1..].to_uppercase()
        }
        _ => String::new(),
    }
}

// ---------------------------------------------------------------------------
// 一覧の組み立て（純粋関数・単体テスト対象）
//
// プロジェクトを開いても所属シートは開かず、Alt+R で選んだものだけを開く
// 仕様（docs/PROJECT_SHEET_ON_DEMAND_SPEC.md）のための型と関数。
// 表示（yew）とは切り離し、入力から一覧の並びを決めるだけにしている。
// ---------------------------------------------------------------------------

/// Alt+R に並べる 1 件の種類
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitcherItemKind {
    /// 起動中のターミナル
    Terminal,
    /// タブとして開いているシート
    OpenSheet,
    /// プロジェクトに属するが、まだタブとして開いていないシート
    ClosedSheet,
    /// プロジェクトに属するが、タブとして開いていないローカルファイル（このマシンの分）
    ClosedLocalFile,
}

/// シートの置き場所（Alt+R・Alt+P のオレンジの枠の印。docs/PROJECT_LOCAL_FILES_SPEC.md §4.5）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetSource {
    /// Google Drive のシート
    Remote,
    /// このマシンのローカルファイル
    Local,
}

impl SheetSource {
    /// 表示名の i18n キー
    pub fn i18n_key(self) -> &'static str {
        match self {
            SheetSource::Remote => "sheet_source_remote",
            SheetSource::Local => "sheet_source_local",
        }
    }
}

/// 開いているシートの置き場所。ローカルなら Local、Drive の guid があれば Remote、
/// どちらでもない（未保存の新規シート）は None（印を出さない）
pub fn sheet_source(guid: Option<&str>, is_local: bool) -> Option<SheetSource> {
    if is_local {
        Some(SheetSource::Local)
    } else if guid.map(|g| !g.is_empty()).unwrap_or(false) {
        Some(SheetSource::Remote)
    } else {
        None
    }
}

/// Alt+R に並べる 1 件
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitcherItem {
    pub kind: SwitcherItemKind,
    /// Terminal / OpenSheet はタブ ID、ClosedSheet はプロジェクト上の guid
    pub id: String,
    pub title: String,
    /// OpenSheet は本文、ClosedSheet は設定ファイルのプレビュー（先頭 20 行）、Terminal は空
    pub content: String,
    pub tab_color: String,
    /// 置き場所の印（タイトルの右）。ターミナル・未保存の新規シートは None
    pub source: Option<SheetSource>,
}

/// カードの右下に出すバッジ（docs/SHEET_RELOAD_AND_SWITCHER_BADGE_SPEC.md §2）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitcherBadge {
    /// 今アクティブなシート／ターミナル（オレンジ「編集中」）
    Editing,
    /// タブで開いているがアクティブではない（緑「表示中」）
    Open,
}

/// 選択結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitcherSelection {
    /// 既に開いているタブ（シートまたはターミナル）へ切り替える
    Tab(String),
    /// まだ開いていないプロジェクトのシートを Drive から読み込んで開く
    Load { guid: String },
    /// 閉じているプロジェクトのローカルファイルを開く（docs/PROJECT_LOCAL_FILES_SPEC.md §4.3）
    LoadLocal { path: String },
}

/// 一覧を組み立てる入力: 現在のプロジェクトのタブとして表示中のシート
/// （所属シートのほか、未保存の新規シートやローカルシートも含む）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenSheetInput {
    pub id: String,
    pub guid: Option<String>,
    pub title: String,
    pub content: String,
    pub tab_color: String,
    /// ローカルファイルのタブか
    pub is_local: bool,
}

impl SwitcherItem {
    /// この項目を選んだ時に行う動作
    pub fn selection(&self) -> SwitcherSelection {
        match self.kind {
            SwitcherItemKind::ClosedSheet => SwitcherSelection::Load { guid: self.id.clone() },
            SwitcherItemKind::ClosedLocalFile => SwitcherSelection::LoadLocal { path: self.id.clone() },
            SwitcherItemKind::Terminal | SwitcherItemKind::OpenSheet => {
                SwitcherSelection::Tab(self.id.clone())
            }
        }
    }

    /// カードに出すバッジ。未オープンの所属シートには出さない。
    pub fn badge(&self, is_active: bool) -> Option<SwitcherBadge> {
        match self.kind {
            SwitcherItemKind::ClosedSheet | SwitcherItemKind::ClosedLocalFile => None,
            SwitcherItemKind::OpenSheet | SwitcherItemKind::Terminal => {
                Some(if is_active { SwitcherBadge::Editing } else { SwitcherBadge::Open })
            }
        }
    }

    fn from_open_sheet(sheet: &OpenSheetInput) -> Self {
        Self {
            kind: SwitcherItemKind::OpenSheet,
            id: sheet.id.clone(),
            title: sheet.title.clone(),
            content: sheet.content.clone(),
            tab_color: sheet.tab_color.clone(),
            source: sheet_source(sheet.guid.as_deref(), sheet.is_local),
        }
    }
}

/// Alt+R の一覧を組み立てる。
///
/// * `terminals`: 現在のプロジェクトのターミナル（タブ ID, 表示名）。渡された順で先頭に置く
/// * `project_sheet_guids`: `Project.sheets`（登録順）
/// * `previews`: `ProjectStore.previews`（guid → 先頭 20 行）
/// * `extensions`: `ProjectStore.extensions`（guid → 拡張子）
/// * `open_sheets`: 現在のプロジェクトのタブとして表示中のシート
///
/// 並び順と突き合わせの規則は仕様書 §4 を参照。
pub fn build_switcher_items(
    terminals: &[(String, String)],
    project_sheet_guids: &[String],
    previews: &BTreeMap<String, String>,
    extensions: &BTreeMap<String, String>,
    open_sheets: &[OpenSheetInput],
) -> Vec<SwitcherItem> {
    let mut items: Vec<SwitcherItem> = terminals
        .iter()
        .map(|(id, title)| SwitcherItem {
            kind: SwitcherItemKind::Terminal,
            id: id.clone(),
            title: title.clone(),
            content: String::new(),
            tab_color: String::new(),
            source: None,
        })
        .collect();

    // 開いている各シートが対応しうる guid の候補（`abc` / `abc.md` の表記揺れを吸収）
    let keys: Vec<Vec<String>> = open_sheets
        .iter()
        .map(|s| crate::tabs::sheet_project_keys(s.guid.as_deref(), &s.title))
        .collect();
    // 所属シートに一致した開いているシートは末尾の非所属グループに重ねて出さない
    let mut matched = vec![false; open_sheets.len()];
    let mut seen_guids: HashSet<&String> = HashSet::new();
    let mut opened: Vec<SwitcherItem> = Vec::new();
    let mut closed: Vec<SwitcherItem> = Vec::new();

    for guid in project_sheet_guids {
        // 同じ guid が二重に登録されていても 1 回だけ出す
        if !seen_guids.insert(guid) {
            continue;
        }
        let found = (0..open_sheets.len()).find(|&i| !matched[i] && keys[i].iter().any(|k| k == guid));
        match found {
            Some(i) => {
                matched[i] = true;
                opened.push(SwitcherItem::from_open_sheet(&open_sheets[i]));
            }
            None => closed.push(SwitcherItem {
                kind: SwitcherItemKind::ClosedSheet,
                id: guid.clone(),
                // 拡張子が記録済みなら付けて、開いているシートと同じ描画にする
                // （docs/PREVIEW_THUMBNAIL_RENDERING_SPEC.md §4.4）
                title: match extensions.get(guid) {
                    Some(ext) => format!("{}.{}", guid, ext),
                    None => guid.clone(),
                },
                content: previews.get(guid).cloned().unwrap_or_default(),
                tab_color: String::new(),
                source: Some(SheetSource::Remote),
            }),
        }
    }

    // 上段: オープン済みの所属シート（登録順）→ 所属シートに一致しない開いているシートのうち
    // リモート・未保存の新規（渡された順）→ ローカル（渡された順）。下段: 未オープンの所属シート（登録順）。
    // 閉じているシートは常に末尾にまとめる（docs/SWITCHER_SPLIT_OPEN_CLOSED_SPEC.md §3、
    // docs/SWITCHER_REMOTE_BEFORE_LOCAL_SPEC.md）
    items.extend(opened);
    let unmatched: Vec<&OpenSheetInput> =
        open_sheets.iter().enumerate().filter(|(i, _)| !matched[*i]).map(|(_, s)| s).collect();
    items.extend(unmatched.iter().filter(|s| !s.is_local).map(|s| SwitcherItem::from_open_sheet(s)));
    items.extend(unmatched.iter().filter(|s| s.is_local).map(|s| SwitcherItem::from_open_sheet(s)));
    items.extend(closed);
    items
}

/// 閉じているプロジェクトのローカルファイルを、一覧の末尾（下段の最後）に足す
/// （docs/PROJECT_LOCAL_FILES_SPEC.md §4.3）。`paths` は渡された順。表示名はファイル名
pub fn with_closed_local_files(items: Vec<SwitcherItem>, paths: &[String]) -> Vec<SwitcherItem> {
    let mut items = items;
    items.extend(paths.iter().map(|path| SwitcherItem {
        kind: SwitcherItemKind::ClosedLocalFile,
        id: path.clone(),
        title: crate::tabs::file_name_of(path).to_string(),
        content: String::new(),
        tab_color: String::new(),
        source: Some(SheetSource::Local),
    }));
    items
}

/// 上段（タブで表示中のもの）の件数。`build_switcher_items` の結果では
/// 閉じているシートが末尾にまとまるので、これが上下の境目になる。
pub fn open_count(items: &[SwitcherItem]) -> usize {
    items
        .iter()
        .take_while(|i| !matches!(i.kind, SwitcherItemKind::ClosedSheet | SwitcherItemKind::ClosedLocalFile))
        .count()
}

#[derive(Properties, PartialEq)]
pub struct ProjectSheetSwitcherProps {
    /// 並べるカード。`build_switcher_items` で組み立てたもの
    pub sheets: Vec<SwitcherItem>,
    pub active_sheet_id: Option<String>,
    /// 選択確定。開いているタブへの切り替えか、未オープンのシートの読み込みかを渡す。
    pub on_select: Callback<SwitcherSelection>,
    pub on_close: Callback<()>,
    /// 外部（Alt+R の再押下）から閉じるためのトリガー。
    /// 値が変わるとダイアログ自身の閉じる処理を実行し、
    /// Esc と同じスライドアップのアニメーションで閉じる。
    #[prop_or(0)]
    pub close_trigger: u32,
}

/// 書類カードの中身に描画する行数。
/// 縮小表示のため通常のプレビューより多くの行が入る。全文を描画すると
/// カード枚数ぶんの描画コストが嵩むため上限を設ける。
/// 選択中のカードはスクロールできるので、カードの高さより多めに描画する。
const DOC_PREVIEW_LINES: usize = 150;

#[function_component(ProjectSheetSwitcher)]
pub fn project_sheet_switcher(props: &ProjectSheetSwitcherProps) -> Html {
    let lang = Language::detect();
    let root_ref = use_node_ref();
    let is_closing = use_state(|| false);
    // 閉じ始めたかどうかを、下のフォーカス監視リスナーから読むための ref
    // （UseStateHandle はリスナー登録時の値で固定されてしまうため）
    let closing_ref = use_mut_ref(|| false);
    // Tauri(デスクトップ)版は同じ指定でも文字が小さく見えるため一回り大きくする
    // （シート選択ダイアログのファイル名ラベルと同じ調整）
    let is_desktop = crate::js_interop::is_tauri();
    // ブラウザ版はこのサイズがちょうど良いので変えず、デスクトップ版だけ大きくする
    let head_text_class = if is_desktop { "text-sm" } else { "text-[9px]" };
    let badge_text_class = if is_desktop { "text-[11px]" } else { "text-[8px]" };
    // 右下の状態バッジ（「編集中」「表示中」）は拡張子バッジより一回り大きくして目に付くようにする
    let state_badge_text_class = if is_desktop { "text-xs" } else { "text-[10px]" };
    // タイトルバーの高さもデスクトップ版だけ広げる
    let head_pad_class = if is_desktop { "py-1.5" } else { "py-1" };
    // 下段（閉じているシート）の小さいカード用。縦横半分にするが、文字は読める大きさを残す
    let head_text_small_class = if is_desktop { "text-[10px]" } else { "text-[7px]" };
    let badge_text_small_class = if is_desktop { "text-[8px]" } else { "text-[6px]" };
    let head_pad_small_class = if is_desktop { "py-1" } else { "py-0.5" };
    // カード内のプレビューの描画は重い（marked / highlight.js）。
    // 最初の描画で実行するとロールダウンのアニメーションが表示されないまま
    // 終わってしまう（特にデスクトップ版の WebView で顕著）ため、
    // アニメーションが終わってから内容を作る。
    let content_ready = use_state(|| false);
    {
        let cr = content_ready.clone();
        use_effect_with((), move |_| {
            gloo::timers::callback::Timeout::new(120, move || cr.set(true)).forget();
            || ()
        });
    }
    // 選択が変わるたびに再計算しないよう、シートの内容が変わった時だけ作り直す
    let rendered_docs = use_memo((props.sheets.clone(), *content_ready), |(sheets, ready)| {
        if !*ready {
            return Vec::new();
        }
        sheets
            .iter()
            .map(|sheet| {
                if sheet.kind == SwitcherItemKind::Terminal {
                    return None;
                }
                let ext = display_extension(&sheet.title);
                let style = DocStyle::from_extension(&ext);
                doc_html(sheet, style, &ext)
            })
            .collect::<Vec<Option<String>>>()
    });

    // 初期選択は現在アクティブなシート
    let selected = use_state({
        let sheets = props.sheets.clone();
        let active = props.active_sheet_id.clone();
        move || {
            active
                .and_then(|id| sheets.iter().position(|s| s.id == id))
                .unwrap_or(0)
        }
    });

    {
        let root = root_ref.clone();
        use_effect_with((), move |_| {
            let r = root.clone();
            gloo::timers::callback::Timeout::new(10, move || {
                if let Some(el) = r.cast::<web_sys::HtmlElement>() {
                    let _ = el.focus();
                }
            })
            .forget();
            || ()
        });
    }

    // 開いている間はダイアログにフォーカスを保つ。
    //
    // タブ切り替えやシート選択の処理は 50〜150ms 後にエディタへフォーカスを戻す。
    // ダイアログを開く直前にそれらが走っていると、上の初回フォーカス(10ms)より
    // 後にタイマーが発火してエディタへフォーカスを奪われる。
    // ダイアログ外へ移ったフォーカスは引き戻す（閉じ始めてからは何もしない）。
    {
        let root = root_ref.clone();
        let closing_ref = closing_ref.clone();
        use_effect_with((), move |_| {
            let doc = web_sys::window().unwrap().document().unwrap();
            let listener = gloo::events::EventListener::new(&doc, "focusin", move |e| {
                if *closing_ref.borrow() {
                    return;
                }
                let el = match root.cast::<web_sys::HtmlElement>() {
                    Some(el) => el,
                    None => return,
                };
                let inside = e
                    .target()
                    .and_then(|t| t.dyn_into::<web_sys::Node>().ok())
                    .map(|n| el.contains(Some(&n)))
                    .unwrap_or(false);
                if inside {
                    return;
                }
                // focusin ハンドラの中から直接 focus() を呼ぶと、同期的に次の
                // focusin が発火してこのクロージャへ再入する。wasm-bindgen は
                // クロージャの再入を許さず
                // 「closure invoked recursively or after being dropped」で
                // パニックしアプリがハングするため、次のタスクへ逃がす。
                gloo::timers::callback::Timeout::new(0, move || {
                    let _ = el.focus();
                })
                .forget();
            });
            move || drop(listener)
        });
    }

    let handle_close = {
        let on_close = props.on_close.clone();
        let is_closing = is_closing.clone();
        let closing_ref = closing_ref.clone();
        Callback::from(move |_: ()| {
            *closing_ref.borrow_mut() = true;
            is_closing.set(true);
            let cb = on_close.clone();
            gloo::timers::callback::Timeout::new(100, move || cb.emit(())).forget();
        })
    };

    // Alt+R の再押下による外部クローズ（初回マウント時はスキップ）
    {
        let handle_close_trigger = handle_close.clone();
        let close_trigger = props.close_trigger;
        let is_first_render = use_mut_ref(|| true);
        use_effect_with(close_trigger, move |_| {
            if *is_first_render.borrow() {
                *is_first_render.borrow_mut() = false;
            } else {
                handle_close_trigger.emit(());
            }
            || ()
        });
    }

    let confirm = {
        let on_select = props.on_select.clone();
        let sheets = props.sheets.clone();
        let selected = selected.clone();
        let is_closing = is_closing.clone();
        Callback::from(move |_: ()| {
            if let Some(sheet) = sheets.get(*selected) {
                let selection = sheet.selection();
                is_closing.set(true);
                let cb = on_select.clone();
                gloo::timers::callback::Timeout::new(100, move || cb.emit(selection.clone())).forget();
            }
        })
    };

    let on_keydown = {
        let selected = selected.clone();
        let open_len = open_count(&props.sheets);
        let closed_len = props.sheets.len() - open_len;
        let close = handle_close.clone();
        let confirm = confirm.clone();
        Callback::from(move |e: KeyboardEvent| {
            e.stop_propagation();
            let dir = match e.key().as_str() {
                "ArrowLeft" => Some(Dir::Left),
                "ArrowRight" => Some(Dir::Right),
                "ArrowUp" => Some(Dir::Up),
                "ArrowDown" => Some(Dir::Down),
                "Enter" => {
                    e.prevent_default();
                    confirm.emit(());
                    return;
                }
                "Escape" => {
                    e.prevent_default();
                    close.emit(());
                    return;
                }
                _ => None,
            };
            if let Some(dir) = dir {
                e.prevent_default();
                selected.set(move_selection_split(*selected, open_len, closed_len, dir));
            }
        })
    };

    // 選択カードを常に見える位置へスクロールする
    {
        let sel = *selected;
        use_effect_with(sel, move |sel| {
            let id = format!("leaf-switcher-card-{}", sel);
            if let Some(el) = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.get_element_by_id(&id))
            {
                let opts = web_sys::ScrollIntoViewOptions::new();
                opts.set_block(web_sys::ScrollLogicalPosition::Nearest);
                el.scroll_into_view_with_scroll_into_view_options(&opts);
            }
            || ()
        });
    }

    // 上段（タブで表示中のもの）と下段（閉じているシート）の境目
    // （docs/SWITCHER_SPLIT_OPEN_CLOSED_SPEC.md）
    let open_len = open_count(&props.sheets);

    // カード 1 枚。下段（閉じているシート）は縦横半分の小さいカードにする
    let render_card = |i: usize, sheet: &SwitcherItem| -> Html {
        let small = sheet.kind == SwitcherItemKind::ClosedSheet;
                let is_sel = i == *selected;
                let is_active = props.active_sheet_id.as_deref() == Some(sheet.id.as_str());
                let ext = display_extension(&sheet.title);
                let style = DocStyle::from_extension(&ext);
                let sel_click = selected.clone();
                let confirm_dbl = confirm.clone();
                let sel_dbl = selected.clone();
                html! {
                    <div
                        id={format!("leaf-switcher-card-{}", i)}
                        onclick={move |_| sel_click.set(i)}
                        ondblclick={move |_| { sel_dbl.set(i); confirm_dbl.emit(()); }}
                        class={classes!(
                            // 書類を模したカード（横:縦 = 1:1）
                            "group", "relative", "aspect-square", if small { "rounded" } else { "rounded-md" }, "overflow-hidden",
                            "cursor-pointer", "transition-all", "duration-150", "flex", "flex-col",
                            // 選択中は枠線を太くし、それ以外は暗くして見分けやすくする
                            // （下段の小さいカードは枠線も細くする）
                            match (is_sel, small) {
                                (true, false) => vec!["border-4", "border-emerald-400", "ring-4", "ring-emerald-500/30", "scale-[1.02]", "shadow-xl", "opacity-100"],
                                (true, true) => vec!["border-2", "border-emerald-400", "ring-2", "ring-emerald-500/30", "scale-[1.04]", "shadow-xl", "opacity-100"],
                                (false, false) => vec!["border-2", "border-white/20", "hover:border-emerald-500/60", "opacity-50", "hover:opacity-90"],
                                (false, true) => vec!["border", "border-white/20", "hover:border-emerald-500/60", "opacity-50", "hover:opacity-90"],
                            }
                        )}
                    >
                        // 書類の上端（タブ色 + 1行目の見出し + 拡張子）
                        // ※ ターミナルはアイコン表示に切り替える
                        <div class={classes!("flex", "items-center", "gap-1", if small { "px-1" } else { "px-2" }, if small { head_pad_small_class } else { head_pad_class }, "bg-gray-800", "border-b", "border-white/10", "flex-shrink-0")}>
                            <span class={classes!(if small { "w-1.5 h-1.5" } else { "w-2 h-2" }, "rounded-full", "flex-shrink-0")} style={format!("background-color: {};", sheet.tab_color)}></span>
                            // 1行目を可能な限り表示する（入り切らない分は省略）
                            <span class={classes!("min-w-0", "truncate", if small { head_text_small_class } else { head_text_class }, "font-bold",
                                if is_sel { "text-white" } else { "text-gray-300" })}
                                title={card_heading(sheet)}
                            >
                                { card_heading(sheet) }
                            </span>
                            // 置き場所の印（タイトルの右。docs/PROJECT_LOCAL_FILES_SPEC.md §4.5）
                            { source_badge(sheet.source, small) }
                            <span class="flex-1"></span>
                            <span class={classes!("px-1", "rounded", if small { badge_text_small_class } else { badge_text_class }, "font-black", "uppercase", "tracking-tighter", "flex-shrink-0",
                                if sheet.kind == SwitcherItemKind::Terminal { "bg-gray-500/20 text-gray-300" } else { "" },
                                match style {
                                    DocStyle::Markdown => "bg-sky-500/20 text-sky-300",
                                    DocStyle::Code => "bg-amber-500/20 text-amber-300",
                                    DocStyle::Text => "bg-emerald-500/20 text-emerald-300",
                                })}>
                                { if ext.is_empty() { "—".to_string() } else { ext.clone() } }
                            </span>
                        </div>
                        // 書類の中身（プレビュー画面と同じレンダリング。結果はキャッシュ済み）
                        // 選択中のカードだけスクロールできるようにする。
                        // overscroll-contain で、端まで来てもグリッド側へスクロールが
                        // 波及しないようにしている。
                        // シートは最後の 2 行をフェードアウトする（背景ごと消えないよう、マスクは内側の枠に掛ける）
                        <div class={classes!("flex-1", "min-h-0",
                            if sheet.kind == SwitcherItemKind::Terminal { "bg-[#1d2021]" } else { "bg-[#fdf6e3]" })}>
                        <div class={classes!("h-full",
                            if sheet.kind == SwitcherItemKind::Terminal { vec![] } else { vec!["leaf-fade-tail", if small { "leaf-fade-switcher-small" } else { "leaf-fade-switcher" }] },
                            if is_sel { vec!["overflow-y-auto", "overscroll-contain", "custom-scrollbar"] }
                            else { vec!["overflow-hidden"] })}>
                            {
                                if sheet.kind == SwitcherItemKind::Terminal {
                                    // ターミナルは中身を描画せず、ターミナルらしい見た目にする
                                    html! {
                                        <div class="w-full h-full flex items-center justify-center text-emerald-500/70">
                                            <svg xmlns="http://www.w3.org/2000/svg" class="h-10 w-10" fill="none" viewBox="0 0 24 24" stroke="currentColor"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5" d="M8 9l3 3-3 3m5 0h3M4 5h16a1 1 0 011 1v12a1 1 0 01-1 1H4a1 1 0 01-1-1V6a1 1 0 011-1z" /></svg>
                                        </div>
                                    }
                                } else if !*content_ready {
                                    // 描画準備中は白紙のまま（レイアウトは確定しているのでガタつかない）
                                    html! {}
                                } else {
                                match rendered_docs.get(i).and_then(|d| d.clone()) {
                                    Some(html_str) => html! {
                                        <div class={classes!("markdown-body", "max-w-none", if small { "leaf-switcher-doc-small" } else { "leaf-switcher-doc" })}>
                                            { Html::from_html_unchecked(AttrValue::from(html_str)) }
                                        </div>
                                    },
                                    None => html! {
                                        <div class="text-[8px] text-gray-600 italic p-2">{ "(empty)" }</div>
                                    },
                                }
                                }
                            }
                        </div>
                        </div>
                        // 右下のバッジ: アクティブは「編集中」（オレンジ）、タブで開いているものは
                        // 「表示中」（緑）、未オープンは無し
                        if let Some(badge) = sheet.badge(is_active) {
                            <div class={classes!("absolute", "bottom-1", "right-1", "px-1.5", "py-1", "rounded", "text-white",
                                state_badge_text_class, "font-black", "uppercase", "tracking-tighter",
                                match badge {
                                    SwitcherBadge::Editing => "bg-orange-500",
                                    SwitcherBadge::Open => "bg-emerald-600",
                                })}>
                                { match badge {
                                    SwitcherBadge::Editing => i18n::t("editing_sheet", lang),
                                    SwitcherBadge::Open => i18n::t("active_sheet", lang),
                                } }
                            </div>
                        }
                    </div>
                }
    };

    html! {
        <div
            ref={root_ref}
            tabindex="0"
            onkeydown={on_keydown}
            class="fixed inset-0 z-[150] flex items-start justify-center outline-none pointer-events-auto"
            onclick={|e: MouseEvent| e.stop_propagation()}
        >
            <div class={classes!(
                "absolute", "inset-0", "bg-black",
                if *is_closing { "animate-backdrop-out" } else { "animate-backdrop-in" }
            )} onclick={handle_close.reform(|_| ())}></div>

            // 上端から幅80% / 高さ90% で 0.1 秒でロールダウン
            <div
                class={classes!(
                    "relative", "flex", "flex-col", "bg-gray-900", "border-2", "border-emerald-500",
                    "rounded-b-lg", "shadow-2xl", "overflow-hidden",
                    if *is_closing { "animate-roll-down-out" } else { "animate-roll-down-in" }
                )}
                style="width: 80%; height: 90%;"
                onclick={|e: MouseEvent| e.stop_propagation()}
            >
                <div class="flex items-center justify-between px-4 py-2 border-b border-white/10 flex-shrink-0">
                    <span class="text-[10px] font-black uppercase tracking-widest text-gray-500">
                        { i18n::t("project_sheets", lang) }
                    </span>
                    <div class="flex items-center gap-3 text-[10px] text-gray-500">
                        <span class="flex items-center gap-1"><kbd class="px-1 py-0.5 bg-gray-800 rounded text-gray-400 font-mono">{"←↑↓→"}</kbd>{ i18n::t("key_navigate", lang) }</span>
                        <span class="flex items-center gap-1"><kbd class="px-1 py-0.5 bg-gray-800 rounded text-gray-400 font-mono">{"Enter"}</kbd>{ i18n::t("key_confirm", lang) }</span>
                    </div>
                </div>

                <div class="flex-1 overflow-y-auto custom-scrollbar p-4">
                    if props.sheets.is_empty() {
                        <div class="h-full flex items-center justify-center text-gray-600 text-xs">
                            { i18n::t("no_project_sheets", lang) }
                        </div>
                    } else {
                        // 上段: タブで表示中のもの（横 4 列）
                        if open_len > 0 {
                            <div class="grid grid-cols-4 gap-4">
                                { for (0..open_len).map(|i| render_card(i, &props.sheets[i])) }
                            </div>
                        }
                        // 下段: 閉じているシート（縦横半分のカードを横 8 列）
                        if open_len < props.sheets.len() {
                            if open_len > 0 {
                                <div class="flex items-center gap-3 mt-6 mb-3">
                                    <span class="text-[10px] font-black uppercase tracking-widest text-gray-500 flex-shrink-0">
                                        { i18n::t("closed_sheets", lang) }
                                    </span>
                                    <div class="flex-1 h-px bg-white/10"></div>
                                </div>
                            }
                            <div class="grid grid-cols-8 gap-2">
                                { for (open_len..props.sheets.len()).map(|i| render_card(i, &props.sheets[i])) }
                            </div>
                        }
                    }
                </div>
            </div>
        </div>
    }
}

/// カードのヘッダーに出す見出し。本文の 1 行目（空行はスキップ）を使い、
/// 本文が空ならファイル名で代替する。
/// Markdown の見出し記号は邪魔になるので落とす。
/// 置き場所の印（「ローカル」「リモート」）。角丸の枠で囲む（ローカルはオレンジ、リモートはグリーン）
/// （docs/PROJECT_LOCAL_FILES_SPEC.md §4.5）。None なら何も出さない
pub fn source_badge(source: Option<SheetSource>, small: bool) -> Html {
    match source {
        Some(source) => html! {
            // ローカルはオレンジ、リモートは Leaf のグリーン（ロゴと同じ green-500）
            <span class={classes!("px-1", "rounded", "border",
                                  match source {
                                      SheetSource::Local => "border-orange-400 text-orange-400",
                                      SheetSource::Remote => "border-green-500 text-green-500",
                                  },
                                  "font-bold", "leading-tight", "flex-shrink-0", "whitespace-nowrap",
                                  if small { "text-[8px]" } else { "text-[10px]" })}>
                { i18n::t(source.i18n_key(), Language::detect()) }
            </span>
        },
        None => html! {},
    }
}

/// カードの見出し（docs/HIDE_REMOTE_FILE_NAMES_SPEC.md）。本文の先頭行（先頭の `#` は除く）。
/// 本文が空なら、ローカルファイルはファイル名、それ以外は「---」
/// （リモートシートのファイル名 `{guid}.{拡張子}` は出さない）
fn card_heading(sheet: &SwitcherItem) -> String {
    let line = sheet
        .content
        .lines()
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
        .map(|l| l.trim_start_matches('#').trim().to_string())
        .filter(|l| !l.is_empty());
    match line {
        Some(l) => l,
        None if sheet.source == Some(SheetSource::Local) => sheet.title.clone(),
        None => "---".to_string(),
    }
}

/// 拡張子に応じてレンダリングした「書類の中身」の HTML を返す。
///
/// プレビュー画面（preview.rs）と同じレンダラを使うことで、
/// Markdown は整形済みの見た目、ソースコードはシンタックスハイライト付きになる。
/// カードが小さいため、冒頭の一定行数だけを対象にする（重い描画を避ける）。
///
/// 本文が空の場合は None。
fn doc_html(sheet: &SwitcherItem, style: DocStyle, ext: &str) -> Option<String> {
    let head: String = sheet
        .content
        .lines()
        .take(DOC_PREVIEW_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    if head.trim().is_empty() {
        return None;
    }

    // プレビュー画面（preview.rs）と同じ分岐にする。
    // Markdown は marked、それ以外は highlight.js で描画される。
    let rendered = if style == DocStyle::Markdown {
        crate::js_interop::render_markdown(&head)
    } else {
        let lang = ext.to_lowercase();
        let code_html = crate::js_interop::highlight_code(&head, &lang);
        format!(
            r#"<pre><code class="hljs language-{}">{}</code></pre>"#,
            lang, code_html
        )
    };
    Some(rendered)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 12 枚（4 列 x 3 行ちょうど）を基本形とする
    const FULL: usize = 12;

    #[test]
    fn left_and_right_move_one_step_across_rows() {
        assert_eq!(move_selection(0, FULL, 4, Dir::Right), 1);
        // 行末（index 3）の右は次の行の先頭（index 4）
        assert_eq!(move_selection(3, FULL, 4, Dir::Right), 4);
        assert_eq!(move_selection(4, FULL, 4, Dir::Left), 3);
    }

    #[test]
    fn left_and_right_stop_at_both_ends() {
        assert_eq!(move_selection(0, FULL, 4, Dir::Left), 0);
        assert_eq!(move_selection(11, FULL, 4, Dir::Right), 11);
    }

    #[test]
    fn up_and_down_move_one_row() {
        assert_eq!(move_selection(0, FULL, 4, Dir::Down), 4);
        assert_eq!(move_selection(4, FULL, 4, Dir::Down), 8);
        assert_eq!(move_selection(8, FULL, 4, Dir::Up), 4);
        assert_eq!(move_selection(4, FULL, 4, Dir::Up), 0);
    }

    #[test]
    fn up_on_first_row_stays() {
        for i in 0..4 {
            assert_eq!(move_selection(i, FULL, 4, Dir::Up), i);
        }
    }

    #[test]
    fn down_on_last_row_stays() {
        for i in 8..12 {
            assert_eq!(move_selection(i, FULL, 4, Dir::Down), i);
        }
    }

    #[test]
    fn down_into_incomplete_last_row_snaps_to_last_card() {
        // 10 枚 = 4 + 4 + 2。index 6（2行目3列目）の真下は存在しない
        assert_eq!(move_selection(6, 10, 4, Dir::Down), 9, "末尾のカードへ寄せる");
        assert_eq!(move_selection(7, 10, 4, Dir::Down), 9);
        // 真下が存在する場合はそのまま真下へ
        assert_eq!(move_selection(5, 10, 4, Dir::Down), 9);
        assert_eq!(move_selection(4, 10, 4, Dir::Down), 8);
        // 既に最終行なら動かない
        assert_eq!(move_selection(8, 10, 4, Dir::Down), 8);
        assert_eq!(move_selection(9, 10, 4, Dir::Down), 9);
    }

    #[test]
    fn single_row_has_no_vertical_movement() {
        assert_eq!(move_selection(1, 3, 4, Dir::Up), 1);
        assert_eq!(move_selection(1, 3, 4, Dir::Down), 1);
        assert_eq!(move_selection(1, 3, 4, Dir::Right), 2);
        assert_eq!(move_selection(2, 3, 4, Dir::Right), 2);
    }

    #[test]
    fn empty_and_out_of_range_inputs_are_safe() {
        // 0 枚: どの方向でも 0（パニックしない）
        for dir in [Dir::Left, Dir::Right, Dir::Up, Dir::Down] {
            assert_eq!(move_selection(0, 0, 4, dir), 0);
            assert_eq!(move_selection(5, 0, 4, dir), 0);
        }
        // 範囲外の current は末尾に丸められる
        assert_eq!(move_selection(99, FULL, 4, Dir::Left), 10);
        assert_eq!(move_selection(99, FULL, 4, Dir::Right), 11);
        // columns=0 は 1 列として扱う
        assert_eq!(move_selection(0, FULL, 0, Dir::Down), 1);
    }

    // --- 上下 2 段のカーソル移動（docs/SWITCHER_SPLIT_OPEN_CLOSED_SPEC.md §4） ---
    // 上段 6 枚（4 列: 0-3 / 4-5）、下段 10 枚（8 列: 6-13 / 14-15）を基本形とする
    const OPEN: usize = 6;
    const CLOSED: usize = 10;

    #[test]
    fn split_left_right_cross_the_boundary() {
        assert_eq!(move_selection_split(5, OPEN, CLOSED, Dir::Right), 6);
        assert_eq!(move_selection_split(6, OPEN, CLOSED, Dir::Left), 5);
        assert_eq!(move_selection_split(0, OPEN, CLOSED, Dir::Left), 0);
        assert_eq!(move_selection_split(15, OPEN, CLOSED, Dir::Right), 15);
    }

    #[test]
    fn split_up_down_inside_each_section() {
        // 上段: 1 行分。下の行が途中までなら末尾（5）へ寄せる
        assert_eq!(move_selection_split(1, OPEN, CLOSED, Dir::Down), 5);
        assert_eq!(move_selection_split(2, OPEN, CLOSED, Dir::Down), 5);
        assert_eq!(move_selection_split(0, OPEN, CLOSED, Dir::Down), 4);
        assert_eq!(move_selection_split(5, OPEN, CLOSED, Dir::Up), 1);
        // 下段: 8 列単位
        assert_eq!(move_selection_split(6, OPEN, CLOSED, Dir::Down), 14);
        assert_eq!(move_selection_split(13, OPEN, CLOSED, Dir::Down), 15);
        assert_eq!(move_selection_split(14, OPEN, CLOSED, Dir::Up), 6);
        assert_eq!(move_selection_split(15, OPEN, CLOSED, Dir::Up), 7);
    }

    #[test]
    fn split_down_from_open_last_row_maps_column_into_closed() {
        // 上段の最終行（4, 5）の列 c → 下段 1 行目の列 c×2
        assert_eq!(move_selection_split(4, OPEN, CLOSED, Dir::Down), 6);
        assert_eq!(move_selection_split(5, OPEN, CLOSED, Dir::Down), 8);
        // 上段が 1 行だけ（4 枚）なら 1 行目から下段へ
        assert_eq!(move_selection_split(3, 4, 10, Dir::Down), 4 + 6);
        // 下段 1 行目が足りなければその末尾へ（下段 3 枚: 4-6）
        assert_eq!(move_selection_split(3, 4, 3, Dir::Down), 6);
    }

    #[test]
    fn split_up_from_closed_first_row_maps_column_into_open() {
        // 下段 1 行目の列 c → 上段の最終行の列 c÷2（上段の最終行は 4-5）
        assert_eq!(move_selection_split(6, OPEN, CLOSED, Dir::Up), 4);
        assert_eq!(move_selection_split(7, OPEN, CLOSED, Dir::Up), 4);
        assert_eq!(move_selection_split(8, OPEN, CLOSED, Dir::Up), 5);
        // 上段の最終行が足りなければ上段の末尾へ
        assert_eq!(move_selection_split(13, OPEN, CLOSED, Dir::Up), 5);
        // 上段の最終行が埋まっている場合（上段 8 枚: 最終行 4-7）
        assert_eq!(move_selection_split(8 + 7, 8, 10, Dir::Up), 7);
        assert_eq!(move_selection_split(8 + 2, 8, 10, Dir::Up), 5);
    }

    #[test]
    fn split_edges_stay() {
        for i in 0..4 {
            assert_eq!(move_selection_split(i, OPEN, CLOSED, Dir::Up), i);
        }
        for i in 14..16 {
            assert_eq!(move_selection_split(i, OPEN, CLOSED, Dir::Down), i);
        }
    }

    #[test]
    fn split_with_one_empty_section() {
        // 下段が空: 上段だけの 4 列（従来と同じ）
        assert_eq!(move_selection_split(4, OPEN, 0, Dir::Down), 4);
        assert_eq!(move_selection_split(1, OPEN, 0, Dir::Down), 5);
        // 上段が空: 下段だけの 8 列。1 行目の ↑ は動かない
        assert_eq!(move_selection_split(0, 0, CLOSED, Dir::Down), 8);
        assert_eq!(move_selection_split(3, 0, CLOSED, Dir::Up), 3);
        assert_eq!(move_selection_split(7, 0, CLOSED, Dir::Right), 8);
        // 両方空: 0（パニックしない）
        for dir in [Dir::Left, Dir::Right, Dir::Up, Dir::Down] {
            assert_eq!(move_selection_split(0, 0, 0, dir), 0);
            assert_eq!(move_selection_split(9, 0, 0, dir), 0);
        }
        // 範囲外の current は末尾に丸める
        assert_eq!(move_selection_split(99, OPEN, CLOSED, Dir::Left), 14);
    }

    #[test]
    fn doc_style_is_chosen_by_extension() {
        assert_eq!(DocStyle::from_extension("md"), DocStyle::Markdown);
        assert_eq!(DocStyle::from_extension(".markdown"), DocStyle::Markdown);
        assert_eq!(DocStyle::from_extension("MD"), DocStyle::Markdown);
        assert_eq!(DocStyle::from_extension("txt"), DocStyle::Text);
        assert_eq!(DocStyle::from_extension(""), DocStyle::Text);
        assert_eq!(DocStyle::from_extension("rs"), DocStyle::Code);
        assert_eq!(DocStyle::from_extension("js"), DocStyle::Code);
    }

    fn sheet(title: &str, content: &str) -> SwitcherItem {
        SwitcherItem {
            kind: SwitcherItemKind::OpenSheet,
            id: "id".to_string(),
            title: title.to_string(),
            content: content.to_string(),
            tab_color: "#fff".to_string(),
            source: None,
        }
    }

    #[test]
    fn header_shows_first_non_empty_line() {
        assert_eq!(card_heading(&sheet("a.txt", "会議メモ\n2行目")), "会議メモ");
        // 先頭の空行はスキップする
        assert_eq!(card_heading(&sheet("a.txt", "\n\n  本題  \n次")), "本題");
    }

    #[test]
    fn header_strips_markdown_heading_marks() {
        assert_eq!(card_heading(&sheet("a.md", "# 見出し")), "見出し");
        assert_eq!(card_heading(&sheet("a.md", "### 小見出し\n本文")), "小見出し");
    }

    #[test]
    fn header_falls_back_to_file_name() {
        // 本文が空、または記号だけで中身が無い場合: ローカルファイルはファイル名、
        // それ以外は「---」（リモートのファイル名は出さない。docs/HIDE_REMOTE_FILE_NAMES_SPEC.md）
        let local = |title: &str, content: &str| {
            let mut s = sheet(title, content);
            s.source = Some(SheetSource::Local);
            s
        };
        assert_eq!(card_heading(&local("memo.txt", "")), "memo.txt");
        assert_eq!(card_heading(&local("memo.txt", "\n \n")), "memo.txt");
        assert_eq!(card_heading(&local("memo.md", "###")), "memo.md");
        assert_eq!(card_heading(&sheet("abc.md", "###")), "---");
    }

    #[test]
    fn extension_is_extracted_for_display() {
        assert_eq!(display_extension("memo.txt"), "TXT");
        assert_eq!(display_extension("readme.md"), "MD");
        assert_eq!(display_extension("archive.tar.gz"), "GZ");
        // 拡張子が無い / ドットのみのケース
        assert_eq!(display_extension("Makefile"), "");
        assert_eq!(display_extension("noext."), "");
        assert_eq!(display_extension(".hidden"), "");
    }

    // -----------------------------------------------------------------------
    // Alt+R の一覧の組み立て（docs/PROJECT_SHEET_ON_DEMAND_SPEC.md §4）
    // -----------------------------------------------------------------------

    fn term(id: &str, title: &str) -> (String, String) {
        (id.to_string(), title.to_string())
    }

    fn open(id: &str, guid: Option<&str>, title: &str, content: &str) -> OpenSheetInput {
        OpenSheetInput {
            id: id.to_string(),
            guid: guid.map(|g| g.to_string()),
            title: title.to_string(),
            content: content.to_string(),
            tab_color: "#123456".to_string(),
            is_local: false,
        }
    }

    fn guids(list: &[&str]) -> Vec<String> {
        list.iter().map(|g| g.to_string()).collect()
    }

    fn previews(list: &[(&str, &str)]) -> BTreeMap<String, String> {
        list.iter().map(|(g, p)| (g.to_string(), p.to_string())).collect()
    }

    fn exts(list: &[(&str, &str)]) -> BTreeMap<String, String> {
        list.iter().map(|(g, e)| (g.to_string(), e.to_string())).collect()
    }

    fn kinds(items: &[SwitcherItem]) -> Vec<SwitcherItemKind> {
        items.iter().map(|i| i.kind.clone()).collect()
    }

    fn ids(items: &[SwitcherItem]) -> Vec<&str> {
        items.iter().map(|i| i.id.as_str()).collect()
    }

    // 規則 1
    #[test]
    fn terminals_come_first_in_given_order() {
        let items = build_switcher_items(
            &[term("__TERM__2", "Terminal 1"), term("__TERM__5", "Terminal 2")],
            &guids(&["abc"]),
            &previews(&[]), &exts(&[]),
            &[open("s1", Some("abc"), "abc.md", "# body")],
        );
        assert_eq!(ids(&items), vec!["__TERM__2", "__TERM__5", "s1"]);
        assert_eq!(items[0].kind, SwitcherItemKind::Terminal);
        assert_eq!(items[0].title, "Terminal 1");
        assert_eq!(items[0].content, "");
        assert_eq!(items[1].kind, SwitcherItemKind::Terminal);
    }

    // 規則 2（オープン済み）
    #[test]
    fn open_project_sheet_uses_tab_id_and_full_content() {
        let items = build_switcher_items(
            &[],
            &guids(&["abc"]),
            &previews(&[("abc", "古いプレビュー")]), &exts(&[]),
            &[open("s1", Some("abc"), "abc.md", "# 最新の本文\n2行目")],
        );
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item.kind, SwitcherItemKind::OpenSheet);
        assert_eq!(item.id, "s1");
        assert_eq!(item.title, "abc.md");
        // 開いているシートはプレビューではなく本文をそのまま使う
        assert_eq!(item.content, "# 最新の本文\n2行目");
        assert_eq!(item.tab_color, "#123456");
    }

    // 規則 2（未オープン）
    #[test]
    fn closed_project_sheet_uses_guid_and_preview() {
        let items = build_switcher_items(
            &[],
            &guids(&["abc"]),
            &previews(&[("abc", "会議メモ\n2行目")]), &exts(&[]),
            &[],
        );
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item.kind, SwitcherItemKind::ClosedSheet);
        assert_eq!(item.id, "abc");
        assert_eq!(item.title, "abc");
        assert_eq!(item.content, "会議メモ\n2行目");
    }

    // 拡張子の記録（docs/PREVIEW_THUMBNAIL_RENDERING_SPEC.md §4.4）
    #[test]
    fn closed_sheet_title_carries_recorded_extension() {
        let items = build_switcher_items(
            &[],
            &guids(&["abc"]),
            &previews(&[("abc", "# 会議メモ")]),
            &exts(&[("abc", "md")]),
            &[],
        );
        assert_eq!(items[0].kind, SwitcherItemKind::ClosedSheet);
        // id は guid のまま（開く時に使う）。title だけ拡張子付きにする
        assert_eq!(items[0].id, "abc");
        assert_eq!(items[0].title, "abc.md");
        assert_eq!(display_extension(&items[0].title), "MD");
    }

    #[test]
    fn closed_sheet_without_extension_keeps_guid_title() {
        let items = build_switcher_items(
            &[],
            &guids(&["abc", "def"]),
            &previews(&[]),
            &exts(&[("def", "rs")]),
            &[],
        );
        assert_eq!(items[0].title, "abc");
        assert_eq!(display_extension(&items[0].title), "");
        assert_eq!(items[1].title, "def.rs");
    }

    // 規則 7
    #[test]
    fn closed_sheet_without_preview_has_empty_content() {
        let items = build_switcher_items(&[], &guids(&["abc"]), &previews(&[]), &exts(&[]), &[]);
        assert_eq!(items[0].kind, SwitcherItemKind::ClosedSheet);
        assert_eq!(items[0].content, "");
    }

    // 規則 2（順序）: オープン済みを先にまとめ、その中と未オープンの中はそれぞれ登録順
    #[test]
    fn open_sheets_come_first_then_closed_each_in_registration_order() {
        let items = build_switcher_items(
            &[],
            &guids(&["g1", "g2", "g3", "g4"]),
            &previews(&[("g2", "p2"), ("g4", "p4")]), &exts(&[]),
            // g3 → g1 の順で開いていても、オープン済みは登録順 g1 → g3
            &[open("s3", Some("g3"), "g3.txt", "c3"), open("s1", Some("g1"), "g1.txt", "c1")],
        );
        assert_eq!(ids(&items), vec!["s1", "s3", "g2", "g4"]);
        assert_eq!(
            kinds(&items),
            vec![
                SwitcherItemKind::OpenSheet,
                SwitcherItemKind::OpenSheet,
                SwitcherItemKind::ClosedSheet,
                SwitcherItemKind::ClosedSheet,
            ]
        );
    }

    // 規則 3
    #[test]
    fn guid_with_extension_matches_open_sheet() {
        // Sheet.guid に拡張子が残る経路（abc.md）と、guid が無く title だけの経路
        let items = build_switcher_items(
            &[],
            &guids(&["abc", "xyz"]),
            &previews(&[]), &exts(&[]),
            &[
                open("s1", Some("abc.md"), "abc.md", "c1"),
                open("s2", None, "xyz.txt", "c2"),
            ],
        );
        assert_eq!(ids(&items), vec!["s1", "s2"]);
        assert!(items.iter().all(|i| i.kind == SwitcherItemKind::OpenSheet));
    }

    // 規則 4
    #[test]
    fn duplicate_guid_registration_appears_once() {
        let items = build_switcher_items(
            &[],
            &guids(&["abc", "abc", "def", "abc"]),
            &previews(&[]), &exts(&[]),
            &[],
        );
        assert_eq!(ids(&items), vec!["abc", "def"]);
    }

    // 規則 5
    #[test]
    fn matched_open_sheet_is_not_repeated_at_the_end() {
        let items = build_switcher_items(
            &[],
            &guids(&["abc"]),
            &previews(&[]), &exts(&[]),
            &[open("s1", Some("abc"), "abc.md", "c1")],
        );
        // 所属シートとして 1 回出るだけで、末尾の非所属グループには出ない
        assert_eq!(ids(&items), vec!["s1"]);
    }

    // 規則 6（docs/SWITCHER_SPLIT_OPEN_CLOSED_SPEC.md §3）
    #[test]
    fn open_sheets_not_in_project_come_before_closed_sheets() {
        let items = build_switcher_items(
            &[term("__TERM__1", "Terminal 1")],
            &guids(&["abc", "closed"]),
            &previews(&[]), &exts(&[]),
            &[
                // 未保存の新規シート（guid 無し）
                open("new1", None, "Untitled.txt", ""),
                // ローカルファイルのシート
                open("local1", None, "notes.txt", "local"),
                // 所属シート
                open("s1", Some("abc"), "abc.md", "c1"),
            ],
        );
        // ターミナル → 開いている所属シート → 非所属（渡された順）→ 閉じている所属シート
        assert_eq!(ids(&items), vec!["__TERM__1", "s1", "new1", "local1", "closed"]);
        assert_eq!(items[2].kind, SwitcherItemKind::OpenSheet);
        assert_eq!(items[3].kind, SwitcherItemKind::OpenSheet);
        assert_eq!(items[3].title, "notes.txt");
        assert_eq!(items[4].kind, SwitcherItemKind::ClosedSheet);
    }

    #[test]
    fn open_count_counts_items_before_closed_sheets() {
        let items = build_switcher_items(
            &[term("__TERM__1", "Terminal 1")],
            &guids(&["abc", "c1", "c2"]),
            &previews(&[]), &exts(&[]),
            &[open("s1", Some("abc"), "abc.md", "c1"), open("new1", None, "Untitled.txt", "")],
        );
        assert_eq!(open_count(&items), 3);
        assert_eq!(open_count(&[]), 0);
        // 閉じているシートだけ
        let closed_only = build_switcher_items(&[], &guids(&["c1"]), &previews(&[]), &exts(&[]), &[]);
        assert_eq!(open_count(&closed_only), 0);
    }

    // 規則 8
    #[test]
    fn selection_maps_each_kind_to_an_action() {
        let items = build_switcher_items(
            &[term("__TERM__1", "Terminal 1")],
            &guids(&["abc", "closed"]),
            &previews(&[]), &exts(&[]),
            &[open("s1", Some("abc"), "abc.md", "c1")],
        );
        assert_eq!(items[0].selection(), SwitcherSelection::Tab("__TERM__1".to_string()));
        assert_eq!(items[1].selection(), SwitcherSelection::Tab("s1".to_string()));
        assert_eq!(items[2].selection(), SwitcherSelection::Load { guid: "closed".to_string() });
    }

    // -----------------------------------------------------------------------
    // バッジ表示（docs/SHEET_RELOAD_AND_SWITCHER_BADGE_SPEC.md §2-3）
    // -----------------------------------------------------------------------

    fn item(kind: SwitcherItemKind) -> SwitcherItem {
        SwitcherItem {
            kind,
            id: "x".to_string(),
            title: "x.txt".to_string(),
            content: String::new(),
            tab_color: String::new(),
            source: None,
        }
    }

    // 規則 1
    #[test]
    fn closed_sheet_has_no_badge() {
        let closed = item(SwitcherItemKind::ClosedSheet);
        assert_eq!(closed.badge(false), None);
        // 未オープンがアクティブになることは無いが、万一でもバッジは出さない
        assert_eq!(closed.badge(true), None);
    }

    // 規則 2
    #[test]
    fn active_open_sheet_shows_editing_badge() {
        assert_eq!(item(SwitcherItemKind::OpenSheet).badge(true), Some(SwitcherBadge::Editing));
    }

    // 規則 3
    #[test]
    fn inactive_open_sheet_shows_open_badge() {
        assert_eq!(item(SwitcherItemKind::OpenSheet).badge(false), Some(SwitcherBadge::Open));
    }

    // 規則 2, 3（ターミナルも同じ扱い）
    #[test]
    fn terminals_follow_the_same_badge_rule() {
        assert_eq!(item(SwitcherItemKind::Terminal).badge(true), Some(SwitcherBadge::Editing));
        assert_eq!(item(SwitcherItemKind::Terminal).badge(false), Some(SwitcherBadge::Open));
    }

    // ---- 閉じているローカルファイル（docs/PROJECT_LOCAL_FILES_SPEC.md §4.3）

    #[test]
    fn closed_local_files_go_last_and_open_from_their_path() {
        let base = build_switcher_items(
            &[term("__TERM__1", "Terminal 1")],
            &guids(&["abc", "closed"]),
            &previews(&[]), &exts(&[]),
            &[open("s1", Some("abc"), "abc.md", "c1")],
        );
        let items = with_closed_local_files(base, &["/Users/a/memo.md".to_string(), "C:\\w\\todo.txt".to_string()]);
        assert_eq!(
            kinds(&items),
            vec![
                SwitcherItemKind::Terminal,
                SwitcherItemKind::OpenSheet,
                SwitcherItemKind::ClosedSheet,
                SwitcherItemKind::ClosedLocalFile,
                SwitcherItemKind::ClosedLocalFile,
            ]
        );
        assert_eq!(items[3].title, "memo.md");
        assert_eq!(items[4].title, "todo.txt");
        assert_eq!(items[3].selection(), SwitcherSelection::LoadLocal { path: "/Users/a/memo.md".to_string() });
        // 閉じているものなので上段の件数に入らず、バッジも付かない
        assert_eq!(open_count(&items), 2);
        assert_eq!(items[3].badge(false), None);
        // 足すものが無ければそのまま
        let same = with_closed_local_files(items.clone(), &[]);
        assert_eq!(same, items);
    }

    // ---- 置き場所の印（docs/PROJECT_LOCAL_FILES_SPEC.md §4.5）

    #[test]
    fn sheet_source_is_local_remote_or_none() {
        assert_eq!(sheet_source(None, true), Some(SheetSource::Local));
        // ローカルの判定が優先（guid を持つことは無いが念のため）
        assert_eq!(sheet_source(Some("abc"), true), Some(SheetSource::Local));
        assert_eq!(sheet_source(Some("abc"), false), Some(SheetSource::Remote));
        // 未保存の新規シートは印を出さない
        assert_eq!(sheet_source(None, false), None);
    }

    #[test]
    fn sheet_source_labels_use_i18n_keys() {
        assert_eq!(SheetSource::Local.i18n_key(), "sheet_source_local");
        assert_eq!(SheetSource::Remote.i18n_key(), "sheet_source_remote");
    }

    #[test]
    fn every_sheet_item_carries_its_source() {
        let mut local_tab = open("l1", None, "memo.txt", "x");
        local_tab.is_local = true;
        let items = with_closed_local_files(
            build_switcher_items(
                &[term("__TERM__1", "Terminal 1")],
                &guids(&["abc", "closed"]),
                &previews(&[]), &exts(&[]),
                &[open("s1", Some("abc"), "abc.md", "c1"), local_tab, open("new1", None, "Untitled.txt", "")],
            ),
            &["/Users/a/old.md".to_string()],
        );
        let sources: Vec<Option<SheetSource>> = items.iter().map(|i| i.source).collect();
        assert_eq!(
            sources,
            vec![
                None,                        // ターミナル
                Some(SheetSource::Remote),   // 開いている所属シート
                None,                        // 未保存の新規シート（リモートの側。docs/SWITCHER_REMOTE_BEFORE_LOCAL_SPEC.md）
                Some(SheetSource::Local),    // 開いているローカルファイル（リモートの後）
                Some(SheetSource::Remote),   // 閉じている所属シート
                Some(SheetSource::Local),    // 閉じているローカルファイル
            ]
        );
    }

    // ---- リモートシートのファイル名を出さない（docs/HIDE_REMOTE_FILE_NAMES_SPEC.md）

    #[test]
    fn card_heading_uses_first_line_without_hash() {
        let mut s = sheet("abc.md", "\n## 見出し\n本文");
        s.source = Some(SheetSource::Remote);
        assert_eq!(card_heading(&s), "見出し");
    }

    #[test]
    fn empty_remote_sheet_heading_hides_file_name() {
        let mut closed = item(SwitcherItemKind::ClosedSheet);
        closed.title = "0f1e2d3c-aaaa-bbbb-cccc-1234567890ab.md".to_string();
        closed.source = Some(SheetSource::Remote);
        assert_eq!(card_heading(&closed), "---");
        // 印の無い未保存の新規シートも同じ
        let new_sheet = sheet("Untitled.txt", "");
        assert_eq!(card_heading(&new_sheet), "---");
    }

    #[test]
    fn empty_local_file_heading_is_its_file_name() {
        let mut local = item(SwitcherItemKind::ClosedLocalFile);
        local.title = "memo.md".to_string();
        local.source = Some(SheetSource::Local);
        assert_eq!(card_heading(&local), "memo.md");
    }

    // --- 上段はリモート → ローカルの順（docs/SWITCHER_REMOTE_BEFORE_LOCAL_SPEC.md）---

    #[test]
    fn local_sheets_come_after_remote_sheets() {
        let local = |id: &str, title: &str| {
            let mut s = open(id, None, title, "");
            s.is_local = true;
            s
        };
        // タブの並び: ローカル → 未登録のリモート → 未保存の新規 → 登録済みのリモート → ローカル
        let open_sheets = vec![
            local("l1", "a.txt"),
            open("r2", Some("g2"), "g2.md", ""),
            open("n1", None, "Untitled.txt", ""),
            open("r1", Some("g1"), "g1.md", ""),
            local("l2", "b.md"),
        ];
        let items = build_switcher_items(
            &[term("t1", "Terminal 1")],
            &guids(&["g1", "g3"]),
            &BTreeMap::new(),
            &BTreeMap::new(),
            &open_sheets,
        );
        let items = with_closed_local_files(items, &["/x/c.txt".to_string()]);
        let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
        // ターミナル → リモート（登録順 → 未登録・未保存はタブの順）→ ローカル（タブの順）
        // → 閉じているリモート → 閉じているローカル
        assert_eq!(ids, vec!["t1", "r1", "r2", "n1", "l1", "l2", "g3", "/x/c.txt"]);
        assert_eq!(open_count(&items), 6);
    }
}
