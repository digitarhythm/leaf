use yew::prelude::*;
use crate::components::button_bar::ButtonBar;
use crate::components::status_bar::StatusBar;
use crate::components::tab_bar::{TabBar, TabInfo, SheetListPanel, ReorderEvent};
use crate::components::project_sheet_switcher::{build_switcher_items, OpenSheetInput, SwitcherSelection};
use crate::components::sticky_notes::{NoteRect, StickyNoteBoard, StickyNoteEditor};
use crate::project::NoteUpdate;
use crate::components::dialog::{CustomDialog, DialogOption, ConfirmDialog, NameConflictDialog, LoadingOverlay};
use crate::components::file_open_dialog::FileOpenDialog;
use crate::components::settings_dialog::{SettingsDialog, EmptySaveBehavior};
use crate::components::shortcut_help::ShortcutHelp;
use crate::components::char_code_dialog::CharCodeDialog;
use crate::components::sheet_info_dialog::SheetInfoDialog;
use crate::components::empty_sheet_dialog::EmptySheetDialog;
use crate::components::tab_select_dialog::{TabSelectDialog, TabSelectItem};
use crate::components::search_bar::{SearchBar, SearchTarget};
use crate::js_interop::{init_editor, set_vim_mode, get_editor_content, load_editor_content, focus_editor, set_gutter_status, set_preview_active, generate_uuid, open_local_file, save_local_file, clear_local_handle};
use crate::auth_interop::request_access_token;
use crate::db_interop::{save_sheet, save_categories, JSCategory, JSSheet};
use crate::drive_interop::{upload_file, ensure_directory_structure, list_folders, download_file, list_files, get_file_metadata, delete_file, move_file, find_file_by_name};
use crate::i18n::{self, Language};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use gloo::events::EventListener;
use gloo::events::EventListenerOptions;
use gloo::timers::callback::Timeout;
use serde::{Deserialize, Serialize};
use wasm_bindgen::JsValue;
use std::rc::Rc;
use std::cell::RefCell;

#[derive(Clone, PartialEq)]
pub struct Sheet {
    pub id: String,
    pub guid: Option<String>,
    pub category: String,
    pub title: String,
    pub content: String,
    pub is_modified: bool,
    pub drive_id: Option<String>,
    pub temp_content: Option<String>,
    pub temp_timestamp: Option<u64>,
    pub last_sync_timestamp: Option<u64>,
    pub tab_color: String,
    pub total_size: u64,
    pub loaded_bytes: u64,
    pub needs_bom: bool,
    pub is_preview: bool,
    pub is_split: bool,              // メモリのみ（スプリットプレビュー状態）
    pub editor_state: Option<String>, // メモリのみ（カーソル/スクロール位置）
    pub preview_scroll_top: f64,     // メモリのみ（プレビュースクロール位置）
    pub created_at: Option<u64>,
    pub local_path: Option<String>,  // メモリのみ（ローカルファイルの絶対パス、Tauriのみ）
}

fn has_utf8_bom(bytes: &[u8]) -> bool {
    bytes.len() >= 3 && bytes[0] == 0xEF && bytes[1] == 0xBB && bytes[2] == 0xBF
}

pub const SUPPORTED_EXTENSIONS: &[(&str, &str)] = &[
    ("txt", "ext_txt"),
    ("md", "ext_md"),
    ("js", "ext_js"),
    ("ts", "ext_ts"),
    ("rs", "ext_rs"),
    ("c", "ext_c"),
    ("cpp", "ext_cpp"),
    ("h", "ext_h"),
    ("m", "ext_m"),
    ("cs", "ext_cs"),
    ("java", "ext_java"),
    ("php", "ext_php"),
    ("rb", "ext_rb"),
    ("pl", "ext_pl"),
    ("py", "ext_py"),
    ("sh", "ext_sh"),
    ("coffee", "ext_coffee"),
    ("toml", "ext_toml"),
    ("json", "ext_json"),
    ("xml", "ext_xml"),
    ("html", "ext_html"),
    ("css", "ext_css"),
    ("sql", "ext_sql"),
    ("yaml", "ext_yaml"),
];

impl Sheet {
    fn to_js(&self) -> JSSheet {
        JSSheet {
            id: self.id.clone(),
            guid: self.guid.clone(),
            category: self.category.clone(),
            title: self.title.clone(),
            content: self.content.clone(),
            is_modified: self.is_modified,
            drive_id: self.drive_id.clone(),
            temp_content: self.temp_content.clone(),
            temp_timestamp: self.temp_timestamp,
            last_sync_timestamp: self.last_sync_timestamp,
            tab_color: self.tab_color.clone(),
            total_size: self.total_size,
            loaded_bytes: self.loaded_bytes,
            needs_bom: self.needs_bom,
            is_preview: self.is_preview,
            created_at: self.created_at,
        }
    }
}

#[derive(Deserialize)]
struct Config {
    google_client_id: String,
}

#[derive(Clone, PartialEq)]
struct ConflictData {
    sheet_id: String,
    title: String,
    drive_id: String,
    local_content: String,
    drive_time: u64,
    time_str: String,
    is_missing_on_drive: bool,
}

#[derive(Clone, PartialEq)]
struct NameConflictData {
    sheet_id: String,
    filename: String,
    folder_id: String,
    existing_file_id: String,
}

const VIM_MODE_KEY: &str = "leaf_vim_mode";
const PREVIEW_FONT_SIZE_KEY: &str = "leaf_preview_font_size";
const FIRST_LAUNCH_KEY: &str = "leaf_first_launch_v1";
const ACTIVE_TAB_KEY: &str = "leaf_active_tab";
const EDITOR_THEME_KEY: &str = "leaf_editor_theme";
const EMPTY_SAVE_KEY: &str = "leaf_empty_save_behavior";
const WINDOW_OPACITY_KEY: &str = "leaf_window_opacity";
const WINDOW_BLUR_KEY: &str = "leaf_window_blur";
const TERMINAL_FONT_SIZE_KEY: &str = "leaf_terminal_font_size";
const GUEST_MODE_KEY: &str = "leaf_guest_mode";
const LOCAL_AUTO_SAVE_KEY: &str = "leaf_local_auto_save";
const SEARCH_CASE_KEY: &str = "leaf_search_match_case";
/// 付箋を左スワイプで削除した後、「削除しました。[戻す]」を出しておく時間（ms）
const STICKY_UNDO_MS: u32 = 5000;
/// 付箋専用の列の表示／非表示（Alt+Shift+K で切り替え）
const STICKY_BOARD_KEY: &str = "leaf_sticky_board_visible";
/// アクティブなプロジェクトの ID（起動時に復元する）
const ACTIVE_PROJECT_KEY: &str = "leaf_active_project";
/// 開いていたプロジェクトの ID 一覧（カンマ区切り）
const OPEN_PROJECTS_KEY: &str = "leaf_open_projects";
/// デスクトップ版でモバイルレイアウトへ切り替えるウィンドウ幅の上限（px）
const MOBILE_MAX_WIDTH: f64 = 700.0;

/// アカウント別のlocalStorageキーを返す
fn account_key(base_key: &str) -> String {
    let email = crate::auth_interop::get_user_email();
    if let Some(email) = email.as_string() {
        if !email.is_empty() {
            return format!("{}_{}", base_key, email);
        }
    }
    base_key.to_string()
}

/// アカウント別のlocalStorageから値を取得
fn get_account_storage(base_key: &str) -> Option<String> {
    web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item(&account_key(base_key)).ok().flatten())
}

/// アカウント別のlocalStorageに値を保存
fn set_account_storage(base_key: &str, value: &str) {
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = storage.set_item(&account_key(base_key), value);
    }
}

/// アカウント別のIndexedDB名を返す
fn account_db_name() -> String {
    let email = crate::auth_interop::get_user_email();
    if let Some(email) = email.as_string() {
        if !email.is_empty() {
            return format!("LeafDB_{}", email);
        }
    }
    "LeafDB".to_string()
}

fn generate_random_color() -> String {
    let h = (js_sys::Math::random() * 360.0) as u32;
    let s = 40 + (js_sys::Math::random() * 30.0) as u32;
    let l = 40 + (js_sys::Math::random() * 20.0) as u32;
    format!("hsl({}, {}%, {}%)", h, s, l)
}

#[derive(Properties, PartialEq)]
struct InlinePreviewProps {
    pub content: String,
    pub file_ext: String,
    pub font_size: i32,
    #[prop_or_default]
    pub initial_scroll_top: f64,
    #[prop_or_default]
    pub is_split: bool,
}

#[function_component(InlinePreview)]
fn inline_preview(props: &InlinePreviewProps) -> Html {
    use yew::AttrValue;
    let node_ref = use_node_ref();
    let scroll_ref = use_node_ref();
    let is_markdown = props.file_ext == "md" || props.file_ext == "markdown";
    let libs_ready = use_state(|| crate::js_interop::is_marked_loaded());
    let file_ext = props.file_ext.clone();
    let initial_scroll = props.initial_scroll_top;

    // Markdownライブラリの遅延ロード＋ポーリング
    {
        let libs_ready = libs_ready.clone();
        use_effect_with(file_ext, move |ext| {
            let is_md = ext == "md" || ext == "markdown";
            if !is_md {
                libs_ready.set(true);
                return Box::new(|| ()) as Box<dyn FnOnce()>;
            }
            if crate::js_interop::is_marked_loaded() {
                libs_ready.set(true);
                return Box::new(|| ()) as Box<dyn FnOnce()>;
            }
            crate::js_interop::preload_markdown_libs();
            let libs_ready = libs_ready.clone();
            let interval = gloo::timers::callback::Interval::new(100, move || {
                if crate::js_interop::is_marked_loaded() {
                    libs_ready.set(true);
                }
            });
            Box::new(move || drop(interval)) as Box<dyn FnOnce()>
        });
    }

    let loading = is_markdown && !*libs_ready;

    let rendered_html = if loading {
        "".to_string()
    } else if is_markdown {
        crate::js_interop::render_markdown(&props.content)
    } else {
        // Markdown以外のプレビュー: markdown-bodyと同じ見た目に揃えるため、code blockとして描画
        let code_html = crate::js_interop::highlight_code(&props.content, &props.file_ext);
        format!(r#"<pre><code class="hljs language-{}">{}</code></pre>"#, props.file_ext, code_html)
    };

    // Mermaid初期化
    {
        let node_ref = node_ref.clone();
        let is_md = is_markdown;
        let ready = *libs_ready;
        let content = props.content.clone();
        use_effect_with((content, ready), move |_| {
            if is_md && ready {
                if let Some(el) = node_ref.cast::<web_sys::Element>() {
                    crate::js_interop::init_mermaid(&el);
                }
            }
            || ()
        });
    }

    // スクロール位置復元
    {
        let scroll_ref = scroll_ref.clone();
        let ready = *libs_ready;
        use_effect_with((ready, initial_scroll), move |(ready, scroll)| {
            if *ready && *scroll > 0.0 {
                let s = *scroll;
                let sr = scroll_ref.clone();
                Timeout::new(50, move || {
                    if let Some(el) = sr.cast::<web_sys::Element>() {
                        el.set_scroll_top(s as i32);
                    }
                }).forget();
            }
            || ()
        });
    }

    let container_class = if props.is_split {
        "h-full w-full overflow-y-auto bg-[#fdf6e3]"
    } else {
        "absolute inset-0 overflow-y-auto bg-[#fdf6e3]"
    };
    // プレビュー内検索（assets/js/preview_search.js）が本文を特定するために id を付与する
    let container_id = if props.is_split { "split-preview-scroll" } else { "preview-scroll" };
    html! {
        <div ref={scroll_ref} id={container_id} class={container_class}>
            // ローディング表示
            <div class={classes!("absolute", "inset-0", "flex", "items-center", "justify-center", if loading { "" } else { "hidden" })}>
                <div class="flex flex-col items-center">
                    <div class="w-10 h-10 border-4 border-emerald-500 border-t-transparent rounded-full animate-spin mb-4"></div>
                    <p class="text-emerald-500/70 text-sm font-bold animate-pulse">{ "Loading..." }</p>
                </div>
            </div>
            // コンテンツ（Markdown以外のプレビューもmarkdown-bodyスタイルで統一）
            <div
                ref={node_ref}
                class={classes!("markdown-body", "max-w-none", "p-6", "sm:p-12", if loading { "hidden" } else { "" })}
                style={format!("font-size: {}pt;", props.font_size)}
            >
                { Html::from_html_unchecked(AttrValue::from(rendered_html)) }
            </div>
        </div>
    }
}

/// プレビュー表示状態を切り替える（フェードイン制御込み）。
/// シート／ローカルファイルを開いた直後に、そのシートの is_preview と画面状態を揃えるために使う。
fn apply_preview_visibility(
    is_preview_visible: &UseStateHandle<bool>,
    preview_overlay_opacity: &UseStateHandle<bool>,
    visible: bool,
) {
    is_preview_visible.set(visible);
    preview_overlay_opacity.set(false);
    if visible {
        // opacity-0 で表示してから opacity-100 へ（フェードイン）
        let op = preview_overlay_opacity.clone();
        Timeout::new(10, move || { op.set(true); }).forget();
    }
}

#[derive(Clone)]
struct TerminalSplitHandles {
    ts_state: UseStateHandle<bool>,
    ts_ref: Rc<RefCell<bool>>,
    tse_state: UseStateHandle<bool>,
    tse_ref: Rc<RefCell<bool>>,
    sps_state: UseStateHandle<Option<String>>,
    sps_ref: Rc<RefCell<Option<String>>>,
    skip_fade: Rc<RefCell<bool>>,
    map: Rc<RefCell<std::collections::HashMap<String, (bool, bool, Option<String>)>>>,
}

/// 対象シートに保存された表示モード（プレビュー／スプリット）を画面へ復元する。
/// `terminal_split_enabled` はターミナルスプリットとシートスプリットで共有されているため、
/// シートを表示する時は必ずそのシートの `is_split` に揃える必要がある。
/// 対象シートが見つからない場合は編集モード・非スプリットへフォールバックする。
fn restore_sheet_view_mode(
    tsh: &TerminalSplitHandles,
    sheets_ref: &Rc<RefCell<Vec<Sheet>>>,
    target_sheet_id: Option<&str>,
    is_preview_visible: &UseStateHandle<bool>,
    preview_overlay_opacity: &UseStateHandle<bool>,
) {
    let (want_preview, want_split) = target_sheet_id
        .and_then(|id| {
            sheets_ref
                .borrow()
                .iter()
                .find(|s| s.id == id)
                .map(|s| (s.is_preview, s.is_split))
        })
        .unwrap_or((false, false));
    // フェードなしで切り替える（タブ切り替えと同じ挙動）
    *tsh.skip_fade.borrow_mut() = true;
    tsh.ts_state.set(want_split);
    *tsh.ts_ref.borrow_mut() = want_split;
    // 既に同じ表示状態ならフェードをやり直さない（ちらつき防止）
    if **is_preview_visible != want_preview {
        apply_preview_visibility(is_preview_visible, preview_overlay_opacity, want_preview);
    }
}

/// ターミナルコンテキストを抜け、対象シート本来の表示モードを復元する。
/// ターミナルがアクティブでない場合は何もせず `false` を返す（通常のシート表示時の副作用を避ける）。
fn leave_terminal_for_sheet(
    tsh: &TerminalSplitHandles,
    atid: &UseStateHandle<Option<String>>,
    atref: &Rc<RefCell<Option<String>>>,
    sheets_ref: &Rc<RefCell<Vec<Sheet>>>,
    target_sheet_id: Option<&str>,
    is_preview_visible: &UseStateHandle<bool>,
    preview_overlay_opacity: &UseStateHandle<bool>,
) -> bool {
    let prev_tid = match (*atref.borrow()).clone() {
        Some(tid) => tid,
        None => return false,
    };
    // 離脱するターミナルのスプリット状態を保存（タブで戻った時に復元される）
    tsh.map.borrow_mut().insert(
        prev_tid,
        (
            *tsh.ts_ref.borrow(),
            *tsh.tse_ref.borrow(),
            (*tsh.sps_ref.borrow()).clone(),
        ),
    );
    atid.set(None);
    *atref.borrow_mut() = None;
    *tsh.tse_ref.borrow_mut() = false;
    tsh.tse_state.set(false);
    tsh.sps_state.set(None);
    *tsh.sps_ref.borrow_mut() = None;
    restore_sheet_view_mode(
        tsh,
        sheets_ref,
        target_sheet_id,
        is_preview_visible,
        preview_overlay_opacity,
    );
    true
}

fn close_tab_direct(
    close_id: String,
    rs: Rc<RefCell<Vec<Sheet>>>,
    s_state: UseStateHandle<Vec<Sheet>>,
    aid: UseStateHandle<Option<String>>,
    sp: UseStateHandle<bool>,
    ncid: UseStateHandle<Option<String>>,
    aid_ref: Option<Rc<RefCell<Option<String>>>>,
    tab_order: Vec<String>,
    atid_handle: Option<UseStateHandle<Option<String>>>,
    atref_handle: Option<Rc<RefCell<Option<String>>>>,
    tsh: Option<TerminalSplitHandles>,
    // 閉じた結果このプロジェクトのタブが無くなった時、
    // 新しく作るシートを所属させる先（プロジェクトID, 実行時の対応表）
    project_ctx: Option<(String, Rc<RefCell<std::collections::HashMap<String, String>>>)>,
) {
    let ts_map = tsh.as_ref().map(|h| h.map.clone());
    // 新規シートを作る時に所属を登録するためのクロージャ
    let register_project = |sheet_id: &str| {
        if let Some((pid, map)) = project_ctx.as_ref() {
            map.borrow_mut().insert(sheet_id.to_string(), pid.clone());
        }
    };
    sp.set(true);
    // 閉じるシートのUndo履歴をクリア
    crate::js_interop::clear_undo_state(&close_id);
    crate::js_interop::destroy_sheet_session(&close_id);
    let mut us = (*rs.borrow()).clone();
    let pos = us.iter().position(|s| s.id == close_id);
    if let Some(pos) = pos {
        let sheet_id = us[pos].id.clone();
        us.remove(pos);

        if us.is_empty() {
            // 最後のタブ → 新規シート自動作成
            let cat_id = (*ncid).clone().unwrap_or_default();
            let nid = js_sys::Date::now().to_string();
            let ns = Sheet {
                id: nid.clone(), guid: None, category: cat_id, title: "Untitled.txt".to_string(),
                content: "".to_string(), is_modified: false, drive_id: None, temp_content: None,
                temp_timestamp: None, last_sync_timestamp: None, tab_color: generate_random_color(),
                total_size: 0, loaded_bytes: 0, needs_bom: false, is_preview: false, is_split: false, editor_state: None, preview_scroll_top: 0.0,
                created_at: Some(js_sys::Date::now() as u64),
                local_path: None,

            };
            register_project(&nid);
            us.push(ns.clone());
            *rs.borrow_mut() = us.clone();
            s_state.set(us);
            aid.set(Some(nid.clone()));
            if let Some(ref r) = aid_ref { *r.borrow_mut() = Some(nid.clone()); }
            if let Some(ref h) = atid_handle { h.set(None); }
            if let Some(ref h) = atref_handle { *h.borrow_mut() = None; }
            crate::js_interop::activate_sheet_session(&nid, "", "Untitled.txt");
            set_gutter_status("unsaved");
            let sp_inner = sp.clone();
            Timeout::new(100, move || { sp_inner.set(false); focus_editor(); }).forget();
            spawn_local(async move {
                let js = ns.to_js();
                let ser = serde_wasm_bindgen::Serializer::json_compatible();
                if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; }
            });
        } else {
            // 現在ターミナルがアクティブかどうか
            let on_terminal = if let Some(ref h) = atref_handle {
                h.borrow().is_some()
            } else { false };
            // RefCellから最新のactive_idを取得（UseStateHandleはstaleの可能性がある）
            // ターミナルアクティブ時は sheet close でタブ切り替えを行わない（ターミナルのコンテキストを維持）
            let was_active = if on_terminal {
                false
            } else if let Some(ref r) = aid_ref {
                r.borrow().as_ref() == Some(&close_id)
            } else {
                aid.as_ref() == Some(&close_id)
            };
            *rs.borrow_mut() = us.clone();
            s_state.set(us.clone());

            // ターミナル上では aid を変更しない（変更すると use_effect_with(aid) が発火し
            // is_preview_visible が書き換わってスプリットビューに影響するため）。
            // aid が閉じたシートを指していても、ユーザーが次にシートに切り替える時に解決される。

            if was_active {
                // tab_orderから左隣を取得（ロックされたシートはスキップ）
                // ターミナルタブと非ロックのシートタブのみ採用
                let is_id_valid = |id: &str| -> bool {
                    if id.starts_with("__TERM__") { return true; }
                    if let Some(ref tsm) = ts_map {
                        !is_sheet_locked_by_terminal(id, &tsm.borrow())
                    } else { true }
                };
                let order_idx = tab_order.iter().position(|x| x == &close_id);
                // 左隣から順に有効なタブを探す、見つからなければ右隣から
                let mut next_id: Option<String> = None;
                if let Some(idx) = order_idx {
                    for i in (0..idx).rev() {
                        if let Some(candidate) = tab_order.get(i) {
                            if is_id_valid(candidate) {
                                next_id = Some(candidate.clone());
                                break;
                            }
                        }
                    }
                    if next_id.is_none() {
                        for i in (idx + 1)..tab_order.len() {
                            if let Some(candidate) = tab_order.get(i) {
                                if is_id_valid(candidate) {
                                    next_id = Some(candidate.clone());
                                    break;
                                }
                            }
                        }
                    }
                }
                // ここまでで見つからない場合、渡された tab_order は現在のプロジェクトに
                // 絞られているため「このプロジェクトにタブが残っていない」ことを意味する。
                // 他プロジェクトのシートを選んでしまわないよう、新しいシートを1枚用意する。
                if next_id.is_none() {
                    let cat_id = (*ncid).clone().unwrap_or_default();
                    let nid = js_sys::Date::now().to_string();
                    let ns = Sheet {
                        id: nid.clone(), guid: None, category: cat_id, title: "Untitled.txt".to_string(),
                        content: "".to_string(), is_modified: false, drive_id: None, temp_content: None,
                        temp_timestamp: None, last_sync_timestamp: None, tab_color: generate_random_color(),
                        total_size: 0, loaded_bytes: 0, needs_bom: false, is_preview: false, is_split: false,
                        editor_state: None, preview_scroll_top: 0.0,
                        created_at: Some(js_sys::Date::now() as u64), local_path: None,
                    };
                    register_project(&nid);
                    us.push(ns.clone());
                    next_id = Some(nid);
                    spawn_local(async move {
                        let js = ns.to_js();
                        let ser = serde_wasm_bindgen::Serializer::json_compatible();
                        if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; }
                    });
                }

                let focus_terminal_id: Option<String> = if let Some(ref next) = next_id {
                    if next.starts_with("__TERM__") {
                        // ターミナルをアクティブにし、スプリット状態を ts_map から復元
                        if let Some(ref h) = tsh {
                            let (t_split, t_edit, t_pane) = h.map.borrow().get(next.as_str()).cloned().unwrap_or((false, false, None));
                            *h.skip_fade.borrow_mut() = true;
                            h.ts_state.set(t_split);
                            *h.ts_ref.borrow_mut() = t_split;
                            h.tse_state.set(t_edit);
                            *h.tse_ref.borrow_mut() = t_edit;
                            h.sps_state.set(t_pane.clone());
                            *h.sps_ref.borrow_mut() = t_pane;
                        }
                        if let Some(ref h) = atid_handle { h.set(Some(next.clone())); }
                        if let Some(ref h) = atref_handle { *h.borrow_mut() = Some(next.clone()); }
                        // ターミナルへ移る場合でも、閉じたシートがアクティブだったなら
                        // 裏側のアクティブシートを有効なものへ移す。
                        // 削除済みの ID を残すと、ターミナルを抜けた時にそのシートが
                        // 表示され続け、閉じることもできなくなる。
                        if was_active {
                            let fallback = tab_order
                                .iter()
                                .find(|id| !id.starts_with("__TERM__") && us.iter().any(|s| &s.id == *id))
                                .cloned()
                                .or_else(|| us.first().map(|s| s.id.clone()));
                            if let Some(sheet_id) = fallback {
                                if let Some(sheet) = us.iter().find(|s| s.id == sheet_id) {
                                    crate::js_interop::activate_sheet_session(&sheet.id, &sheet.content, &sheet.title);
                                }
                                aid.set(Some(sheet_id.clone()));
                                if let Some(ref r) = aid_ref { *r.borrow_mut() = Some(sheet_id); }
                            }
                        }
                        Some(next.clone())
                    } else {
                        // シートをアクティブに: ターミナルスプリット関連の state をリセット
                        if let Some(ref h) = tsh {
                            *h.skip_fade.borrow_mut() = true;
                            let sheet_is_split = us.iter().find(|s| s.id == *next).map(|s| s.is_split).unwrap_or(false);
                            h.ts_state.set(sheet_is_split);
                            *h.ts_ref.borrow_mut() = sheet_is_split;
                            h.tse_state.set(false);
                            *h.tse_ref.borrow_mut() = false;
                            h.sps_state.set(None);
                            *h.sps_ref.borrow_mut() = None;
                        }
                        if let Some(ref h) = atid_handle { h.set(None); }
                        if let Some(ref h) = atref_handle { *h.borrow_mut() = None; }
                        if let Some(sheet) = us.iter().find(|s| s.id == *next) {
                            crate::js_interop::activate_sheet_session(next, &sheet.content, &sheet.title);
                            if sheet.drive_id.is_none() && sheet.guid.is_none() {
                                if sheet.category == "__LOCAL__" { set_gutter_status("local"); } else { set_gutter_status("unsaved"); }
                            } else if sheet.is_modified {
                                set_gutter_status("unsaved");
                            } else {
                                set_gutter_status("none");
                            }
                        }
                        aid.set(Some(next.clone()));
                        if let Some(ref r) = aid_ref { *r.borrow_mut() = Some(next.clone()); }
                        None
                    }
                } else {
                    None
                };

                let sp_inner = sp.clone();
                Timeout::new(100, move || {
                    sp_inner.set(false);
                    if let Some(ref tid) = focus_terminal_id {
                        crate::js_interop::terminal_focus(tid);
                    } else {
                        focus_editor();
                    }
                }).forget();
            } else {
                // 非アクティブタブを閉じた場合: アクティブタブは変更しない
                let sp_inner = sp.clone();
                Timeout::new(100, move || { sp_inner.set(false); focus_editor(); }).forget();
            }
        }

        // IndexedDBから削除
        spawn_local(async move {
            let _ = crate::db_interop::delete_sheet(&sheet_id).await;
        });
    }
}

// 指定シートが、いずれかのターミナルのスプリットペインに選択されているかを判定
// ts_mapのエントリから、split_enabled=true かつ pane_sheet_id が一致するものを探す
fn is_sheet_locked_by_terminal(
    sheet_id: &str,
    ts_map: &std::collections::HashMap<String, (bool, bool, Option<String>)>,
) -> bool {
    ts_map.values().any(|(split_enabled, _edit, pane)| {
        *split_enabled && pane.as_deref() == Some(sheet_id)
    })
}

/// 指定ミリ秒だけ待つ（gloo の future 機能を使わずに setTimeout を Promise 化する）
async fn sleep_ms(ms: i32) {
    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        if let Some(win) = web_sys::window() {
            let _ = win.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

/// プロジェクト設定を画面状態へ反映し、Drive へも保存する。
/// 画面は即時更新し、Drive への書き込みは非同期で行う（操作を待たせない）。
fn persist_project_store(
    handle: &UseStateHandle<crate::project::ProjectStore>,
    store: crate::project::ProjectStore,
    app_folder_id: String,
) {
    handle.set(store.clone());
    spawn_local(async move {
        let _ = crate::project_store::save(&app_folder_id, &store).await;
    });
}

/// Drive 上のファイル名（`{guid}.{拡張子}`）から guid を取り出す
fn guid_from_drive_name(name: &str) -> String {
    match name.rfind('.') {
        Some(pos) if pos > 0 => name[..pos].to_string(),
        _ => name.to_string(),
    }
}

/// ローカルファイルのシートかどうか。
/// デスクトップ版で開いてプロジェクトに追加したもの（実行時の対応表に載っているもの）は
/// そのプロジェクトにだけ出し、それ以外（Web 版など）はどのプロジェクトでも出す
/// （docs/PROJECT_LOCAL_FILES_SPEC.md）。
fn is_local_sheet(sheet: &Sheet) -> bool {
    sheet.category == "__LOCAL__" || sheet.local_path.is_some()
}

/// ローカルファイルのプロジェクト所属の変更（`queue_local_file_op` で積む）
#[derive(Debug, Clone)]
enum LocalFileOp {
    /// 開いた（追加、または「開いている」に戻す）
    Open { project_id: String, path: String },
    /// タブを閉じた（プロジェクトには残す）
    Close { project_id: String, path: String },
    /// プロジェクトから外す（Alt+P の「×」）
    Remove { project_id: String, path: String },
}

/// このマシンの ID を保存する localStorage のキー（アカウントによらずマシンで 1 つ）
const MACHINE_ID_KEY: &str = "leaf_machine_id";

/// このマシンの ID（docs/PROJECT_LOCAL_FILES_SPEC.md §2）。初めて使う時に作って保存する。
/// ローカルファイルをプロジェクトに入れるのはデスクトップ版だけなので、Web 版は None
fn machine_id() -> Option<String> {
    if !crate::js_interop::is_tauri() {
        return None;
    }
    let storage = web_sys::window()?.local_storage().ok().flatten()?;
    if let Ok(Some(id)) = storage.get_item(MACHINE_ID_KEY) {
        if !id.is_empty() {
            return Some(id);
        }
    }
    let id = generate_uuid();
    let _ = storage.set_item(MACHINE_ID_KEY, &id);
    Some(id)
}

/// プロジェクトから外した時に、そのプロジェクトで開いているタブを閉じる
/// （docs/CLOSE_TABS_ON_PROJECT_REMOVE_SPEC.md）。閉じ方はタブの「×」と同じ
/// （未保存の変更があれば確認を出す）。`store` は外した後のもの
#[allow(clippy::too_many_arguments)]
fn close_tabs_removed_from_project(
    store: &crate::project::ProjectStore,
    project_id: &str,
    active_project_id: &str,
    target: crate::tabs::RemoveTarget,
    sheets: &[Sheet],
    sheet_map: &Rc<RefCell<std::collections::HashMap<String, String>>>,
    on_close: &Callback<String>,
) {
    let holds = |p: &crate::project::Project, guid: &str| p.sheets.iter().any(|g| g == guid);
    let (held_by_other_project, held_by_active) = match &target {
        crate::tabs::RemoveTarget::Sheet(guid) => (
            store.projects.iter().any(|p| p.id != project_id && holds(p, guid)),
            project_id != active_project_id
                && store.find(active_project_id).map(|p| holds(p, guid)).unwrap_or(false),
        ),
        crate::tabs::RemoveTarget::LocalFile(_) => (false, false),
    };
    // 今のプロジェクト以外のタブを閉じると、閉じる処理が今のプロジェクトからもシートを外してしまうため、
    // 今のプロジェクトにも入っているシートは閉じない
    if held_by_active {
        return;
    }
    let tabs: Vec<crate::tabs::ProjectTab> = {
        let map = sheet_map.borrow();
        sheets
            .iter()
            .map(|s| crate::tabs::ProjectTab {
                id: s.id.clone(),
                project_id: map.get(&s.id).cloned(),
                keys: if is_local_sheet(s) { Vec::new() } else { sheet_project_keys_of(s) },
                local_path: s.local_path.clone(),
            })
            .collect()
    };
    for id in crate::tabs::tabs_to_close_on_remove(&tabs, project_id, &target, held_by_other_project) {
        on_close.emit(id);
    }
}

/// 開いているローカルタブ（`tabs::find_local_tab` の入力）
fn local_tabs_of(sheets: &[Sheet]) -> Vec<crate::tabs::LocalTab> {
    sheets
        .iter()
        .filter(|s| is_local_sheet(s))
        .map(|s| crate::tabs::LocalTab { id: s.id.clone(), title: s.title.clone(), path: s.local_path.clone() })
        .collect()
}

/// パスのローカルファイルをタブにして、プロジェクトの対応表に載せる（表示の切り替えはしない）。
/// 同じファイルのタブが既にあればそれを使う（パスを失っていれば付け直す）。
/// 開いた（または見つけた）タブの ID を返し、ファイルが無い・読めなければ None
/// （docs/PROJECT_LOCAL_FILES_SPEC.md §3）
async fn open_local_file_tab(
    path: &str,
    project_id: &str,
    rs: &Rc<RefCell<Vec<Sheet>>>,
    s_state: &UseStateHandle<Vec<Sheet>>,
    sheet_map: &Rc<RefCell<std::collections::HashMap<String, String>>>,
) -> Option<String> {
    let existing = crate::tabs::find_local_tab(&local_tabs_of(&rs.borrow()), path);
    if let Some(id) = existing {
        let mut us = (*rs.borrow()).clone();
        if let Some(s) = us.iter_mut().find(|s| s.id == id) {
            if s.local_path.is_none() {
                s.local_path = Some(path.to_string());
                *rs.borrow_mut() = us.clone();
                s_state.set(us);
            }
        }
        sheet_map.borrow_mut().insert(id.clone(), project_id.to_string());
        return Some(id);
    }
    let result = crate::js_interop::read_local_file_at(path).await;
    if result.is_null() || result.is_undefined() {
        return None;
    }
    let content = js_sys::Reflect::get(&result, &JsValue::from_str("content")).ok().and_then(|v| v.as_string())?;
    let has_bom = js_sys::Reflect::get(&result, &JsValue::from_str("has_bom")).ok().and_then(|v| v.as_bool()).unwrap_or(false);
    // 同時に開いた他のタブと ID が重ならないよう、時刻と UUID で作る
    let nid = format!("{}-{}", js_sys::Date::now() as u64, generate_uuid());
    let title = crate::tabs::file_name_of(path).to_string();
    let title_lc = title.to_lowercase();
    let is_md = title_lc.ends_with(".md") || title_lc.ends_with(".markdown");
    let ns = Sheet {
        id: nid.clone(), guid: None, category: "__LOCAL__".to_string(), title, content: content.clone(),
        is_modified: false, drive_id: None, temp_content: None, temp_timestamp: None, last_sync_timestamp: None,
        tab_color: generate_random_color(), total_size: content.len() as u64, loaded_bytes: content.len() as u64,
        needs_bom: has_bom, is_preview: is_md, is_split: false, editor_state: None, preview_scroll_top: 0.0,
        created_at: Some(js_sys::Date::now() as u64), local_path: Some(path.to_string()),
    };
    sheet_map.borrow_mut().insert(nid.clone(), project_id.to_string());
    let mut us = (*rs.borrow()).clone();
    us.push(ns.clone());
    *rs.borrow_mut() = us.clone();
    s_state.set(us);
    let js = ns.to_js();
    let ser = serde_wasm_bindgen::Serializer::json_compatible();
    if let Ok(v) = js.serialize(&ser) {
        let _ = save_sheet(v).await;
    }
    Some(nid)
}

/// プロジェクトを切り替えた後、そのプロジェクトにターミナルがあればアクティブにする
/// （docs/PROJECT_SWITCH_ACTIVATE_TERMINAL_SPEC.md）。前回そのプロジェクトで使っていたもの、
/// 無ければタブの並びで先頭のもの。
///
/// `activate_project_sheet` の直後に同じ処理の中で呼ぶ。シートの表示（裏で選ぶシートの準備）と
/// ターミナルの表示が同じ描画にまとまるので、シートが一瞬見えることはない。
/// 表示はターミナルのタブを選んだ時と同じ処理（`on_show_terminal_cb`）で行う
fn activate_project_terminal(
    project_id: &str,
    tab_order: &Rc<RefCell<Vec<String>>>,
    terminal_ids: &Rc<RefCell<Vec<String>>>,
    terminal_map: &Rc<RefCell<std::collections::HashMap<String, String>>>,
    last_terminal: &Rc<RefCell<std::collections::HashMap<String, String>>>,
    show_terminal: &Callback<String>,
) {
    // タブの並び順（無ければ作った順）
    let mut order: Vec<String> = tab_order
        .borrow()
        .iter()
        .filter(|id| crate::tabs::is_terminal_tab(id))
        .cloned()
        .collect();
    for id in terminal_ids.borrow().iter() {
        if !order.contains(id) {
            order.push(id.clone());
        }
    }
    let last = last_terminal.borrow().get(project_id).cloned();
    let target = crate::tabs::terminal_to_activate(&order, &terminal_map.borrow(), project_id, last.as_deref());
    if let Some(tid) = target {
        show_terminal.emit(tid.clone());
        // activate_project_sheet がエディタへ移したフォーカスをターミナルへ戻す
        // （ターミナルの表示が描画されてから）
        Timeout::new(100, move || crate::js_interop::terminal_focus(&tid)).forget();
    }
}

/// 指定プロジェクトのシートを表示する。
///
/// 前回見ていたシート → そのプロジェクトの先頭シート、の順に探し、
/// 1 枚も無ければ新しいシートを作ってそのプロジェクトに所属させる。
/// （前のプロジェクトのシートが表示されたままにならないようにするため）
#[allow(clippy::too_many_arguments)]
fn activate_project_sheet(
    project: &crate::project::Project,
    rs: &Rc<RefCell<Vec<Sheet>>>,
    s_state: &UseStateHandle<Vec<Sheet>>,
    aid: &UseStateHandle<Option<String>>,
    aid_ref: &Rc<RefCell<Option<String>>>,
    atid: &UseStateHandle<Option<String>>,
    atref: &Rc<RefCell<Option<String>>>,
    sheet_map: &Rc<RefCell<std::collections::HashMap<String, String>>>,
    last_sheet: &Rc<RefCell<std::collections::HashMap<String, String>>>,
) {
    let sheets_now = (*rs.borrow()).clone();
    let belongs = |sheet: &Sheet| match sheet_map.borrow().get(&sheet.id) {
        // 実行時の対応表を優先し、無ければ設定ファイルの所属を見る
        Some(pid) => pid == &project.id,
        None => sheet_project_keys_of(sheet)
            .iter()
            .any(|k| project.sheets.iter().any(|g| g == k)),
    };
    let remembered = last_sheet.borrow().get(&project.id).cloned();
    let target = remembered
        .and_then(|id| sheets_now.iter().find(|s| s.id == id).filter(|s| belongs(s)).cloned())
        .or_else(|| sheets_now.iter().find(|s| belongs(s)).cloned())
        // プロジェクトのシートが無くても、常に表示されるローカルシートがあればそれを使う
        .or_else(|| sheets_now.iter().find(|s| is_local_sheet(s)).cloned());

    atid.set(None);
    *atref.borrow_mut() = None;

    match target {
        Some(sheet) => {
            crate::js_interop::activate_sheet_session(&sheet.id, &sheet.content, &sheet.title);
            aid.set(Some(sheet.id.clone()));
            *aid_ref.borrow_mut() = Some(sheet.id);
            set_gutter_status("none");
            focus_editor();
        }
        None => {
            let nid = js_sys::Date::now().to_string();
            let ns = Sheet {
                id: nid.clone(), guid: None, category: String::new(),
                title: "Untitled.txt".to_string(), content: String::new(),
                is_modified: false, drive_id: None, temp_content: None,
                temp_timestamp: None, last_sync_timestamp: None,
                tab_color: generate_random_color(), total_size: 0, loaded_bytes: 0,
                needs_bom: false, is_preview: false, is_split: false,
                editor_state: None, preview_scroll_top: 0.0,
                created_at: Some(js_sys::Date::now() as u64), local_path: None,
            };
            // 未保存シートは guid が無く設定ファイルに書けないため、実行時の対応表で覚える
            sheet_map.borrow_mut().insert(nid.clone(), project.id.clone());
            let mut us = (*rs.borrow()).clone();
            us.push(ns.clone());
            *rs.borrow_mut() = us.clone();
            s_state.set(us);
            crate::js_interop::activate_sheet_session(&nid, "", &ns.title);
            aid.set(Some(nid.clone()));
            *aid_ref.borrow_mut() = Some(nid);
            set_gutter_status("unsaved");
            focus_editor();
            spawn_local(async move {
                let js = ns.to_js();
                let ser = serde_wasm_bindgen::Serializer::json_compatible();
                if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; }
            });
        }
    }
}

/// タブの並び順を、現在のプロジェクトに属するものだけに絞り込む。
///
/// タブを閉じた後に選ぶ「隣のタブ」が別プロジェクトのシートにならないようにする。
/// 所属は「実行時の対応表」→「設定ファイルの guid」の順に見る。
fn project_scoped_order(
    order: &[String],
    sheets: &[Sheet],
    project_id: &str,
    sheet_map: &std::collections::HashMap<String, String>,
    terminal_map: &std::collections::HashMap<String, String>,
    store: &crate::project::ProjectStore,
) -> Vec<String> {
    order
        .iter()
        .filter(|id| {
            if crate::tabs::is_terminal_tab(id) {
                return terminal_map.get(*id).map(|p| p == project_id).unwrap_or(false);
            }
            // プロジェクトに追加していないローカルシート（Web 版など）は常に表示されるので対象に含める。
            // 追加したもの（対応表に載っているもの）は下の対応表で判定する
            if sheets.iter().find(|s| &s.id == *id).map(is_local_sheet).unwrap_or(false) && !sheet_map.contains_key(*id) {
                return true;
            }
            match sheet_map.get(*id) {
                Some(pid) => pid == project_id,
                None => match sheets.iter().find(|s| &s.id == *id) {
                    Some(sheet) => sheet_project_keys_of(sheet)
                        .iter()
                        .any(|k| store.contains_sheet(project_id, k)),
                    None => false,
                },
            }
        })
        .cloned()
        .collect()
}

/// 開いたシートを現在のプロジェクトへ所属させ、Drive の設定ファイルへ保存する。
/// 既に所属している場合は何もしない。
fn attach_sheet_to_project(
    handle: &UseStateHandle<crate::project::ProjectStore>,
    project_id: &str,
    sheet_guid: &str,
    content: &str,
    name: &str,
    app_folder_id: Option<String>,
) {
    let app_folder = match app_folder_id {
        Some(f) => f,
        None => return,
    };
    if sheet_guid.is_empty() {
        return;
    }
    // UseStateHandle の参照なので二重に deref して中身を取り出す
    let mut next = (**handle).clone();
    let now = js_sys::Date::now() as u64;
    let mut changed = false;
    if !next.contains_sheet(project_id, sheet_guid) {
        if next.toggle_sheet(project_id, sheet_guid, now) == Some(true) {
            changed = true;
        }
    }
    // 開いた（または初回保存した）シートは、そのプロジェクトで「開いている」状態として保持する
    if next.set_sheet_open(project_id, sheet_guid, true, now) == Some(true) {
        changed = true;
    }
    if next.set_sheet_preview(sheet_guid, content) {
        changed = true;
    }
    if next.set_sheet_extension(sheet_guid, name) {
        changed = true;
    }
    if changed {
        persist_project_store(handle, next, app_folder);
    }
}

/// 開いているプロジェクトの状態を localStorage へ保存する（アカウント単位）
fn persist_workspace(ws: &crate::workspace::Workspace) {
    set_account_storage(OPEN_PROJECTS_KEY, &ws.open_ids().join(","));
    set_account_storage(ACTIVE_PROJECT_KEY, ws.active());
}

/// [`Sheet`] からプロジェクト guid の候補を取り出す
fn sheet_project_keys_of(sheet: &Sheet) -> Vec<String> {
    crate::tabs::sheet_project_keys(sheet.guid.as_deref(), &sheet.title)
}

/// カテゴリー配下の全ファイルを走査して guid → (drive_id, ファイル名, カテゴリーID) を作る。
/// プロジェクトはシートを guid で保持しているため、開く際にこの対応表が必要になる。
/// Drive への同時リクエスト数の上限。
/// 全部まとめて投げるとレート制限に触れるため、この本数ずつ並列で取得する。
const DRIVE_FETCH_CONCURRENCY: usize = 5;

async fn collect_drive_sheets_by_guid(
    categories: &[crate::db_interop::JSCategory],
) -> std::collections::HashMap<String, (String, String, String)> {
    let mut map = std::collections::HashMap::new();
    // カテゴリごとの一覧取得は互いに独立なので、逐次ではなく並列で投げる
    // （カテゴリ数ぶんの往復を直列に待つと起動時の復元が目に見えて遅くなる）
    for chunk in categories.chunks(DRIVE_FETCH_CONCURRENCY) {
        let listed_all = futures::future::join_all(chunk.iter().map(|cat| {
            let cat_id = cat.id.clone();
            async move { list_files(&cat_id, None).await.ok().map(|v| (cat_id, v)) }
        }))
        .await;
        for (cat_id, listed) in listed_all.into_iter().flatten() {
            let files = match js_sys::Reflect::get(&listed, &JsValue::from_str("files")) {
                Ok(f) => js_sys::Array::from(&f),
                Err(_) => continue,
            };
            for file in files.iter() {
                let id = js_sys::Reflect::get(&file, &JsValue::from_str("id")).ok().and_then(|v| v.as_string());
                let name = js_sys::Reflect::get(&file, &JsValue::from_str("name")).ok().and_then(|v| v.as_string());
                if let (Some(id), Some(name)) = (id, name) {
                    map.insert(guid_from_drive_name(&name), (id, name, cat_id.clone()));
                }
            }
        }
    }
    map
}

/// Drive 上の 1 ファイルを読み込んで [`Sheet`] を作る。取得できなければ None。
async fn load_sheet_from_drive(drive_id: &str, title: &str, cat_id: &str) -> Option<Sheet> {
    let cv = download_file(drive_id, None, None).await.ok()?;
    let bytes = js_sys::Uint8Array::new(&cv).to_vec();
    let has_bom = has_utf8_bom(&bytes);
    let content = String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').to_string();
    let content_len = content.len() as u64;
    let sync_ts = get_file_metadata(drive_id).await.ok().and_then(|m| extract_modified_time(&m));
    let title_lc = title.to_lowercase();
    let is_md_default_preview = title_lc.ends_with(".md") || title_lc.ends_with(".markdown");
    Some(Sheet {
        id: format!("{}-{}", js_sys::Date::now(), drive_id),
        guid: Some(guid_from_drive_name(title)),
        category: cat_id.to_string(),
        title: title.to_string(),
        content,
        is_modified: false,
        drive_id: Some(drive_id.to_string()),
        temp_content: None,
        temp_timestamp: None,
        last_sync_timestamp: sync_ts,
        tab_color: generate_random_color(),
        total_size: content_len,
        loaded_bytes: content_len,
        needs_bom: has_bom,
        is_preview: is_md_default_preview,
        is_split: false,
        editor_state: None,
        preview_scroll_top: 0.0,
        created_at: None,
        local_path: None,
    })
}

/// Drive API のレスポンスから modifiedTime を取り出してミリ秒に変換する
fn extract_modified_time(value: &JsValue) -> Option<u64> {
    js_sys::Reflect::get(value, &JsValue::from_str("modifiedTime")).ok()
        .and_then(|v| v.as_string())
        .map(|ts| crate::drive_interop::parse_date(&ts) as u64)
}

/// Drive のメタデータからファイルサイズ（バイト数）を取り出す。Drive は文字列で返す
fn extract_drive_size(value: &JsValue) -> Option<u64> {
    js_sys::Reflect::get(value, &JsValue::from_str("size")).ok().and_then(|v| {
        v.as_string().and_then(|s| s.parse::<u64>().ok()).or_else(|| v.as_f64().map(|f| f as u64))
    })
}

/// シートの last_sync_timestamp を更新して IndexedDB にも保存する
async fn update_sync_timestamp(
    rs: &Rc<RefCell<Vec<Sheet>>>,
    s_state: &UseStateHandle<Vec<Sheet>>,
    sheet_id: &str,
    new_ts: u64,
) {
    let mut us = (*rs.borrow()).clone();
    let mut updated: Option<Sheet> = None;
    if let Some(s) = us.iter_mut().find(|x| x.id == sheet_id) {
        s.last_sync_timestamp = Some(new_ts);
        updated = Some(s.clone());
    }
    if let Some(s) = updated {
        let ser = serde_wasm_bindgen::Serializer::json_compatible();
        if let Ok(v) = s.to_js().serialize(&ser) { let _ = save_sheet(v).await; }
        *rs.borrow_mut() = us.clone();
        s_state.set(us);
    }
}

/// カテゴリー統合（dedupe）で移動したファイルの modifiedTime をシートへ反映する。
/// 反映しないと「移動によるメタデータ更新」を他デバイスの更新と誤検知して競合ダイアログが出る。
async fn apply_moved_file_stamps(rs: &Rc<RefCell<Vec<Sheet>>>, s_state: &UseStateHandle<Vec<Sheet>>) {
    let stamps = crate::drive_interop::take_moved_file_stamps();
    if stamps.is_undefined() || stamps.is_null() { return; }
    let arr = js_sys::Array::from(&stamps);
    if arr.length() == 0 { return; }
    let mut us = (*rs.borrow()).clone();
    let mut updated: Vec<Sheet> = Vec::new();
    for i in 0..arr.length() {
        let item = arr.get(i);
        let fid = js_sys::Reflect::get(&item, &JsValue::from_str("id")).ok().and_then(|v| v.as_string());
        let ts = extract_modified_time(&item);
        if let (Some(fid), Some(ts)) = (fid, ts) {
            if let Some(s) = us.iter_mut().find(|x| x.drive_id.as_deref() == Some(fid.as_str())) {
                s.last_sync_timestamp = Some(ts);
                updated.push(s.clone());
            }
        }
    }
    if updated.is_empty() { return; }
    gloo::console::log!(format!("[Leaf-SYSTEM] dedupe move: {} 件のシートの同期時刻を更新しました", updated.len()));
    for s in updated {
        let ser = serde_wasm_bindgen::Serializer::json_compatible();
        if let Ok(v) = s.to_js().serialize(&ser) { let _ = save_sheet(v).await; }
    }
    *rs.borrow_mut() = us.clone();
    s_state.set(us);
}

/// ローカルファイルから読み直した本文でシートを置き換える
fn apply_reloaded_local(
    s_ref: &Rc<RefCell<Vec<Sheet>>>,
    s_state: &UseStateHandle<Vec<Sheet>>,
    sheet_id: &str,
    content: String,
) {
    let len = content.len() as u64;
    let mut us = (*s_ref.borrow()).clone();
    if let Some(s) = us.iter_mut().find(|x| x.id == sheet_id) {
        s.content = content.clone();
        s.temp_content = None;
        s.temp_timestamp = None;
        s.is_modified = false;
        s.loaded_bytes = len;
        s.total_size = len;
        let ser = serde_wasm_bindgen::Serializer::json_compatible();
        if let Ok(v) = s.to_js().serialize(&ser) {
            spawn_local(async move { let _ = save_sheet(v).await; });
        }
    }
    *s_ref.borrow_mut() = us.clone();
    s_state.set(us);
    crate::js_interop::update_sheet_content_external(sheet_id, &content);
    set_gutter_status("local");
}

/// Alt+Shift+R: アクティブなローカルファイルのシートを読み直す。
/// デスクトップ版はパスから、Web 版は保持しているファイルハンドルから読む。
/// 本文が同じなら何もしない。違っていて未保存の編集が無ければ置き換え、あれば確認ダイアログ。
async fn reload_local_sheet(
    sheet_id: String,
    path: Option<String>,
    s_ref: Rc<RefCell<Vec<Sheet>>>,
    s_state: UseStateHandle<Vec<Sheet>>,
    pending: UseStateHandle<Option<(String, String, String)>>,
) {
    use crate::sheet_reload::{decide_reload, ReloadDecision};
    let sheet = match (*s_ref.borrow()).iter().find(|s| s.id == sheet_id).cloned() {
        Some(s) => s,
        None => return,
    };
    let local = get_editor_content().as_string().unwrap_or_else(|| sheet.content.clone());
    let has_local_edit = sheet.is_modified || local != sheet.content;
    let fetched = match crate::js_interop::reload_local_file(path.as_deref().unwrap_or("")).await.as_string() {
        Some(c) => c,
        None => {
            gloo::console::warn!("[Leaf-SYSTEM] Local reload: could not read the file.");
            return;
        }
    };
    let decision = decide_reload(&local, &fetched, has_local_edit);
    gloo::console::log!(format!("[Leaf-SYSTEM] Local reload: decision={:?}, has_local_edit={}", decision, has_local_edit));
    match decision {
        ReloadDecision::NoChange => {}
        ReloadDecision::Replace => apply_reloaded_local(&s_ref, &s_state, &sheet_id, fetched),
        ReloadDecision::Conflict => pending.set(Some((sheet_id, sheet.title.clone(), fetched))),
    }
}

/// Alt+Shift+R: アクティブなシートを Drive から読み直す。
///
/// バックグラウンドの同期チェック（`trigger_conflict_check`）は更新時刻とファイルサイズで
/// 推測するため、サイズが変わらない編集を「名前変更などのメタデータ変更」とみなして
/// 取りこぼす。手動の時は Drive の本文を実際に取得し、今の本文と比べて決める。
async fn reload_sheet_from_drive(
    sheet_id: String,
    s_ref: Rc<RefCell<Vec<Sheet>>>,
    s_state: UseStateHandle<Vec<Sheet>>,
    ild: UseStateHandle<bool>,
    ifo: UseStateHandle<bool>,
    lmk: UseStateHandle<&'static str>,
    conflict_queue: UseStateHandle<Vec<ConflictData>>,
) {
    use crate::sheet_reload::{decide_reload, ReloadDecision};
    let sheet = match (*s_ref.borrow()).iter().find(|s| s.id == sheet_id).cloned() {
        Some(s) => s,
        None => return,
    };
    let drive_id = match sheet.drive_id.clone() {
        Some(d) => d,
        None => return,
    };
    // エディタの内容が最新（シートの content は保存時にしか更新されないことがある）
    let local = get_editor_content().as_string().unwrap_or_else(|| sheet.content.clone());
    let has_local_edit = sheet.is_modified || sheet.temp_timestamp.is_some() || local != sheet.content;

    lmk.set("synchronizing");
    ild.set(true);
    ifo.set(false);
    let finish = {
        let ild = ild.clone();
        let ifo = ifo.clone();
        move || {
            ifo.set(true);
            let ifo_final = ifo.clone();
            Timeout::new(300, move || { ild.set(false); ifo_final.set(false); }).forget();
        }
    };

    let time_str = match get_file_metadata(&drive_id).await {
        Ok(meta) => js_sys::Reflect::get(&meta, &JsValue::from_str("modifiedTime"))
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default(),
        Err(_) => {
            gloo::console::warn!("[Leaf-SYSTEM] Reload: failed to get metadata.");
            finish();
            return;
        }
    };
    let drive_time = crate::drive_interop::parse_date(&time_str) as u64;
    let bytes = match download_file(&drive_id, None, None).await {
        Ok(cv) => js_sys::Uint8Array::new(&cv).to_vec(),
        Err(_) => {
            gloo::console::warn!("[Leaf-SYSTEM] Reload: failed to download.");
            finish();
            return;
        }
    };
    let drive_content = String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').to_string();
    let decision = decide_reload(&local, &drive_content, has_local_edit);
    gloo::console::log!(format!("[Leaf-SYSTEM] Reload: decision={:?}, has_local_edit={}", decision, has_local_edit));

    match decision {
        ReloadDecision::NoChange => {
            update_sync_timestamp(&s_ref, &s_state, &sheet_id, drive_time).await;
        }
        ReloadDecision::Replace => {
            let content_len = drive_content.len() as u64;
            let mut us = (*s_ref.borrow()).clone();
            if let Some(s) = us.iter_mut().find(|x| x.id == sheet_id) {
                s.content = drive_content.clone();
                s.temp_content = None;
                s.temp_timestamp = None;
                s.last_sync_timestamp = Some(drive_time);
                s.is_modified = false;
                s.loaded_bytes = content_len;
                s.total_size = content_len;
                let ser = serde_wasm_bindgen::Serializer::json_compatible();
                if let Ok(v) = s.to_js().serialize(&ser) { let _ = save_sheet(v).await; }
            }
            *s_ref.borrow_mut() = us.clone();
            s_state.set(us);
            crate::js_interop::update_sheet_content_external(&sheet_id, &drive_content);
        }
        ReloadDecision::Conflict => {
            let mut q = (*conflict_queue).clone();
            if !q.iter().any(|c| c.sheet_id == sheet_id) {
                q.push(ConflictData {
                    sheet_id: sheet_id.clone(), title: sheet.title.clone(), drive_id: drive_id.clone(),
                    local_content: local, drive_time, time_str, is_missing_on_drive: false,
                });
                conflict_queue.set(q);
            }
        }
    }
    finish();
}

fn trigger_conflict_check(
    aid_ref: Rc<RefCell<Option<String>>>,
    s_ref: Rc<RefCell<Vec<Sheet>>>,
    s_state: UseStateHandle<Vec<Sheet>>,
    ild: UseStateHandle<bool>,
    ifo: UseStateHandle<bool>,
    lmk: UseStateHandle<&'static str>,
    is_init: Option<UseStateHandle<bool>>,
    on_save: Callback<(bool, Option<String>)>,
    conflict_queue: UseStateHandle<Vec<ConflictData>>
) {
    let aid = (*aid_ref.borrow()).clone();
    let sheets = (*s_ref.borrow()).clone();

    if let Some(id) = aid {
        if let Some(sheet) = sheets.iter().find(|s| s.id == id) {
            if let Some(drive_id) = &sheet.drive_id {
                let drive_id = drive_id.clone();
                let sheet_id = sheet.id.clone();
                let is_modified = sheet.is_modified;
                // ローカルの最終更新時刻（tempがあればそれを、なければ同期時刻を使用）
                let local_time = sheet.temp_timestamp.unwrap_or_else(|| sheet.last_sync_timestamp.unwrap_or(0));
                let last_sync = sheet.last_sync_timestamp.unwrap_or(0);
                // 未保存編集の有無・最後に同期した内容のサイズ（メタデータ変更のみの判定に使う）
                let has_local_edit = sheet.is_modified || sheet.temp_timestamp.is_some();
                let synced_size = sheet.total_size;
                let sheet_title = sheet.title.clone();
                let cq_inner = conflict_queue.clone();
                let ild_inner = ild.clone();
                let ifo_inner = ifo.clone();
                let lmk_inner = lmk.clone();
                let is_init_inner = is_init.clone();
                let on_save_inner = on_save.clone();

                let s_ref_inner = s_ref.clone();
                let s_state_inner = s_state.clone();
                // 競合チェック開始（オーバーレイは出さず、バックグラウンドでメタデータを確認）
                spawn_local(async move {
                    if let Ok(metadata) = get_file_metadata(&drive_id).await {
                        if let Ok(time_val) = js_sys::Reflect::get(&metadata, &JsValue::from_str("modifiedTime")) {
                            if let Some(time_str) = time_val.as_string() {
                                let drive_time = crate::drive_interop::parse_date(&time_str) as u64;
                                gloo::console::log!(format!("[Leaf-SYSTEM] Sync Check: drive={}, last_sync={}, local_temp={}, is_modified={}", drive_time, last_sync, local_time, is_modified));

                                if drive_time > last_sync + 1000 {
                                    // Drive 側のサイズが最後に同期した内容と同じなら、rename / move 等の
                                    // メタデータ変更のみとみなし、同期時刻だけ追従して上書きしない
                                    if extract_drive_size(&metadata) == Some(synced_size) {
                                        gloo::console::log!(format!("[Leaf-SYSTEM] Drive is newer but same size ({} bytes). Treating as metadata-only change.", synced_size));
                                        update_sync_timestamp(&s_ref_inner, &s_state_inner, &sheet_id, drive_time).await;
                                        let ild = ild_inner.clone(); let ifo = ifo_inner.clone(); let isi = is_init_inner.clone();
                                        if *ild || isi.as_ref().map(|v| **v).unwrap_or(false) {
                                            ifo.set(true);
                                            Timeout::new(300, move || { ild.set(false); ifo.set(false); if let Some(h) = isi { h.set(false); } }).forget();
                                        }
                                        return;
                                    }
                                    // ローカルに未保存の編集がある場合は自動上書きせず、作業者に選択させる
                                    if has_local_edit {
                                        gloo::console::warn!(format!("[Leaf-SYSTEM] Drive is newer and local has unsaved edits. Showing conflict dialog."));
                                        let mut q = (*cq_inner).clone();
                                        if !q.iter().any(|c| c.sheet_id == sheet_id) {
                                            let local_content = (*s_ref_inner.borrow()).iter().find(|x| x.id == sheet_id).map(|x| x.content.clone()).unwrap_or_default();
                                            q.push(ConflictData {
                                                sheet_id: sheet_id.clone(), title: sheet_title.clone(), drive_id: drive_id.clone(),
                                                local_content, drive_time, time_str: time_str.clone(), is_missing_on_drive: false,
                                            });
                                            cq_inner.set(q);
                                        }
                                        let ild = ild_inner.clone(); let ifo = ifo_inner.clone(); let isi = is_init_inner.clone();
                                        if *ild || isi.as_ref().map(|v| **v).unwrap_or(false) {
                                            ifo.set(true);
                                            Timeout::new(300, move || { ild.set(false); ifo.set(false); if let Some(h) = isi { h.set(false); } }).forget();
                                        }
                                        return;
                                    }
                                    // Googleドライブの方が新しい → ダイアログを出さずにDriveの内容で自動更新
                                    lmk_inner.set("synchronizing");
                                    ild_inner.set(true);
                                    ifo_inner.set(false);

                                    gloo::console::log!(format!("[Leaf-SYSTEM] Drive is newer (drive_time={}, last_sync={}). Auto-loading from Drive.", drive_time, last_sync));
                                    if let Ok(drive_bytes) = download_file(&drive_id, None, None).await {
                                        let decoder = js_sys::Reflect::get(&web_sys::window().unwrap(), &JsValue::from_str("TextDecoder")).unwrap();
                                        let decoder_instance = js_sys::Reflect::construct(&decoder.into(), &js_sys::Array::of1(&JsValue::from_str("utf-8"))).unwrap();
                                        let decode_fn = js_sys::Reflect::get(&decoder_instance, &JsValue::from_str("decode")).unwrap();
                                        let drive_content = js_sys::Reflect::apply(&decode_fn.into(), &decoder_instance, &js_sys::Array::of1(&drive_bytes)).unwrap().as_string().unwrap_or_default();
                                        let content_len = drive_content.len() as u64;

                                        let mut us = (*s_ref_inner.borrow()).clone();
                                        if let Some(s) = us.iter_mut().find(|x| x.id == sheet_id) {
                                            s.content = drive_content.clone();
                                            s.temp_content = None;
                                            s.temp_timestamp = None;
                                            s.last_sync_timestamp = Some(drive_time);
                                            s.is_modified = false;
                                            s.loaded_bytes = content_len;
                                            s.total_size = content_len;
                                            let js = s.to_js();
                                            let ser = serde_wasm_bindgen::Serializer::json_compatible();
                                            if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; }
                                        }
                                        *s_ref_inner.borrow_mut() = us.clone();
                                        s_state_inner.set(us);
                                        // 現在アクティブなシートが同期対象と同じ場合のみエディタにロード（他のシートへの切り替え中は更新しない）
                                        // セッション管理下では update_sheet_content_external で session の content を更新する
                                        crate::js_interop::update_sheet_content_external(&sheet_id, &drive_content);
                                    }
                                    let ild = ild_inner.clone(); let ifo = ifo_inner.clone(); let isi = is_init_inner.clone();
                                    ifo.set(true);
                                    Timeout::new(300, move || { ild.set(false); ifo.set(false); if let Some(h) = isi { h.set(false); } }).forget();
                                } else {
                                    // ローカルの方が新しい、または一致
                                    if is_modified || local_time > drive_time + 1000 {
                                        gloo::console::log!(format!("[Leaf-SYSTEM] Local is newer. Triggering silent auto-upload..."));
                                        on_save_inner.emit((false, None));
                                    } else {
                                        gloo::console::log!("[Leaf-SYSTEM] No sync needed.");
                                    }

                                    // 初期ロード画面があれば解除
                                    let ild = ild_inner.clone(); let ifo = ifo_inner.clone(); let isi = is_init_inner.clone();
                                    if *ild || isi.as_ref().map(|v| **v).unwrap_or(false) {
                                        ifo.set(true);
                                        Timeout::new(300, move || { ild.set(false); ifo.set(false); if let Some(h) = isi { h.set(false); } }).forget();
                                    }
                                }
                            }
                        }
                    } else {
                        gloo::console::error!("[Leaf-SYSTEM] Failed to get file metadata.");
                        // 失敗しても初期ロード画面は解除する
                        if let Some(ref h) = is_init_inner {
                            let ild = ild_inner.clone(); let ifo = ifo_inner.clone(); let isi = h.clone();
                            ifo.set(true);
                            Timeout::new(300, move || { ild.set(false); isi.set(false); ifo.set(false); }).forget();
                        }
                    }
                });
                return;
            }
        }
    }
    
    // 衝突チェックが不要な場合（ローカルファイル等）は即座にローディング解除
    ifo.set(true);
    let ifo_final = ifo.clone();
    let ild_final = ild.clone();
    let init_final = is_init.clone();
    Timeout::new(300, move || {
        ild_final.set(false);
        ifo_final.set(false);
        if let Some(h) = init_final { h.set(false); }
    }).forget();
}


#[function_component(App)]
pub fn app() -> Html {
    let lang = Language::detect();
    let config_str = include_str!("../config/application.toml");
    let config: Config = toml::from_str(config_str).expect("Failed to parse application.toml");
    let client_id = config.google_client_id.clone();

    let vim_mode = use_state(|| {
        web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item(VIM_MODE_KEY).ok().flatten())
            .map(|v| v == "true")
            .unwrap_or(true)
    });
    let sheets = use_state(|| Vec::<Sheet>::new());
    let active_sheet_id = use_state(|| None::<String>);
    let network_connected = use_state(|| {
        web_sys::window().and_then(|w| Some(w.navigator().on_line())).unwrap_or(true)
    });
    let is_authenticated = use_state(|| false);
    let is_auth_flag = use_mut_ref(|| false); // タイムアウトクロージャ用の共有フラグ
    let auth_error_visible = use_state(|| false); // リフレッシュ失敗時のエラーダイアログ表示状態
    let no_category_folder_id = use_state(|| None::<String>);
    let leaf_data_folder_id = use_state(|| None::<String>);
    let auto_save_timer = use_state(|| None::<Timeout>);
    let is_loading = use_state(|| true);
    // 非同期処理の途中からローディング表示の現在値を読むための ref
    // （UseStateHandle は捕捉時点の値で固定されるため）
    let is_loading_ref = use_mut_ref(|| true);
    {
        let ilr = is_loading_ref.clone();
        use_effect_with(*is_loading, move |v| {
            *ilr.borrow_mut() = *v;
            || ()
        });
    }
    let saving_sheet_id = use_state(|| None::<String>);
    let is_creating_new = use_state(|| false); // 新規作成連打防止用
    let is_import_lock = use_state(|| false);
    let is_import_fading_out = use_state(|| false);
    let tab_closing_id = use_state(|| None::<String>);
    let is_initial_load = use_state(|| true);
    let loading_message_key = use_state(|| "synchronizing");
    let is_fading_out = use_state(|| false);
    let is_category_dropdown_open = use_state(|| false);
    let categories = use_state(|| Vec::<JSCategory>::new());
    let db_ready_state = use_state(|| false);
    let conflict_queue = use_state(|| Vec::<ConflictData>::new());
    let name_conflict_queue = use_state(|| Vec::<NameConflictData>::new());
    let fallback_queue = use_state(|| Vec::<String>::new());
    let is_logout_confirm_visible = use_state(|| false);
    let is_file_open_dialog_visible = use_state(|| false);
    let file_close_trigger = use_state(|| 0u32);
    let is_creating_category = use_state(|| false);
    let is_file_dialog_sub_active = use_state(|| false);
    let file_refresh_trigger = use_state(|| 0usize);
    let is_file_list_loading = use_state(|| false);
    let font_size = use_state(|| crate::js_interop::get_font_size());
    let preview_font_size = use_state(|| {
        web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item("leaf_preview_font_size").ok().flatten())
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or_else(|| crate::js_interop::get_font_size())
    });
    let is_preview_visible = use_state(|| false);
    let is_preview_fading_out = use_state(|| false);
    let preview_overlay_opacity = use_state(|| false); // プレビューオーバーレイのopacity制御
    // プレビュー内検索バー（Ace の検索はレンダリング済みHTMLに使えないため独自実装）
    let is_preview_search_visible = use_state(|| false);
    let preview_search_ref = use_mut_ref(|| false); // keydownリスナーから常に最新値を読むためのref
    // エディタ内検索バー（Ace 標準の検索ボックスは使わない）
    let is_editor_search_visible = use_state(|| false);
    let editor_search_ref = use_mut_ref(|| false);
    let editor_search_pane = use_state(|| "main".to_string()); // "main" | "split"
    let search_match_case = use_state(|| {
        get_account_storage(SEARCH_CASE_KEY).map(|v| v == "1").unwrap_or(false)
    });
    let split_pane_sheet_id: UseStateHandle<Option<String>> = use_state(|| None); // 分割ペインに表示するシートID (None=アクティブシート)
    let split_pane_sheet_id_ref: Rc<RefCell<Option<String>>> = use_mut_ref(|| None); // 上記のコールバックから常に最新値を読むためのref
    let is_tab_select_dialog_visible = use_state(|| false); // タブ選択ダイアログ（デスクトップ版）
    let is_split_close_dialog_visible = use_state(|| false); // スプリットクローズ選択ダイアログ
    let split_close_selected = use_state(|| 0usize); // 0=ターミナル, 1=プレビュー
    let split_close_selected_ref = use_mut_ref(|| 0usize);
    let terminal_font_size = use_state(|| {
        get_account_storage(TERMINAL_FONT_SIZE_KEY)
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(14)
    });
    let terminal_font_size_ref = use_mut_ref(|| {
        get_account_storage(TERMINAL_FONT_SIZE_KEY)
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(14)
    });
    let split_ratio = use_state(|| 0.5f64);
    let split_ratio_ref = use_mut_ref(|| 0.5f64);
    let is_splitter_dragging = use_mut_ref(|| false);
    let terminal_split_enabled = use_state(|| false);
    let terminal_split_ref = use_mut_ref(|| false);
    let terminal_split_map = use_mut_ref(|| std::collections::HashMap::<String, (bool, bool, Option<String>)>::new()); // (スプリット状態, 編集モード, スプリットペインシートID)
    let split_pane_mounted = use_state(|| false);   // 右ペインをDOMに保持するか
    let split_pane_opacity = use_state(|| false);   // 右ペインのopacity (true=100, false=0)
    let skip_split_fade = use_mut_ref(|| false);    // タブ切り替え時はフェードをスキップ
    let split_pane_is_terminal = use_state(|| false); // フェードアウト中のコンテンツ種別
    let split_content_opacity = use_state(|| true); // 右ペイン内コンテンツのopacity（編集モードトグル時フェード用）
    let split_pane_cached_content = use_mut_ref(|| "".to_string()); // フェードアウト中に保持するコンテンツ
    let terminal_split_edit_mode = use_state(|| false); // ターミナルスプリット右ペイン編集モード
    let terminal_split_edit_ref = use_mut_ref(|| false);
    let split_edit_debounce = use_mut_ref(|| None::<Timeout>);
    let is_help_visible = use_state(|| false);
    let is_sheet_info_visible = use_state(|| false);
    let is_char_code_visible = use_state(|| false);
    let char_code_char = use_state(|| String::new());
    let is_suppressing_changes = use_state(|| false);
    let pending_delete_category = use_state(|| None::<String>);
    let is_processing_dialog = use_state(|| false);
    let is_install_confirm_visible = use_state(|| false);
    let is_settings_visible = use_state(|| false);
    let editor_theme = use_state(|| {
        get_account_storage(EDITOR_THEME_KEY).unwrap_or_else(|| "gruvbox".to_string())
    });
    let empty_save_behavior = use_state(|| {
        get_account_storage(EMPTY_SAVE_KEY).map(|v| EmptySaveBehavior::from_str(&v)).unwrap_or(EmptySaveBehavior::Confirm)
    });
    let pending_empty_delete = use_state(|| None::<String>); // 空データ削除確認用のsheet_id
    let window_opacity = use_state(|| {
        get_account_storage(WINDOW_OPACITY_KEY).and_then(|v| v.parse::<i32>().ok()).unwrap_or(100)
    });
    let window_blur = use_state(|| {
        get_account_storage(WINDOW_BLUR_KEY).and_then(|v| v.parse::<i32>().ok()).unwrap_or(0)
    });
    let is_install_manual_visible = use_state(|| false);

    let is_ad_free = use_state(|| false);
    let is_guest_mode = use_state(|| false);
    let local_auto_save = use_state(|| {
        web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item(LOCAL_AUTO_SAVE_KEY).ok().flatten())
            .map(|v| v == "true")
            .unwrap_or(false)
    });
    let local_auto_save_ref = use_mut_ref(|| {
        web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item(LOCAL_AUTO_SAVE_KEY).ok().flatten())
            .map(|v| v == "true")
            .unwrap_or(false)
    });
    let pending_close_tab = use_state(|| None::<String>);
    // Alt+R から開こうとしたローカルファイルが見つからなかった（そのパス）
    let local_file_missing = use_state(|| None::<String>);
    let pending_close_unsynced_tab = use_state(|| None::<String>);
    let pending_save_close_tab = use_state(|| None::<String>);
    let is_sheet_list_visible = use_state(|| false);
    // プロジェクト機能。設定は Drive のアプリケーションフォルダに置くため、
    // Drive へログインしている場合のみ利用できる。
    let is_project_dialog_visible = use_state(|| false);
    // 開いているプロジェクトの集合と、現在アクティブなプロジェクト。
    // デフォルトプロジェクトは常に開いており閉じられない。
    let workspace = use_state(crate::workspace::Workspace::new);
    // キーハンドラなど長命なクロージャは捕捉時点の UseStateHandle を握り続けるため、
    // そこから workspace.active() を読むとプロジェクトを切り替えても古い値のままになる。
    // 最新のアクティブプロジェクトは常にこの ref から読む。
    let active_project_ref = use_mut_ref(|| crate::project::DEFAULT_PROJECT_ID.to_string());
    // 新規シートを初めて保存して guid が確定した時に、プロジェクトへの登録を
    // effect 側へ引き渡すための受け皿。(プロジェクトID, guid, 本文)
    // 保存コールバックは長命な effect に捕捉されるため project_store のハンドルが
    // 古くなりうる。ここを経由して、常に最新のストアに対して登録する。
    let pending_project_attach = use_state(|| None::<(String, String, String, String)>);
    // 単発の通知ダイアログ（タイトル, 本文）。Alt+R で選んだシートが Drive に無かった時などに使う
    let notice_dialog = use_state(|| None::<(String, String)>);
    // ローカルファイルの再読み込みで未保存の編集と食い違った時の確認（シートID, タイトル, 読み直した本文）
    let pending_local_reload = use_state(|| None::<(String, String, String)>);
    // 直前の描画でタブとして開いていた所属シートの guid 候補。
    // ここから消えた guid は「タブが閉じられた」とみなし、設定ファイルの open_sheets から外す。
    // 起動直後は空なので、復元でタブが増える方向では何も起きない。
    let open_guid_snapshot = use_mut_ref(|| std::collections::HashSet::<String>::new());
    {
        let apr = active_project_ref.clone();
        let current = workspace.active().to_string();
        use_effect_with(current, move |v| {
            *apr.borrow_mut() = v.clone();
            || ()
        });
    }
    // Drive の読み込み前でもデフォルトプロジェクトのタブを出せるよう、
    // ローカルの状態には最初からデフォルトを入れておく
    let project_store = use_state(|| {
        let mut store = crate::project::ProjectStore::new();
        store.ensure_default(0);
        store
    });
    // 初回保存で guid が確定したシートを、その時点の最新ストアでプロジェクトへ登録する
    {
        let ps_attach = project_store.clone();
        let folder_attach = leaf_data_folder_id.clone();
        let ppa = pending_project_attach.clone();
        use_effect_with((*pending_project_attach).clone(), move |pending| {
            if let Some((project_id, guid, content, name)) = pending.clone() {
                ppa.set(None);
                attach_sheet_to_project(
                    &ps_attach,
                    &project_id,
                    &guid,
                    &content,
                    &name,
                    (*folder_attach).clone(),
                );
            }
            || ()
        });
    }
    // ローカルファイルのプロジェクト所属の変更（docs/PROJECT_LOCAL_FILES_SPEC.md）。
    // ファイルを開く処理などはキーハンドラに保持されて project_store が古くなりうるため、
    // ここへ積んで印を進め、effect 側で常に最新のストアへ反映する
    let local_file_ops = use_mut_ref(Vec::<LocalFileOp>::new);
    let local_file_ops_seq = use_mut_ref(|| 0u32);
    let local_file_ops_tick = use_state(|| 0u32);
    {
        let ps_local = project_store.clone();
        let folder_local = leaf_data_folder_id.clone();
        let ops = local_file_ops.clone();
        use_effect_with(*local_file_ops_tick, move |_| {
            let pending: Vec<LocalFileOp> = ops.borrow_mut().drain(..).collect();
            if let (false, Some(machine), Some(app_folder)) = (pending.is_empty(), machine_id(), (*folder_local).clone()) {
                let mut store = (*ps_local).clone();
                let now = js_sys::Date::now() as u64;
                let mut changed = false;
                for op in pending.iter() {
                    let result = match op {
                        LocalFileOp::Open { project_id, path } => store.add_local_file(project_id, &machine, path, now),
                        LocalFileOp::Close { project_id, path } => store.set_local_file_open(project_id, &machine, path, false, now),
                        LocalFileOp::Remove { project_id, path } => store.remove_local_file(project_id, &machine, path, now),
                    };
                    if result == Some(true) {
                        changed = true;
                    }
                }
                if changed {
                    persist_project_store(&ps_local, store, app_folder);
                }
            }
            || ()
        });
    }
    // 古いハンドルからでも確実に effect を動かすため、番号は ref で進める
    let queue_local_file_op = {
        let ops = local_file_ops.clone();
        let seq = local_file_ops_seq.clone();
        let tick = local_file_ops_tick.clone();
        Rc::new(move |op: LocalFileOp| {
            ops.borrow_mut().push(op);
            let next = {
                let mut n = seq.borrow_mut();
                *n = n.wrapping_add(1);
                *n
            };
            tick.set(next);
        })
    };
    // ターミナルがどのプロジェクトに属するか（実行時のみの関連付け）
    let terminal_project_map = use_mut_ref(|| std::collections::HashMap::<String, String>::new());
    // プロジェクトごとに最後に見ていたシート
    let project_last_sheet = use_mut_ref(|| std::collections::HashMap::<String, String>::new());
    // プロジェクトごとに最後にアクティブだったターミナル（docs/PROJECT_SWITCH_ACTIVATE_TERMINAL_SPEC.md）
    let project_last_terminal = use_mut_ref(|| std::collections::HashMap::<String, String>::new());
    // 削除ダイアログのコールバックで使う複製（レンダリング内では move 済みになるため）
    let tp_map_for_del = terminal_project_map.clone();
    // シートがどのプロジェクトに属するか（実行時の対応表）。
    // 未保存のシートは guid を持たず設定ファイルに書けないため、ここで覚えておく。
    let sheet_project_map = use_mut_ref(|| std::collections::HashMap::<String, String>::new());
    let is_project_switcher_visible = use_state(|| false);
    // 付箋メモの作成画面（Alt+K、docs/STICKY_NOTES_SPEC.md）
    let is_sticky_composer_visible = use_state(|| false);
    // 貼り付けたメモをクリックして編集中のメモ
    // （2 つ目はクリックされたメモの画面上の位置。編集用の付箋をそこから拡大して出す）
    let editing_sticky_note = use_state(|| None::<(crate::project::StickyNote, NoteRect)>);
    // 左スワイプで削除した付箋（プロジェクト ID、元の位置、メモ）。画面最下段の「戻す」で使う
    let deleted_sticky_note = use_state(|| None::<(String, usize, crate::project::StickyNote)>);
    // 色を選んでいる付箋（プロジェクト ID、メモの ID、右クリックした位置）。
    // 位置が無ければ右スワイプの色選択ダイアログ、有ればその位置にコンテキストメニュー（§3.10）
    let coloring_sticky_note = use_state(|| None::<(String, String, Option<(f64, f64)>)>);
    // 色の選択中は Esc で何も変えずに閉じる
    {
        let coloring = coloring_sticky_note.clone();
        use_effect_with((*coloring_sticky_note).is_some(), move |open| {
            let listener = open.then(|| {
                let window = web_sys::window().expect("window");
                let mut opts = EventListenerOptions::run_in_capture_phase();
                opts.passive = false;
                EventListener::new_with_options(&window, "keydown", opts, move |e| {
                    let ke = e.unchecked_ref::<web_sys::KeyboardEvent>();
                    if ke.key() == "Escape" {
                        ke.prevent_default();
                        ke.stop_propagation();
                        coloring.set(None);
                    }
                })
            });
            move || drop(listener)
        });
    }
    // 「削除しました。[戻す]」を一定時間で消す
    {
        let deleted = deleted_sticky_note.clone();
        let key = (*deleted_sticky_note).as_ref().map(|(_, _, n)| n.id.clone());
        use_effect_with(key, move |key| {
            let timer = key.as_ref().map(|_| {
                gloo::timers::callback::Timeout::new(STICKY_UNDO_MS, move || deleted.set(None))
            });
            move || drop(timer)
        });
    }
    // 付箋専用の列の表示／非表示（Alt+Shift+K）。既定は表示
    let is_sticky_board_visible = use_state(|| {
        crate::components::sticky_notes::sticky_board_from_storage(get_account_storage(STICKY_BOARD_KEY).as_deref())
    });
    // スマートフォンモード（縦長画面。body の leaf-mobile-mode と同じ判定）。
    // 付箋の列は設定によらず普段は隠し、タップした時だけ出す（docs/STICKY_NOTES_SPEC.md §3.7）
    let is_mobile_layout = use_state_eq(|| false);
    // Alt+R を開いた時、拡張子が未記録の所属シートがあれば Drive の一覧から補う
    // （docs/PREVIEW_THUMBNAIL_RENDERING_SPEC.md §4.3）。
    // 取得は非同期なので、結果は一旦ここへ置き、反映は次の描画時点の最新ストアに対して行う
    // （取得中に他の変更があっても古いストアで上書きしないため）。
    let drive_names_for_ext = use_state(|| None::<std::collections::BTreeMap<String, String>>);
    {
        let ps = project_store.clone();
        let cats = categories.clone();
        let folder = leaf_data_folder_id.clone();
        let dn = drive_names_for_ext.clone();
        use_effect_with(*is_project_switcher_visible, move |visible| {
            if *visible && folder.is_some() && !ps.guids_missing_extension().is_empty() {
                let cats = (*cats).clone();
                spawn_local(async move {
                    let by_guid = collect_drive_sheets_by_guid(&cats).await;
                    let names: std::collections::BTreeMap<String, String> = by_guid
                        .into_iter()
                        .map(|(guid, (_, title, _))| (guid, title))
                        .collect();
                    dn.set(Some(names));
                });
            }
            || ()
        });
    }
    {
        let ps = project_store.clone();
        let folder = leaf_data_folder_id.clone();
        let dn = drive_names_for_ext.clone();
        use_effect_with((*drive_names_for_ext).clone(), move |names| {
            if let Some(names) = names.clone() {
                dn.set(None);
                if let Some(app_folder) = (*folder).clone() {
                    let mut store = (*ps).clone();
                    if store.fill_missing_extensions(&names) {
                        persist_project_store(&ps, store, app_folder);
                    }
                }
            }
            || ()
        });
    }
    // Alt+R の再押下でダイアログ自身の閉じる処理（スライドアップ）を走らせるためのトリガー
    let project_switcher_close_trigger = use_state(|| 0u32);
    // Alt+P の再押下でプロジェクトダイアログを閉じる（アニメーション付き）ためのトリガー
    let project_dialog_close_trigger = use_state(|| 0u32);
    // Esc でタブバーの固定タブのドロップダウンを閉じるためのトリガー
    let tab_menu_close_trigger = use_state(|| 0u32);
    // タブバーのドロップダウンが開いているか（Esc を最優先で処理するために持つ）
    let is_tab_menu_open = use_state(|| false);
    let terminal_ids_ref = use_mut_ref(|| Vec::<String>::new());
    let active_terminal_id = use_state(|| None::<String>);
    let active_terminal_ref = use_mut_ref(|| None::<String>);
    // 最後に表示していたターミナル（Alt+T で呼び戻すのに使う）
    let last_terminal_ref = use_mut_ref(|| None::<String>);
    let terminal_counter = use_mut_ref(|| 0u32);
    let terminal_tab_ids = use_state(|| Vec::<String>::new());
    // 統合タブ順序（シート+ターミナルのIDを表示順に保持）
    let tab_order_ref = use_mut_ref(|| Vec::<String>::new());
    let tab_order_state = use_state(|| Vec::<String>::new());

    let sheets_ref = use_mut_ref(|| Vec::<Sheet>::new());
    let active_id_ref = use_mut_ref(|| None::<String>);
    let no_category_id_ref = use_mut_ref(|| None::<String>);
    let is_loading_ref = use_mut_ref(|| true);
    // 並行保存 lock 用。シート単位で管理して他シートの保存処理に上書きされない。
    let saving_id_ref = use_mut_ref(|| std::collections::HashSet::<String>::new());
    let is_suppressing_ref = use_mut_ref(|| false);
    let empty_save_ref = use_mut_ref(|| EmptySaveBehavior::Confirm);
    let is_first_edit_done_ref = use_mut_ref(|| false);
    let is_preview_ref = use_mut_ref(|| false);
    let is_file_open_ref = use_mut_ref(|| false);
    let is_help_ref = use_mut_ref(|| false);

    {
        let is_mobile_layout = is_mobile_layout.clone();
        use_effect_with((), move |_| {
            let window = web_sys::window().unwrap();
            let check_size = {
                let window_c = window.clone();
                move || {
                    let win_w = window_c.inner_width().unwrap().as_f64().unwrap_or(0.0);
                    let win_h = window_c.inner_height().unwrap().as_f64().unwrap_or(0.0);
                    let screen = window_c.screen().unwrap();
                    let scr_w = screen.width().unwrap() as f64;
                    let scr_h = screen.height().unwrap() as f64;

                    let device_is_portrait = scr_w < scr_h;
                    let window_is_portrait = win_w < win_h;
                    let is_narrow_window = win_w <= (scr_w / 2.0);

                    // デスクトップ版では screen を参照しない。
                    // WebKitGTK（Chromebook の Crostini 等）は横長ディスプレイでも
                    // screen を縦長として報告することがあり、常にモバイルモードへ
                    // 固定されてしまうため、ウィンドウ形状だけで判定する。
                    let is_portrait = if crate::js_interop::is_tauri() {
                        win_w < win_h && win_w <= MOBILE_MAX_WIDTH
                    } else {
                        device_is_portrait || (window_is_portrait && is_narrow_window)
                    };

                    is_mobile_layout.set(is_portrait);
                    if let Some(doc) = window_c.document() {
                        if let Some(body) = doc.body() {
                            if is_portrait {
                                let _ = body.class_list().add_1("leaf-mobile-mode");
                            } else {
                                let _ = body.class_list().remove_1("leaf-mobile-mode");
                            }
                        }
                    }
                }
            };
            check_size();
            let listener = EventListener::new(&window, "resize", move |_| { check_size(); });
            move || { drop(listener); }
        })
    }

    {
        let fs = font_size.clone();
        use_effect_with((), move |_| {
            let window = web_sys::window().unwrap();
            let fs_c = fs.clone();
            let listener = EventListener::new(&window, "leaf-font-size-changed", move |e| {
                let ce = e.unchecked_ref::<web_sys::CustomEvent>();
                if let Ok(val) = js_sys::Reflect::get(&ce.detail(), &JsValue::from_f64(0.0)) {
                    if let Some(n) = val.as_f64() { fs_c.set(n as i32); return; }
                }
                if let Some(n) = ce.detail().as_f64() { fs_c.set(n as i32); }
            });
            move || { drop(listener); }
        });
    }

    {
        let is_auth = is_authenticated.clone();
        let is_help = is_help_visible.clone();
        use_effect_with(is_auth, move |auth| {
            if **auth {
                let first_launch = get_account_storage(FIRST_LAUNCH_KEY).is_none();
                if first_launch {
                    is_help.set(true);
                    set_account_storage(FIRST_LAUNCH_KEY, "done");
                }
            }
            || ()
        });
    }

    {
        let s = sheets.clone(); let aid = active_sheet_id.clone(); let ncid = no_category_folder_id.clone();
        let ld = is_loading.clone(); let sp = is_suppressing_changes.clone();
        let prev = is_preview_visible.clone(); let open = is_file_open_dialog_visible.clone(); let help = is_help_visible.clone();
        
        let r_s = sheets_ref.clone(); let r_aid = active_id_ref.clone();
        let r_ncid = no_category_id_ref.clone(); let r_ld = is_loading_ref.clone(); let r_sp = is_suppressing_ref.clone();
        let r_prev = is_preview_ref.clone(); let r_open = is_file_open_ref.clone(); let r_help = is_help_ref.clone();
        // NOTE: saving_id_ref は on_save_cb の並行保存 lock 専用。
        // 以前は UI state(saving_sheet_id) をここでミラーしていたが、
        // 別経路（split-editor-changed など）が is_saving を None にした際に
        // 進行中の lock まで解除されて二重起動を許す事故になっていた。

        let r_esb = empty_save_ref.clone();
        let esb = empty_save_behavior.clone();
        use_effect_with((((*s).clone(), (*aid).clone(), (*ncid).clone()), (*ld, *sp, *prev, *open, *help), *esb), move |deps| {
            let ((s_val, aid_val, ncid_val), (ld_val, sp_val, prev_val, open_val, help_val), esb_val) = deps;
            *r_s.borrow_mut() = s_val.clone(); *r_aid.borrow_mut() = aid_val.clone();
            *r_ncid.borrow_mut() = ncid_val.clone(); *r_ld.borrow_mut() = *ld_val; *r_sp.borrow_mut() = *sp_val;
            *r_prev.borrow_mut() = *prev_val; *r_open.borrow_mut() = *open_val; *r_help.borrow_mut() = *help_val;
            *r_esb.borrow_mut() = *esb_val;
            || ()
        });
    }

    let on_login = Callback::from(|_: MouseEvent| { request_access_token(); });

    // 認証エラーダイアログ: リトライボタン
    let on_auth_retry = {
        let aev = auth_error_visible.clone();
        let auth_flag = is_auth_flag.clone();
        let ild = is_loading.clone();
        let isi = is_initial_load.clone();
        let nc = network_connected.clone();
        Callback::from(move |_: MouseEvent| {
            *auth_flag.borrow_mut() = false;
            aev.set(false);
            ild.set(true);
            isi.set(true);
            // network_connected をトグルして auth 効果を再実行
            nc.set(false);
            let nc_inner = nc.clone();
            Timeout::new(100, move || { nc_inner.set(true); }).forget();
        })
    };

    // 認証エラーダイアログ: 再ログインボタン (セッションをクリアしてログイン画面へ)
    let on_auth_relogin = {
        let aev = auth_error_visible.clone();
        Callback::from(move |_: MouseEvent| {
            let aev_inner = aev.clone();
            wasm_bindgen_futures::spawn_local(async move {
                crate::auth_interop::sign_out().await;
                aev_inner.set(false);
            });
        })
    };

    let on_guest_login_cb = {
        let is_auth = is_authenticated.clone();
        let is_guest = is_guest_mode.clone();
        let is_ld = is_loading.clone();
        let is_fo = is_fading_out.clone();
        let is_in = is_initial_load.clone();
        let is_auth_flag_g = is_auth_flag.clone();
        let s_state = sheets.clone();
        let rs = sheets_ref.clone();
        let aid = active_sheet_id.clone();
        let db_ready = db_ready_state.clone();
        let vim_g = vim_mode.clone();
        let pfs_g = preview_font_size.clone();
        let et_g = editor_theme.clone();
        Callback::from(move |_: MouseEvent| {
            // ゲストモードをlocalStorageに保存
            if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
                let _ = storage.set_item(GUEST_MODE_KEY, "true");
            }
            // URLを /editor に更新 (Web版)
            if !crate::js_interop::is_tauri() {
                if let Some(win) = web_sys::window() {
                    if let Ok(hist) = win.history() {
                        let path = win.location().pathname().unwrap_or_default();
                        if path == "/login" {
                            let _ = hist.push_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some("/"));
                        }
                    }
                }
            }
            *is_auth_flag_g.borrow_mut() = true;
            is_auth.set(true);
            is_guest.set(true);

            let s = s_state.clone(); let r = rs.clone(); let a = aid.clone();
            let ld = is_ld.clone(); let fo = is_fo.clone(); let ini = is_in.clone();
            let db_r = db_ready.clone();
            let vim = vim_g.clone(); let pfs = pfs_g.clone(); let et = et_g.clone();
            wasm_bindgen_futures::spawn_local(async move {
                if let Err(_) = crate::db_interop::init_db("LeafDB").await {
                    gloo::console::error!("Guest DB init failed");
                }
                let mut has_sheets = false;
                if let Ok(val) = crate::db_interop::load_sheets().await {
                    if let Ok(loaded) = serde_wasm_bindgen::from_value::<Vec<JSSheet>>(val) {
                        if !loaded.is_empty() {
                            let mapped: Vec<Sheet> = loaded.into_iter().map(|s| Sheet {
                                id: s.id, guid: s.guid, category: "__LOCAL__".to_string(), title: s.title,
                                content: s.temp_content.clone().unwrap_or(s.content),
                                is_modified: s.temp_timestamp.is_some(), drive_id: None,
                                temp_content: s.temp_content, temp_timestamp: s.temp_timestamp,
                                last_sync_timestamp: s.last_sync_timestamp,
                                tab_color: if s.tab_color.is_empty() { generate_random_color() } else { s.tab_color },
                                total_size: s.total_size, loaded_bytes: s.loaded_bytes,
                                needs_bom: s.needs_bom, is_preview: s.is_preview,
                                is_split: false, editor_state: None, preview_scroll_top: 0.0,
                                created_at: s.created_at,
                                local_path: None,
                
                            }).collect();
                            let saved_active = web_sys::window()
                                .and_then(|w| w.local_storage().ok().flatten())
                                .and_then(|st| st.get_item(ACTIVE_TAB_KEY).ok().flatten());
                            let active_id = saved_active
                                .and_then(|id| mapped.iter().find(|s| s.id == id).map(|s| s.id.clone()))
                                .or_else(|| mapped.last().map(|s| s.id.clone()));
                            *r.borrow_mut() = mapped.clone();
                            s.set(mapped);
                            a.set(active_id);
                            has_sheets = true;
                        }
                    }
                }
                if !has_sheets {
                    let nid = js_sys::Date::now().to_string();
                    let ns = Sheet { id: nid.clone(), guid: None, category: "__LOCAL__".to_string(), title: "Untitled 1.txt".to_string(), content: "".to_string(), is_modified: false, drive_id: None, temp_content: None, temp_timestamp: None, last_sync_timestamp: None, tab_color: generate_random_color(), total_size: 0, loaded_bytes: 0, needs_bom: false, is_preview: false, is_split: false, editor_state: None, preview_scroll_top: 0.0, created_at: Some(js_sys::Date::now() as u64), local_path: None };
                    *r.borrow_mut() = vec![ns.clone()]; s.set(vec![ns]); a.set(Some(nid));
                }
                // 設定の読み込み
                let vim_val = web_sys::window().and_then(|w| w.local_storage().ok().flatten()).and_then(|st| st.get_item(VIM_MODE_KEY).ok().flatten()).map(|v| v == "true").unwrap_or(true);
                vim.set(vim_val);
                crate::js_interop::set_vim_mode(vim_val);
                if let Some(fs_str) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()).and_then(|st| st.get_item("leaf_preview_font_size").ok().flatten()) {
                    if let Ok(fs) = fs_str.parse::<i32>() { pfs.set(fs); }
                }
                let theme_val = web_sys::window().and_then(|w| w.local_storage().ok().flatten()).and_then(|st| st.get_item(EDITOR_THEME_KEY).ok().flatten()).unwrap_or_else(|| "gruvbox".to_string());
                crate::js_interop::set_editor_theme(&theme_val);
                et.set(theme_val);
                db_r.set(true);
                fo.set(true);
                let ld2 = ld.clone(); let fo2 = fo.clone(); let ini2 = ini.clone();
                Timeout::new(300, move || { ld2.set(false); fo2.set(false); ini2.set(false); }).forget();
            });
        })
    };

    let on_toggle_vim = {
        let vim = vim_mode.clone();
        Callback::from(move |_| {
            let next = !*vim;
            vim.set(next);
            set_account_storage(VIM_MODE_KEY, if next { "true" } else { "false" });
            set_vim_mode(next);
        })
    };
    let on_change_preview_font_size = {
        let pfs = preview_font_size.clone();
        Callback::from(move |delta: i32| {
            let current = *pfs;
            let new_size = std::cmp::max(8, std::cmp::min(72, current + delta));
            pfs.set(new_size);
            set_account_storage(PREVIEW_FONT_SIZE_KEY, &new_size.to_string());
        })
    };

    // 「− ＋」と Alt+＝／Alt+−: 表示しているものの文字サイズを変える
    // （docs/MENU_BAR_FONT_AND_PROJECT_SPEC.md §3）
    let on_change_font_size = {
        let fs = font_size.clone();
        let pfs = preview_font_size.clone();
        let tfs = terminal_font_size.clone();
        let tfs_ref = terminal_font_size_ref.clone();
        let targets = crate::components::button_bar::font_size_targets(
            (*active_terminal_id).is_some(),
            *is_preview_visible,
            *terminal_split_enabled && (*active_sheet_id).is_some(),
        );
        Callback::from(move |delta: i32| {
            if targets.editor {
                fs.set(crate::js_interop::change_font_size(delta));
            }
            if targets.preview {
                let new_size = std::cmp::max(8, std::cmp::min(72, *pfs + delta));
                pfs.set(new_size);
                set_account_storage(PREVIEW_FONT_SIZE_KEY, &new_size.to_string());
            }
            if targets.terminal {
                let current = *tfs_ref.borrow();
                let new_size = crate::js_interop::terminal_set_font_size(current + delta);
                *tfs_ref.borrow_mut() = new_size;
                tfs.set(new_size);
                set_account_storage(TERMINAL_FONT_SIZE_KEY, &new_size.to_string());
            }
        })
    };
    // キー操作のリスナーから最新の「− ＋」の処理を呼ぶため、描画のたびに差し替える
    let font_step_ref = use_mut_ref(|| Callback::<i32>::noop());
    *font_step_ref.borrow_mut() = on_change_font_size.clone();
    let on_logout = { let ic = is_logout_confirm_visible.clone(); Callback::from(move |_| { ic.set(true); }) };

    let on_refresh_cats_cb = {
        let ldid_s = leaf_data_folder_id.clone(); let cats_s = categories.clone();
        let s_state = sheets.clone(); let aid_handle = active_sheet_id.clone();
        let ifo = is_file_open_dialog_visible.clone(); let il = is_loading.clone();
        let nc = network_connected.clone();
        Callback::from(move |_: ()| {
            if let Some(id) = (*ldid_s).clone() {
                let cs = cats_s.clone(); let ss_inner = s_state.clone(); let aid_inner = aid_handle.clone();
                let ifod = ifo.clone(); let ild_final = il.clone();
                let nc_inner = nc.clone();
                spawn_local(async move {
                    if let Ok(cr) = list_folders(&id).await {
                        nc_inner.set(true); // 成功したのでオンラインに
                        if let Ok(fv) = js_sys::Reflect::get(&cr, &JsValue::from_str("files")) {
                            let fa = js_sys::Array::from(&fv); let mut n_cats = Vec::new();
                            for i in 0..fa.length() { let v = fa.get(i); let ci = js_sys::Reflect::get(&v, &JsValue::from_str("id")).unwrap().as_string().unwrap(); let cn = js_sys::Reflect::get(&v, &JsValue::from_str("name")).unwrap().as_string().unwrap(); n_cats.push(JSCategory { id: ci, name: cn }); }
                            if let Ok(v) = serde_wasm_bindgen::to_value(&n_cats) { let _ = save_categories(v).await; }
                            cs.set(n_cats);
                        }
                    }
                    let mut us = (*ss_inner).clone(); let mut q = Vec::new();
                    let mut deleted = false;
                    for s in us.iter_mut() {
                        if s.drive_id.is_some() { if let Ok(_) = get_file_metadata(&s.drive_id.clone().unwrap()).await { } else { q.push(s.id.clone()); } }
                    }
                    for qid in q.clone() { if let Some(pos) = us.iter().position(|x| x.id == qid) { let _ = crate::db_interop::delete_sheet(&qid).await; us.remove(pos); deleted = true; } }
                    if deleted {
                        let ser = serde_wasm_bindgen::Serializer::json_compatible();
                        for s in us.iter() { let js = s.to_js(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; } }
                    }
                    if us.is_empty() {
                        let nid = js_sys::Date::now().to_string();
                        let ns = Sheet { id: nid.clone(), guid: None, category: "".to_string(), title: "Untitled 1.txt".to_string(), content: "".to_string(), is_modified: false, drive_id: None, temp_content: None, temp_timestamp: None, last_sync_timestamp: None, tab_color: generate_random_color(), total_size: 0, loaded_bytes: 0, needs_bom: false, is_preview: false, is_split: false, editor_state: None, preview_scroll_top: 0.0, created_at: Some(js_sys::Date::now() as u64), local_path: None };
                        us.push(ns.clone());
                        crate::js_interop::activate_sheet_session(&nid, "", "Untitled 1.txt");
                        aid_inner.set(Some(nid.clone())); focus_editor();
                        let js = ns.to_js();
                        let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; }
                    } else if deleted { let nid = us.last().unwrap().id.clone(); aid_inner.set(Some(nid)); }
                    ss_inner.set(us.clone());
                    if q.is_empty() {
                        ifod.set(true);
                        let ild = ild_final.clone(); let aid = aid_inner.clone(); let u_final = us.clone();
                        Timeout::new(350, move || {
                            ild.set(false);
                            if let Some(id) = (*aid).clone() {
                                if let Some(s) = u_final.iter().find(|x| x.id == id) {
                                    crate::js_interop::activate_sheet_session(&id, &s.content, &s.title);
                                    let mode = if s.category == "__LOCAL__" { "local" } else if s.category.is_empty() { if s.title.starts_with("Untitled.txt") { "unsaved" } else { "local" } } else if s.drive_id.is_none() && s.guid.is_none() { "unsaved" } else { "none" };
                                    set_gutter_status(mode);
                                }
                            }
                            focus_editor();
                        }).forget();
                    }
                });
            }
        })
    };

    let os_handle: Rc<RefCell<Option<Callback<(bool, Option<String>)>>>> = Rc::new(RefCell::new(None));
    let on_save_cb = {
        let r_aid = active_id_ref.clone(); let r_s = sheets_ref.clone(); let s_state = sheets.clone();
        let r_ncid = no_category_id_ref.clone(); let nc_h = network_connected.clone();
        let ild_h = is_loading.clone();
        let lock_h = is_import_lock.clone();
        let lock_fade_h = is_import_fading_out.clone();
        let lmk_h = loading_message_key.clone();
        let ris_h = saving_id_ref.clone(); let is_saving_h = saving_sheet_id.clone();
        let ncq_h = name_conflict_queue.clone();
        let esb_ref_h = empty_save_ref.clone();
        let ped_h = pending_empty_delete.clone();
        let osh_cb = os_handle.clone();
        let cq_save = conflict_queue.clone();
        let ifo_save = is_fading_out.clone();
        let sp_map_save = sheet_project_map.clone();
        let apr_save = active_project_ref.clone();
        let ppa_save = pending_project_attach.clone();
        Callback::from(move |(is_manual, override_id): (bool, Option<String>)| {
            // override_id があればそれを使う（タブ切替時など、aid と異なるシートを保存する場合）
            // None の場合は現在の aid を使う
            let id = match override_id.clone() {
                Some(o) => {
                    if ris_h.borrow().contains(&o) { return; }
                    o
                },
                None => {
                    let aid_opt = (*r_aid.borrow()).clone();
                    match aid_opt {
                        Some(id) => {
                            if ris_h.borrow().contains(&id) { return; }
                            id
                        },
                        None => return,
                    }
                }
            };

            // 同一シートの並行保存をブロックするため ris_h に id を追加
            // （保存完了後またはエラー時に必ず remove する）
            ris_h.borrow_mut().insert(id.clone());
            is_saving_h.set(Some(id.clone()));

            // 保存対象シートの content は IndexedDB と同期した sheets_ref から読む。
            // override_id がある場合（タブ切替後等）は live editor 内容と異なるため必須。
            // override_id が None でも、change handler が sheets_ref[aid] を即時更新するので
            // 常に sheets_ref から読めば一貫性が保たれる。
            let captured_content = {
                let s_ref = r_s.borrow();
                match s_ref.iter().find(|s| s.id == id) {
                    Some(sheet) => sheet.content.clone(),
                    None => { ris_h.borrow_mut().remove(&id); is_saving_h.set(None); return; }
                }
            };
            gloo::console::log!(format!("[Leaf-DBG] on_save_cb ENTER id={} captured.first20={:?} is_manual={} override={}", id, captured_content.chars().take(20).collect::<String>(), is_manual, override_id.is_some()));

            let r_aid = r_aid.clone(); let r_s = r_s.clone(); let s_state = s_state.clone();
            let r_ncid = r_ncid.clone(); let nc_h = nc_h.clone();
            let ild_h = ild_h.clone();
            let lmk_h = lmk_h.clone();
            let lock_h = lock_h.clone();
            let lock_fade_h = lock_fade_h.clone();
            let ris_h = ris_h.clone(); let is_saving_h = is_saving_h.clone();
            let ncq_h = ncq_h.clone();
            let esb_ref = esb_ref_h.clone();
            let ped_h = ped_h.clone();
            let osh_async = osh_cb.clone();
            let cq_async = cq_save.clone();
            let ifo_async = ifo_save.clone();
            let sp_map_async = sp_map_save.clone();
            let apr_async = apr_save.clone();
            let ppa_async = ppa_save.clone();

            Timeout::new(0, move || {
                let ncid_val = (*r_ncid.borrow()).clone();
                let cur_c = captured_content;
                let mut cur_s = (*r_s.borrow()).clone();
                let sheet_idx = cur_s.iter().position(|s| s.id == id);
                
                if let Some(idx) = sheet_idx {
                    let mut local_save_triggered = false;
                    let mut drive_save_prepared = false;
                    let mut target_folder_id_val = String::new();
                    let mut s_clone_opt: Option<Sheet> = None;

                    {
                        let sheet = &mut cur_s[idx];

                        // 自動保存時：キャプチャした内容が空だが、sheet.contentに内容がある場合はsheet.contentを使う
                        // （リロード直後等でエディタが未描画の場合のフォールバック）
                        let cur_c = if cur_c.trim().is_empty() && !sheet.content.trim().is_empty() {
                            sheet.content.clone()
                        } else {
                            cur_c
                        };

                        // 空データ処理（自動保存・手動保存共通）
                        // cur_cが空で、シートがDriveまたはGUIDに紐付いている場合（一度は保存されたファイル）
                        if cur_c.trim().is_empty() && (sheet.drive_id.is_some() || sheet.guid.is_some()) {
                            let behavior = *esb_ref.borrow();
                            match behavior {
                                EmptySaveBehavior::Nothing => {
                                    gloo::console::log!("[Leaf-SYSTEM] Auto-save: empty content, doing nothing (user setting).");
                                    ris_h.borrow_mut().remove(&id); is_saving_h.set(None);
                                    return;
                                },
                                EmptySaveBehavior::Confirm => {
                                    gloo::console::log!("[Leaf-SYSTEM] Auto-save: empty content, showing confirm dialog.");
                                    ped_h.set(Some(id.clone()));
                                    ris_h.borrow_mut().remove(&id); is_saving_h.set(None);
                                    return;
                                },
                                EmptySaveBehavior::Delete => {
                                    gloo::console::log!("[Leaf-SYSTEM] Auto-save: empty content, deleting sheet (user setting).");
                                    // 直接削除（ダイアログなし）
                                    let rs_del = r_s.clone(); let s_del = s_state.clone();
                                    let aid_del = r_aid.clone();
                                    let ncid_del = r_ncid.clone();
                                    let sheet_id = id.clone();
                                    // Timeoutで次のイベントループで実行（借用競合回避）
                                    Timeout::new(0, move || {
                                        let aid_val = (*aid_del.borrow()).clone();
                                        let ncid_val = (*ncid_del.borrow()).clone();
                                        let mut us = (*rs_del.borrow()).clone();
                                        if let Some(pos) = us.iter().position(|s| s.id == sheet_id) {
                                            us.remove(pos);
                                            if us.is_empty() {
                                                let nid = js_sys::Date::now().to_string();
                                                let ns = Sheet { id: nid.clone(), guid: None, category: ncid_val.unwrap_or_default(), title: "Untitled.txt".to_string(), content: "".to_string(), is_modified: false, drive_id: None, temp_content: None, temp_timestamp: None, last_sync_timestamp: None, tab_color: generate_random_color(), total_size: 0, loaded_bytes: 0, needs_bom: false, is_preview: false, is_split: false, editor_state: None, preview_scroll_top: 0.0, created_at: Some(js_sys::Date::now() as u64), local_path: None };
                                                us.push(ns.clone());
                                                *rs_del.borrow_mut() = us.clone();
                                                s_del.set(us);
                                                crate::js_interop::activate_sheet_session(&nid, "", "Untitled.txt");
                                                set_gutter_status("unsaved");
                                                spawn_local(async move { let js = ns.to_js(); let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; } });
                                            } else {
                                                let was_active = aid_val.as_ref() == Some(&sheet_id);
                                                *rs_del.borrow_mut() = us.clone();
                                                s_del.set(us.clone());
                                                if was_active {
                                                    let new_idx = if pos > 0 { pos - 1 } else { 0 };
                                                    let new_sheet = &us[new_idx];
                                                    crate::js_interop::activate_sheet_session(&new_sheet.id, &new_sheet.content, &new_sheet.title);
                                                }
                                            }
                                            spawn_local(async move { let _ = crate::db_interop::delete_sheet(&sheet_id).await; });
                                        }
                                    }).forget();
                                    ris_h.borrow_mut().remove(&id); is_saving_h.set(None);
                                    return;
                                },
                            }
                        }

                        if !is_manual && !sheet.is_modified && sheet.content == cur_c { ris_h.borrow_mut().remove(&id); is_saving_h.set(None); return; }
                        
                        sheet.content = cur_c.clone(); 
                        sheet.is_modified = false;
                        sheet.temp_content = Some(cur_c.clone());
                        sheet.temp_timestamp = Some(js_sys::Date::now() as u64);
                        
                        if sheet.drive_id.is_none() && sheet.guid.is_none() && !sheet.category.is_empty() && sheet.category != "__LOCAL__" {
                            let new_guid = generate_uuid();
                            let original_ext = sheet.title.split('.').last().unwrap_or("txt").to_lowercase();
                            // フッターの拡張子リストに基づいて判定
                            let is_supported = SUPPORTED_EXTENSIONS.iter().any(|(ext, _)| *ext == original_ext);
                            let final_ext = if is_supported { original_ext } else { "txt".to_string() };
                            
                            sheet.guid = Some(new_guid.clone());
                            sheet.title = format!("{}.{}", new_guid, final_ext);
                            // 初回保存で guid が確定したので、実行時の対応表で持っていた
                            // 所属をプロジェクト設定ファイルへ昇格させる。
                            // これで Alt+M で開いたシートと同じ扱いになり、再起動しても
                            // 同じプロジェクトのタブに出る。
                            let attach_pid = sp_map_async
                                .borrow()
                                .get(&id)
                                .cloned()
                                .unwrap_or_else(|| (*apr_async.borrow()).clone());
                            ppa_async.set(Some((attach_pid, new_guid.clone(), cur_c.clone(), sheet.title.clone())));
                        }
                        
                        if sheet.category == "__LOCAL__" {
                            // ... (local save logic)
                            let content_to_save = cur_c.clone();
                            let is_saving_inner = is_saving_h.clone();
                            let ris_local = ris_h.clone();
                            let ild_inner = ild_h.clone();
                            let lock_inner = lock_h.clone();
                            let lock_fade_inner = lock_fade_h.clone();
                            let sheet_id = id.clone();
                            let rs_cb_inner = r_s.clone();
                            let s_state_inner = s_state.clone();
                            let r_aid_local = r_aid.clone();
                            let n_bom = sheet.needs_bom;
                            let local_path_for_save = sheet.local_path.clone();

                            s_state.set(cur_s.clone());
                            if is_manual { is_saving_h.set(Some(id.clone())); } // マニュアル時のみIDセット
                            // シートに保存されたローカルパスをJSグローバルに設定（正しいパスに保存するため）
                            // local_pathが無ければ空文字でクリアし、保存ダイアログを出させる
                            crate::js_interop::set_local_file_path(local_path_for_save.as_deref().unwrap_or(""));
                            spawn_local(async move {
                                let result = save_local_file(&content_to_save, n_bom).await;
                                // Tauri版はオブジェクト {name, path}、Web版は文字列で返る
                                let (fname_opt, saved_path) = if result.is_null() || result.is_undefined() {
                                    (None, None)
                                } else if let Some(s) = result.as_string() {
                                    (Some(s), None)
                                } else {
                                    let n = js_sys::Reflect::get(&result, &JsValue::from_str("name")).ok().and_then(|v| v.as_string());
                                    let p = js_sys::Reflect::get(&result, &JsValue::from_str("path")).ok().and_then(|v| v.as_string());
                                    (n, p)
                                };
                                if let Some(fname) = fname_opt {
                                    let mut us = (*rs_cb_inner.borrow()).clone();
                                    if let Some(s) = us.iter_mut().find(|x| x.id == sheet_id) {
                                        s.category = "__LOCAL__".to_string();
                                        s.title = fname.clone();
                                        if saved_path.is_some() { s.local_path = saved_path.clone(); }
                                        s.is_modified = false;
                                        s.content = content_to_save;
                                        s.total_size = s.content.len() as u64;
                                        s.loaded_bytes = s.content.len() as u64;
                                        let js = s.to_js();
                                        let ser = serde_wasm_bindgen::Serializer::json_compatible();
                                        if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; }
                                    }
                                    *rs_cb_inner.borrow_mut() = us.clone();
                                    s_state_inner.set(us);
                                    // 保存対象がアクティブシートの場合のみ mode 更新
                                    if (*r_aid_local.borrow()).as_ref() == Some(&sheet_id) {
                                        crate::js_interop::set_editor_mode(&fname);
                                    }
                                    ris_local.borrow_mut().remove(&sheet_id);
                                    is_saving_inner.set(None);
                                    ild_inner.set(false);
                                    if *lock_inner {
                                        lock_fade_inner.set(true);
                                        let l = lock_inner.clone(); let lf = lock_fade_inner.clone();
                                        let _il = ild_inner.clone();
                                        Timeout::new(300, move || { lf.set(false); l.set(false); _il.set(false); }).forget();
                                    }
                                } else {
                                    ris_local.borrow_mut().remove(&sheet_id);
                                    is_saving_inner.set(None);
                                    ild_inner.set(false);
                                    if *lock_inner {
                                        lock_fade_inner.set(true);
                                        let l = lock_inner.clone(); let lf = lock_fade_inner.clone();
                                        let _il = ild_inner.clone();
                                        Timeout::new(300, move || { lf.set(false); l.set(false); _il.set(false); }).forget();
                                    }
                                }
                            });
                            local_save_triggered = true;
                        } else if sheet.category != "__LOCAL__" {
                            if let Some(others_id) = ncid_val {
                                target_folder_id_val = if sheet.category.is_empty() || sheet.category == "OTHERS" { others_id } else { sheet.category.clone() };
                                s_clone_opt = Some(sheet.clone());
                                drive_save_prepared = true;
                            } else {
                                ild_h.set(false); lock_h.set(false); ris_h.borrow_mut().remove(&id); is_saving_h.set(None); return;
                            }
                        }
                    }

                    // local_save_triggered の場合、ris_h は spawn_local 内で後処理する
                    if local_save_triggered { return; }
                    if !drive_save_prepared { ris_h.borrow_mut().remove(&id); is_saving_h.set(None); return; }

                    let s_clone = s_clone_opt.unwrap();
                    *r_s.borrow_mut() = cur_s.clone();
                    s_state.set(cur_s);

                    let s_inner = s_state.clone(); let nc_inner = nc_h.clone();
                    let rs_async = r_s.clone();
                    let ris_inner = ris_h.clone(); let is_saving_inner = is_saving_h.clone(); let ncq_inner = ncq_h.clone();
                    let ild_inner = ild_h.clone();
                    let lock_inner = lock_h.clone();
                    let lock_fade_inner = lock_fade_h.clone();
                    
                    // 手動・自動に関わらず「保存中」状態にする（右下インジケータ用）
                    ris_inner.borrow_mut().insert(id.clone());
                    is_saving_h.set(Some(id.clone()));

                    if is_manual {
                        // 手動保存時のみ画面中央のインジケーターを表示
                        let lmk = lmk_h.clone();
                        let ild = ild_h.clone();
                        let ifo = lock_fade_h.clone(); // フェード制御用
                        lmk.set("saving");
                        ild.set(true);
                        ifo.set(false);
                    }
                    
                    spawn_local(async move {
                         let target_folder_id = target_folder_id_val;
                         let sheet = s_clone;
                         gloo::console::log!(format!("[Leaf-DBG] spawn_local START sheet.id={} drive_id={:?} category={} title={} content.len={}", sheet.id, sheet.drive_id, sheet.category, sheet.title, sheet.content.len()));
                         let _structure = match ensure_directory_structure().await { Ok(res) => {
                             // dedupe でファイルが移動していれば、移動で進んだ modifiedTime を
                             // 各シートの同期時刻へ反映する（誤検知による競合ダイアログの防止）
                             apply_moved_file_stamps(&rs_async, &s_inner).await;
                             res
                         }, Err(_) => {
                             gloo::console::warn!(format!("[Leaf-DBG] ensure_directory_structure FAILED sheet.id={}", sheet.id));
                             ris_inner.borrow_mut().remove(&sheet.id); is_saving_inner.set(None);
                             if *lock_inner {
                                 lock_fade_inner.set(true);
                                 let l = lock_inner.clone(); let lf = lock_fade_inner.clone();
                                 let _il = ild_inner.clone();
                                 Timeout::new(300, move || { lf.set(false); l.set(false); _il.set(false); }).forget();
                             } else { ild_inner.set(false); }
                             return;
                         } };

                         if !sheet.category.is_empty() && sheet.category != "OTHERS" {
                             if let Err(_) = get_file_metadata(&sheet.category).await {
                                 gloo::console::warn!(format!("[Leaf-DBG] category metadata FAILED sheet.id={} category={}", sheet.id, sheet.category));
                                 ris_inner.borrow_mut().remove(&sheet.id); is_saving_inner.set(None);
                                 let mut u_s = (*rs_async.borrow()).clone();
                                 if let Some(si) = u_s.iter_mut().find(|x| x.id == sheet.id) {
                                     si.is_modified = true;
                                     let js = si.to_js();
                                     let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; }
                                 }
                                 *rs_async.borrow_mut() = u_s.clone(); s_inner.set(u_s);
                                 if *lock_inner {
                                     lock_fade_inner.set(true);
                                     let l = lock_inner.clone(); let lf = lock_fade_inner.clone();
                                                                             let _il = ild_inner.clone();
                                                                             Timeout::new(300, move || { lf.set(false); l.set(false); _il.set(false); }).forget();                                 } else { ild_inner.set(false); }
                                 return;
                             }
                         }
                    
                         let fname = sheet.title.clone();
                    
                         if sheet.drive_id.is_none() && sheet.guid.is_none() {
                             if let Ok(existing) = find_file_by_name(&fname, &target_folder_id).await {
                                 if !existing.is_null() && !existing.is_undefined() {
                                     if let Ok(eid) = js_sys::Reflect::get(&existing, &JsValue::from_str("id")) {
                                         if let Some(eid_str) = eid.as_string() {
                                             let mut q = (*ncq_inner).clone();
                                             q.push(NameConflictData { sheet_id: sheet.id.clone(), filename: fname.clone(), folder_id: target_folder_id.clone(), existing_file_id: eid_str });
                                             ncq_inner.set(q); ris_inner.borrow_mut().remove(&sheet.id); is_saving_inner.set(None); ild_inner.set(false); return;
                                         }
                                     }
                                 }
                             }
                         }


                         // 保存前コンフリクトチェック: Driveのファイルが更新されていないか確認
                         if let Some(ref did) = sheet.drive_id {
                             // sheets_ref から最新の sync_ts を取得する。
                             // 同一シートで前段の保存処理が並行で完了している場合、s_clone は
                             // 古い snapshot を持つため、ここで sheets_ref を見て最新値を反映する。
                             // これを怠ると「自分の直前の保存」を「他人の更新」と誤検知する。
                             let latest_sync_ts = rs_async.borrow().iter().find(|s| s.id == sheet.id)
                                 .and_then(|s| s.last_sync_timestamp);
                             // 最後に同期した内容のサイズ（Drive 側と一致すればメタデータ変更のみと判断できる）
                             let latest_synced_size = rs_async.borrow().iter().find(|s| s.id == sheet.id)
                                 .map(|s| s.total_size).unwrap_or(0);
                             if let Some(sync_ts) = latest_sync_ts {
                                 if let Ok(metadata) = get_file_metadata(did).await {
                                     if let Ok(tv) = js_sys::Reflect::get(&metadata, &JsValue::from_str("modifiedTime")) {
                                         if let Some(ts) = tv.as_string() {
                                             let drive_time = crate::drive_interop::parse_date(&ts) as u64;
                                             gloo::console::log!(format!("[Leaf-DBG] Pre-save check: drive_time={} sync_ts={} diff={} ts_str={}", drive_time, sync_ts, drive_time as i64 - sync_ts as i64, ts));
                                             if drive_time > sync_ts + 1000 && extract_drive_size(&metadata) == Some(latest_synced_size) {
                                                 // Drive の内容サイズが最後の同期時と同じ ＝ rename / move 等の
                                                 // メタデータ変更のみ。競合とはみなさず同期時刻だけ追従して保存を続行する
                                                 gloo::console::log!(format!("[Leaf-SYSTEM] Pre-save: drive is newer but same size ({} bytes). Treating as metadata-only change.", latest_synced_size));
                                                 update_sync_timestamp(&rs_async, &s_inner, &sheet.id, drive_time).await;
                                             } else if drive_time > sync_ts + 1000 {
                                                 // Driveの方が新しい → コンフリクトダイアログを表示して保存中断
                                                 gloo::console::warn!(format!("[Leaf-SYSTEM] Pre-save conflict! drive_time({}) > sync_ts({}). Aborting save.", drive_time, sync_ts));
                                                 let mut current_q = (*cq_async).clone();
                                                 if !current_q.iter().any(|c| c.sheet_id == sheet.id) {
                                                     current_q.push(ConflictData {
                                                         sheet_id: sheet.id.clone(), title: fname.clone(), drive_id: did.clone(),
                                                         local_content: sheet.content.clone(), drive_time, time_str: ts, is_missing_on_drive: false,
                                                     });
                                                     cq_async.set(current_q);
                                                 }
                                                 ris_inner.borrow_mut().remove(&sheet.id); is_saving_inner.set(None);
                                                 ifo_async.set(true);
                                                 let ild = ild_inner.clone(); let ifo = ifo_async.clone();
                                                 Timeout::new(300, move || { ild.set(false); ifo.set(false); }).forget();
                                                 return;
                                             }
                                         }
                                     }
                                 }
                             }
                         }

                         let final_content = &sheet.content;
                         gloo::console::log!(format!("[Leaf-DBG] upload_file CALL sheet.id={} fname={} drive_id={:?} content.len={}", sheet.id, fname, sheet.drive_id, final_content.len()));
                         let res = upload_file(&fname, &JsValue::from_str(final_content), &target_folder_id, sheet.drive_id.as_deref()).await;
                         let mut n_did = sheet.drive_id.clone(); let mut stime = sheet.last_sync_timestamp;
                         match res {
                             Ok(rv) => {
                                 if let Ok(iv) = js_sys::Reflect::get(&rv, &JsValue::from_str("id")) { if let Some(is) = iv.as_string() { n_did = Some(is); } }
                                 let mut new_stime_str: Option<String> = None;
                                 if let Ok(tv) = js_sys::Reflect::get(&rv, &JsValue::from_str("modifiedTime")) { if let Some(ts) = tv.as_string() { new_stime_str = Some(ts.clone()); stime = Some(crate::drive_interop::parse_date(&ts) as u64); } }
                                 // PATCH 応答の modifiedTime と直後の GET metadata の modifiedTime が
                                 // 数十秒ずれることがあるため、再取得して権威的な値を sync_ts として保存する
                                 if let Some(ref did) = n_did {
                                     if let Ok(metadata) = get_file_metadata(did).await {
                                         if let Ok(tv) = js_sys::Reflect::get(&metadata, &JsValue::from_str("modifiedTime")) {
                                             if let Some(ts) = tv.as_string() {
                                                 let auth_ts = crate::drive_interop::parse_date(&ts) as u64;
                                                 // 通常 PATCH 応答 ≦ GET の値。GET 側を採用
                                                 if auth_ts >= stime.unwrap_or(0) {
                                                     gloo::console::log!(format!("[Leaf-DBG] Upload sync_ts adjust: patch_resp={:?} authoritative={} ts_str={:?}", new_stime_str, auth_ts, ts));
                                                     new_stime_str = Some(ts);
                                                     stime = Some(auth_ts);
                                                 }
                                             }
                                         }
                                     }
                                 }
                                 // 応答全体のキー一覧を出力（modifiedTime が無い場合の診断用）
                                 let keys: Vec<String> = js_sys::Object::keys(&rv.clone().unchecked_into::<js_sys::Object>()).iter().filter_map(|k| k.as_string()).collect();
                                 gloo::console::log!(format!("[Leaf-DBG] Upload OK: sheet_id={} new_stime={:?} ts_str={:?} response_keys={:?}", sheet.id, stime, new_stime_str, keys));
                                 nc_inner.set(true); // 成功したのでオンラインに
                             },
                             Err(ref e) => {
                                 gloo::console::warn!(format!("[Leaf-DBG] upload_file FAILED sheet.id={} err={:?}", sheet.id, e));
                                 nc_inner.set(false); // 失敗したのでオフライン状態へ
                                 let js = sheet.to_js();
                                 let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; }
                                 let mut u_s = (*rs_async.borrow()).clone();
                                 if let Some(si) = u_s.iter_mut().find(|x| x.id == sheet.id) { si.is_modified = true; }
                                 *rs_async.borrow_mut() = u_s.clone(); s_inner.set(u_s);
                                 ris_inner.borrow_mut().remove(&sheet.id); is_saving_inner.set(None);
                                 if *lock_inner {
                                     lock_fade_inner.set(true);
                                     let l = lock_inner.clone(); let lf = lock_fade_inner.clone();
                                                                             let _il = ild_inner.clone();
                                                                             Timeout::new(300, move || { lf.set(false); l.set(false); _il.set(false); }).forget();                                 } else { ild_inner.set(false); }
                                 return;
                             },
                         }
                         
                         let mut u_s = (*rs_async.borrow()).clone();
                         let final_size = final_content.len() as u64;
                         if let Some(si) = u_s.iter_mut().find(|x| x.id == sheet.id) { 
                             si.drive_id = n_did; si.total_size = final_size; si.loaded_bytes = final_size;
                             if si.content == sheet.content { si.is_modified = false; }
                             si.temp_content = None; si.temp_timestamp = None; si.last_sync_timestamp = stime;
                             let js = si.to_js();
                             let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; }
                         }
                         let is_active = (*r_aid.borrow()).as_ref() == Some(&sheet.id);
                         *rs_async.borrow_mut() = u_s.clone(); s_inner.set(u_s);
                         if is_active {
                             // 保存対象がアクティブシートの場合のみエディタの mode を更新
                             // （非アクティブシートのモードを書き換えると highlight が壊れる）
                             crate::js_interop::set_editor_mode(&fname);
                             set_gutter_status("none");
                         }
                         ris_inner.borrow_mut().remove(&sheet.id); is_saving_inner.set(None);

                         let latest_content = get_editor_content();
                         if let Some(lc) = latest_content.as_string() {
                             if lc != *final_content {
                                 if let Some(cb) = &*osh_async.borrow() {
                                     let cb = cb.clone();
                                     let id_for_retry = sheet.id.clone();
                                     Timeout::new(1000, move || { cb.emit((false, Some(id_for_retry))); }).forget();
                                 }
                             }
                         }

                         if *lock_inner {
                             lock_fade_inner.set(true);
                             let l = lock_inner.clone(); let lf = lock_fade_inner.clone();
                                                                     let _il = ild_inner.clone();
                                                                     Timeout::new(300, move || { lf.set(false); l.set(false); _il.set(false); }).forget();                         } else { ild_inner.set(false); }
                    });
                } else { ild_h.set(false); lock_h.set(false); }
            }).forget();
        })
    };
    *os_handle.borrow_mut() = Some(on_save_cb.clone());

    let on_name_conflict_cfm = {
        let ncq = name_conflict_queue.clone(); let s_state = sheets.clone();
        let rs = sheets_ref.clone(); let os = on_save_cb.clone();
        Callback::from(move |(sel, input_name): (usize, String)| {
            let mut q = (*ncq).clone(); if q.is_empty() { return; }
            let conflict = q.remove(0); let mut us = (*s_state).clone();
            if let Some(s) = us.iter_mut().find(|x| x.id == conflict.sheet_id) {
                match sel {
                    0 => { s.drive_id = Some(conflict.existing_file_id); }
                    1 => { s.guid = Some(generate_uuid()); }
                    2 => { if !input_name.trim().is_empty() { s.title = input_name; s.guid = None; } else { s.guid = Some(generate_uuid()); } }
                    _ => {}
                }
                let js = s.to_js();
                let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { spawn_local(async move { let _ = save_sheet(v).await; }); }
            }
            *rs.borrow_mut() = us.clone(); s_state.set(us); ncq.set(q);
            let os_retry = os.clone(); Timeout::new(100, move || { os_retry.emit((true, None)); }).forget();
        })
    };

    let ncid_for_new_cb = no_category_folder_id.clone();
    let on_new_sheet_cb = {
        let s_state = sheets.clone(); let aid_state = active_sheet_id.clone();
        let sp_state = is_suppressing_changes.clone(); let r_s = sheets_ref.clone();
        let r_aid = active_id_ref.clone();
        let os = on_save_cb.clone();
        let ncid_h = ncid_for_new_cb;
        let ris_h = saving_id_ref.clone();
        let is_creating = is_creating_new.clone();
        let is_ld = is_loading.clone();
        let lmk = loading_message_key.clone();
        let ifo = is_fading_out.clone();
        let atid_new = active_terminal_id.clone();
        let atref_new = active_terminal_ref.clone();
        let ts_new = terminal_split_enabled.clone();
        let ts_ref_new = terminal_split_ref.clone();
        let ssf_new = skip_split_fade.clone();
        let sp_map_new = sheet_project_map.clone();
        let apr_new = active_project_ref.clone();
        Callback::from(move |_| {
            if *is_creating { return; } // 作成中の連打を防止
            // 新しく作るシートは現在のプロジェクトに属させる（未保存でも表示先が決まるように）
            // このコールバックは認証完了時の effect に捕捉され続けるため、
            // UseStateHandle ではなく ref から最新のプロジェクトを読む
            let new_project_id = (*apr_new.borrow()).clone();
            let sp_map_new = sp_map_new.clone();

            let s = s_state.clone(); let aid = aid_state.clone(); let sp = sp_state.clone();
            let rs = r_s.clone();
            let os_cb = os.clone();
            let is_creating_handle = is_creating.clone();
            let is_loading_handle = is_ld.clone();
            let lmk_handle = lmk.clone();
            let ifo_handle = ifo.clone();
            
            let aid_val = (*r_aid.borrow()).clone();
            let mut needs_save = false;
            if let Some(ref id) = aid_val {
                if ris_h.borrow().contains(id) {
                    gloo::console::log!("[Leaf-SYSTEM] Waiting for active sync before new sheet...");
                    let os_retry = os_cb.clone();
                    Timeout::new(200, move || { os_retry.emit((false, None)); }).forget();
                    return;
                }

                let cur_s = (*rs.borrow()).clone();
                if let Some(sheet) = cur_s.iter().find(|x| x.id == *id) {
                    let cur_c_val = get_editor_content();
                    if let Some(cur_c) = cur_c_val.as_string() {
                        if !cur_c.trim().is_empty() && (sheet.is_modified || sheet.content != cur_c) { needs_save = true; }
                    }
                }
            }

            is_creating_handle.set(true);
            if needs_save {
                gloo::console::log!("[Leaf-SYSTEM] Triggering final save before new sheet...");
                lmk_handle.set("saving");
                is_loading_handle.set(true);
                ifo_handle.set(false);
                os_cb.emit((false, None));
            }

            sp.set(true); 
            // 保存が必要な場合は確実にキャプチャされるまで少し待機
            let delay = if needs_save { 150 } else { 0 };
            let ncid_for_new = ncid_h.clone();
            let is_ld_inner = is_loading_handle.clone();
            let ifo_inner = ifo_handle.clone();
            let is_creating_inner = is_creating_handle.clone();
            let atid_new_inner = atid_new.clone();
            let atref_new_inner = atref_new.clone();
            let ts_new_inner = ts_new.clone();
            let ts_ref_new_inner = ts_ref_new.clone();
            let ssf_new_inner = ssf_new.clone();
            Timeout::new(delay, move || {
                clear_local_handle();
                let nid = js_sys::Date::now().to_string();
                let cat_id = (*ncid_for_new).clone().unwrap_or_else(|| "".to_string());
                let ns = Sheet { id: nid.clone(), guid: None, category: cat_id, title: "Untitled.txt".to_string(), content: "".to_string(), is_modified: false, drive_id: None, temp_content: None, temp_timestamp: None, last_sync_timestamp: None, tab_color: generate_random_color(), total_size: 0, loaded_bytes: 0, needs_bom: false, is_preview: false, is_split: false, editor_state: None, preview_scroll_top: 0.0, created_at: Some(js_sys::Date::now() as u64), local_path: None };
                // 未保存のシートは guid が無く設定ファイルに書けないため、実行時の対応表で所属を覚える
                sp_map_new.borrow_mut().insert(nid.clone(), new_project_id.clone());

                let mut current_sheets = (*rs.borrow()).clone();
                current_sheets.push(ns.clone());
                *rs.borrow_mut() = current_sheets.clone();
                s.set(current_sheets);
                // 新シート用のセッションを作成・アクティブ化（aid 切替前に他シートのセッションを汚染しないように）
                crate::js_interop::activate_sheet_session(&nid, "", "Untitled.txt");
                set_gutter_status("unsaved");
                // ターミナルをクリアして新規シートをアクティブに
                atid_new_inner.set(None);
                *atref_new_inner.borrow_mut() = None;
                // スプリット状態をリセット（フェードなし）
                *ssf_new_inner.borrow_mut() = true;
                ts_new_inner.set(false);
                *ts_ref_new_inner.borrow_mut() = false;
                aid.set(Some(nid.clone()));
                
                focus_editor(); 
                let spr = sp.clone(); 
                Timeout::new(500, move || { 
                    spr.set(false); 
                    if *is_ld_inner {
                        ifo_inner.set(true);
                        let is_ld_final = is_ld_inner.clone();
                        let ifo_final = ifo_inner.clone();
                        Timeout::new(300, move || {
                            is_ld_final.set(false);
                            ifo_final.set(false);
                        }).forget();
                    }
                    is_creating_inner.set(false);
                }).forget();

                spawn_local(async move {
                    let js = ns.to_js();
                    let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; }
                });
            }).forget();
        })
    };

    let on_fallback_cfm = {
        let fq = fallback_queue.clone(); let s_state = sheets.clone(); let rs = sheets_ref.clone(); let os = on_save_cb.clone();
        Callback::from(move |_: usize| {
            let mut q = (*fq).clone(); if q.is_empty() { return; }
            let sid = q.remove(0); let mut us = (*s_state).clone();
            if let Some(s) = us.iter_mut().find(|x| x.id == sid) {
                s.category = "OTHERS".to_string();
                let js = s.to_js();
                let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { spawn_local(async move { let _ = save_sheet(v).await; }); }
            }
            *rs.borrow_mut() = us.clone(); s_state.set(us); fq.set(q); os.emit((true, None));
        })
    };

    let on_delete_category_cb = { let pending = pending_delete_category.clone(); Callback::from(move |id: String| { pending.set(Some(id)); }) };

    let on_delete_category_cfm = {
        let pending = pending_delete_category.clone();
        let on_refresh = on_refresh_cats_cb.clone();
        let s_state = sheets.clone(); let rs = sheets_ref.clone(); let ncid_state = no_category_folder_id.clone();
        let cats_state = categories.clone();
        let file_refresh_trigger_h = file_refresh_trigger.clone();
        let is_processing = is_processing_dialog.clone();
        let is_file_list_loading_h = is_file_list_loading.clone();
        Callback::from(move |_: usize| {
            if let Some(tcid) = (*pending).clone() {
                let pending_inner = pending.clone(); let on_refresh_inner = on_refresh.clone();
                let ss = s_state.clone(); let rs_inner = rs.clone(); let ncid_s = ncid_state.clone();
                let cs_inner = cats_state.clone(); let target_cid = tcid.clone();
                let file_refresh_trigger = file_refresh_trigger_h.clone();
                let is_processing_h = is_processing.clone();
                let is_file_list_loading = is_file_list_loading_h.clone();
                
                pending_inner.set(None); is_processing_h.set(true); is_file_list_loading.set(true);

                spawn_local(async move {
                    let structure = match ensure_directory_structure().await { Ok(res) => res, Err(_) => { is_processing_h.set(false); is_file_list_loading.set(false); return; } };
                    let ncid = js_sys::Reflect::get(&structure, &JsValue::from_str("othersId")).unwrap().as_string().unwrap();
                    ncid_s.set(Some(ncid.clone()));

                    let mut us = (*rs_inner.borrow()).clone();
                    let mut changed = false;
                    for s in us.iter_mut() { if s.category == target_cid { s.category = ncid.clone(); changed = true; } }
                    if changed {
                        *rs_inner.borrow_mut() = us.clone(); ss.set(us.clone());
                        let ser = serde_wasm_bindgen::Serializer::json_compatible();
                        for s in us.iter() { let js = s.to_js(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; } }
                    }

                    if let Ok(fr) = list_files(&target_cid, None).await {
                        if let Ok(fv) = js_sys::Reflect::get(&fr, &JsValue::from_str("files")) {
                            let fa = js_sys::Array::from(&fv);
                            for i in 0..fa.length() {
                                let fm = fa.get(i); let fid = js_sys::Reflect::get(&fm, &JsValue::from_str("id")).unwrap().as_string().unwrap();
                                if let Ok(rv) = move_file(&fid, &target_cid, &ncid).await {
                                    // 開いているシートなら、移動で進んだ modifiedTime を同期時刻へ反映する
                                    if let Some(ts) = extract_modified_time(&rv) {
                                        let target_sheet_id = rs_inner.borrow().iter()
                                            .find(|x| x.drive_id.as_deref() == Some(fid.as_str()))
                                            .map(|x| x.id.clone());
                                        if let Some(sid) = target_sheet_id {
                                            update_sync_timestamp(&rs_inner, &ss, &sid, ts).await;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    let _ = delete_file(&target_cid).await;

                    let trigger_handle = file_refresh_trigger.clone();
                    let cs_inner_final = cs_inner.clone();
                    let target_cid_final = target_cid.clone();
                    let is_proc_final = is_processing_h.clone();
                    Timeout::new(10, move || {
                        let mut current_cats = (*cs_inner_final).clone();
                        current_cats.retain(|c| c.id != target_cid_final);
                        cs_inner_final.set(current_cats);
                        on_refresh_inner.emit(());
                        trigger_handle.set(*trigger_handle + 1);
                        is_proc_final.set(false);
                        is_file_list_loading.set(false);
                    }).forget();
                });
            }
        })
    };

    let on_rename_category_cb = {
        let il = is_loading.clone(); let ifo = is_fading_out.clone();
        let lmk = loading_message_key.clone(); let on_refresh = on_refresh_cats_cb.clone();
        Callback::from(move |(id, new_name): (String, String)| {
            let il_inner = il.clone(); let ifo_inner = ifo.clone();
            let lmk_inner = lmk.clone(); let on_refresh_inner = on_refresh.clone();
            lmk_inner.set("synchronizing"); il_inner.set(true); ifo_inner.set(false);
            spawn_local(async move {
                if let Ok(_) = crate::drive_interop::rename_folder(&id, &new_name).await { on_refresh_inner.emit(()); }
                ifo_inner.set(true); 
                let ifo_final = ifo_inner.clone();
                Timeout::new(300, move || { il_inner.set(false); ifo_final.set(false); }).forget();
            });
        })
    };

    let on_conf_cfm = {
        let cq = conflict_queue.clone(); let ss = sheets.clone(); let il = is_loading.clone();
        let ifo = is_fading_out.clone(); let ncid = no_category_folder_id.clone();
        let aid = active_sheet_id.clone();
        let lmk = loading_message_key.clone();
        let osa = os_handle.clone();
        let timer_h = auto_save_timer.clone();
        Callback::from(move |sel: usize| {
            let mut q = (*cq).clone(); if q.is_empty() { return; } let conf = q.remove(0);
            let ss_inner = ss.clone(); let qs = cq.clone(); let ifod = ifo.clone();
            let fid_opt = ncid.as_ref().map(|s| s.clone()); let _aid_v = (*aid).clone();
            let aid_inner = aid.clone(); let ild_final = il.clone();
            let lmk_inner = lmk.clone();
            let osa_inner = osa.clone();
            let timer_inner = timer_h.clone();

            lmk_inner.set("synchronizing");
            ild_final.set(true); 
            ifod.set(false);

            spawn_local(async move {
                let mut us = (*ss_inner).clone(); let mut deleted = false;
                if let Some(pos) = us.iter().position(|x| x.id == conf.sheet_id) {
                    let s = &mut us[pos];
                    match sel {
                        0 => { // Googleドライブのデータを読み込む
                            if let Ok(dv) = download_file(&conf.drive_id, None, None).await { 
                                let decoder = js_sys::Reflect::get(&web_sys::window().unwrap(), &JsValue::from_str("TextDecoder")).unwrap();
                                let decoder_instance = js_sys::Reflect::construct(&decoder.into(), &js_sys::Array::of1(&JsValue::from_str("utf-8"))).unwrap();
                                let decode_fn = js_sys::Reflect::get(&decoder_instance, &JsValue::from_str("decode")).unwrap();
                                let t = js_sys::Reflect::apply(&decode_fn.into(), &decoder_instance, &js_sys::Array::of1(&dv)).unwrap().as_string().unwrap_or_default();
                                let t_len = t.len() as u64;
                                s.content = t.clone(); s.temp_content = None; s.temp_timestamp = None; s.last_sync_timestamp = Some(conf.drive_time); s.is_modified = false; s.loaded_bytes = t_len; s.total_size = t_len; crate::js_interop::update_sheet_content_external(&s.id, &t);
                            }
                        },
                        1 => { // 編集中のデータを上書き
                            if let Some(fid) = fid_opt { 
                                let did = if conf.is_missing_on_drive { None } else { Some(conf.drive_id.as_str()) };
                                if let Ok(rv) = upload_file(&format!("{}.txt", s.guid.as_ref().unwrap_or(&generate_uuid())), &JsValue::from_str(&s.content), &fid, did).await {
                                    if let Ok(iv) = js_sys::Reflect::get(&rv, &JsValue::from_str("id")) { if let Some(is) = iv.as_string() { s.drive_id = Some(is); } }
                                    if let Ok(tv) = js_sys::Reflect::get(&rv, &JsValue::from_str("modifiedTime")) { if let Some(ts) = tv.as_string() { s.last_sync_timestamp = Some(crate::drive_interop::parse_date(&ts) as u64); } }
                                    s.temp_content = None; s.temp_timestamp = None; s.is_modified = false; 
                                }
                            } 
                        },
                        2 => { // 別ファイルとして保存
                            if let Some(fid) = fid_opt { 
                                let ng = generate_uuid(); 
                                if let Ok(rv) = upload_file(&format!("{}.txt", ng), &JsValue::from_str(&s.content), &fid, None).await {
                                    if let Ok(iv) = js_sys::Reflect::get(&rv, &JsValue::from_str("id")) { if let Some(is) = iv.as_string() { s.drive_id = Some(is); } }
                                    if let Ok(tv) = js_sys::Reflect::get(&rv, &JsValue::from_str("modifiedTime")) { if let Some(ts) = tv.as_string() { s.last_sync_timestamp = Some(crate::drive_interop::parse_date(&ts) as u64); } }
                                    s.guid = Some(ng); s.temp_content = None; s.temp_timestamp = None; s.is_modified = false; s.tab_color = generate_random_color(); 
                                }
                            } 
                        },
                        3 => { let _ = crate::db_interop::delete_sheet(&s.id).await; us.remove(pos); deleted = true; },
                        _ => {}
                    }
                    if !deleted {
                        let ds = &us[pos];
                        let js = ds.to_js();
                        let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; }
                    }
                }
                if us.is_empty() {
                    let nid = js_sys::Date::now().to_string();
                    let ns = Sheet { id: nid.clone(), guid: None, category: "".to_string(), title: "Untitled 1.txt".to_string(), content: "".to_string(), is_modified: false, drive_id: None, temp_content: None, temp_timestamp: None, last_sync_timestamp: None, tab_color: generate_random_color(), total_size: 0, loaded_bytes: 0, needs_bom: false, is_preview: false, is_split: false, editor_state: None, preview_scroll_top: 0.0, created_at: Some(js_sys::Date::now() as u64), local_path: None };
                    us.push(ns.clone());
                    crate::js_interop::activate_sheet_session(&nid, "", "Untitled 1.txt");
                    aid_inner.set(Some(nid.clone())); focus_editor();
                    let js = ns.to_js();
                    let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; }
                } else if deleted { let nid = us.last().unwrap().id.clone(); aid_inner.set(Some(nid)); }
                ss_inner.set(us.clone()); qs.set(q.clone());

                // 処理完了後の後始末
                if q.is_empty() {
                    ifod.set(true);
                    let ild = ild_final.clone(); let aid = aid_inner.clone(); let u_final = us.clone();
                    let ifo_inner = ifod.clone();
                    let osa = osa_inner.clone();
                    let timer = timer_inner.clone();
                    Timeout::new(350, move || {
                        ild.set(false); ifo_inner.set(false);
                        if let Some(id) = (*aid).clone() {
                            if let Some(s) = u_final.iter().find(|x| x.id == id) {
                                crate::js_interop::activate_sheet_session(&id, &s.content, &s.title);
                                let mode = if s.category == "__LOCAL__" { "local" } else if s.category.is_empty() { if s.title.starts_with("Untitled.txt") { "unsaved" } else { "local" } } else if s.drive_id.is_none() && s.guid.is_none() { "unsaved" } else { "none" };
                                set_gutter_status(mode);
                            }
                        }
                        focus_editor();
                        
                        // 自動保存の監視を再開（3秒後にチェック）
                        if let Some(osa_cb) = (*osa.borrow()).as_ref() {
                            let osa_cb = osa_cb.clone();
                            timer.set(Some(Timeout::new(3000, move || { osa_cb.emit((false, None)); })));
                        }
                    }).forget(); 
                }
            });
        })
    };

    let on_file_sel_cb = {
        let aid = active_sheet_id.clone(); let iv = is_file_open_dialog_visible.clone();
        let ss = sheets.clone(); let il = is_loading.clone(); let ifo = is_fading_out.clone();
        let rs = sheets_ref.clone(); let sp = is_suppressing_changes.clone();
        let os = on_save_cb.clone();
        let lmk = loading_message_key.clone();
        let ts_sel = terminal_split_enabled.clone();
        let ts_ref_sel = terminal_split_ref.clone();
        let ssf_sel = skip_split_fade.clone();
        let atid_fo = active_terminal_id.clone();
        let atref_fo = active_terminal_ref.clone();
        let ts_map_fo = terminal_split_map.clone();
        let tse_fo = terminal_split_edit_mode.clone();
        let tse_ref_fo = terminal_split_edit_ref.clone();
        let spid_fo = split_pane_sheet_id.clone();
        let spid_ref_fo = split_pane_sheet_id_ref.clone();
        let ip_sel = is_preview_visible.clone();
        let pop_sel = preview_overlay_opacity.clone();
        let ws_sel = workspace.clone();
        let ps_sel = project_store.clone();
        let folder_sel = (*leaf_data_folder_id).clone();
        Callback::from(move |(did, title, cat_id): (String, String, String)| {
            // アクティブシートに未保存変更があれば、aid 切替前に Drive 保存を発火
            // （on_save_cb は override_id 付きで切替元シートを sheets_ref から読んで保存）
            let aid_val = (*aid).clone();
            let mut save_target_id: Option<String> = None;
            if let Some(id) = aid_val.clone() {
                let cur_s = (*rs.borrow()).clone();
                if let Some(sheet) = cur_s.iter().find(|x| x.id == id) {
                    let cur_c_val = get_editor_content();
                    if let Some(cur_c) = cur_c_val.as_string() { if !cur_c.trim().is_empty() && (sheet.is_modified || sheet.content != cur_c) { save_target_id = Some(id); } }
                }
            }
            if let Some(target_id) = save_target_id { os.emit((false, Some(target_id))); }

            // 既に同じdrive_idのシートが開かれている場合はそのシートをアクティブにして終了
            {
                let cur_s = (*rs.borrow()).clone();
                if let Some(existing) = cur_s.iter().find(|s| s.drive_id.as_ref() == Some(&did)) {
                    let existing_id = existing.id.clone();
                    // 既に別の開いているプロジェクトに属している場合は、
                    // 二重に持たせず、そのプロジェクトへ切り替える
                    let keys = sheet_project_keys_of(existing);
                    let owner = ws_sel.owner_of(&keys, &ps_sel).map(|s| s.to_string());
                    match owner {
                        Some(pid) if pid != ws_sel.active() => {
                            let mut next_ws = (*ws_sel).clone();
                            if next_ws.switch(&pid) {
                                persist_workspace(&next_ws);
                                ws_sel.set(next_ws);
                            }
                        }
                        // どのプロジェクトにも属していなければ現在のプロジェクトへ追加する
                        None => attach_sheet_to_project(
                            &ps_sel,
                            ws_sel.active(),
                            &crate::tabs::guid_from_drive_name(&existing.title),
                            &existing.content,
                            &existing.title,
                            folder_sel.clone(),
                        ),
                        _ => {}
                    }
                    iv.set(false); // ファイル選択ダイアログを閉じる
                    crate::js_interop::activate_sheet_session(&existing_id, &existing.content, &existing.title);
                    let is_same_as_active = (*aid).as_deref() == Some(existing_id.as_str());
                    let tsh = TerminalSplitHandles {
                        ts_state: ts_sel.clone(), ts_ref: ts_ref_sel.clone(),
                        tse_state: tse_fo.clone(), tse_ref: tse_ref_fo.clone(),
                        sps_state: spid_fo.clone(), sps_ref: spid_ref_fo.clone(),
                        skip_fade: ssf_sel.clone(), map: ts_map_fo.clone(),
                    };
                    // ターミナル（スプリット含む）から開いた場合はコンテキストを抜けて
                    // 開くシート本来の表示モードへ戻す
                    let left_terminal = leave_terminal_for_sheet(
                        &tsh, &atid_fo, &atref_fo, &rs, Some(existing_id.as_str()), &ip_sel, &pop_sel,
                    );
                    aid.set(Some(existing_id.clone()));
                    // 別シートへ切り替えた場合のみ、そのシートの表示モード（編集／プレビュー／スプリット）
                    // に画面を合わせる。アクティブシート自身の再選択では現在の表示をそのまま維持する。
                    if !is_same_as_active && !left_terminal {
                        restore_sheet_view_mode(&tsh, &rs, Some(existing_id.as_str()), &ip_sel, &pop_sel);
                    }
                    focus_editor();
                    return;
                }
            }

            iv.set(false); lmk.set("synchronizing"); il.set(true); ifo.set(false); sp.set(true);
            // ターミナルがアクティブな場合、スプリット状態をts_mapに保存してターミナルコンテキストを抜ける
            let prev_tid = atref_fo.borrow().clone();
            if let Some(tid) = prev_tid {
                let ts_val = *ts_ref_sel.borrow();
                let tse_val = *tse_ref_fo.borrow();
                let spid_val = spid_ref_fo.borrow().clone();
                ts_map_fo.borrow_mut().insert(tid, (ts_val, tse_val, spid_val));
                atid_fo.set(None);
                *atref_fo.borrow_mut() = None;
                *tse_ref_fo.borrow_mut() = false;
                tse_fo.set(false);
                spid_fo.set(None);
                *spid_ref_fo.borrow_mut() = None;
            }

            let ss_inner = ss.clone(); let aid_inner = aid.clone(); let sp_inner = sp.clone();
            let il_inner = il.clone(); let ifo_inner = ifo.clone(); let rs_inner = rs.clone();
            let ts_sel_inner = ts_sel.clone();
            let ts_ref_sel_inner = ts_ref_sel.clone();
            let ssf_sel_inner = ssf_sel.clone();
            let ip_sel_inner = ip_sel.clone();
            let pop_sel_inner = pop_sel.clone();
            let ws_sel_inner = ws_sel.clone();
            let ps_sel_inner = ps_sel.clone();
            let folder_sel_inner = folder_sel.clone();
            spawn_local(async move {
                if let Ok(cv) = download_file(&did, None, None).await {
                    let bytes = js_sys::Uint8Array::new(&cv).to_vec();
                    let has_bom = has_utf8_bom(&bytes);
                    let decoder = js_sys::Reflect::get(&web_sys::window().unwrap(), &JsValue::from_str("TextDecoder")).unwrap();
                    let decoder_instance = js_sys::Reflect::construct(&decoder.into(), &js_sys::Array::of1(&JsValue::from_str("utf-8"))).unwrap();
                    let decode_fn = js_sys::Reflect::get(&decoder_instance, &JsValue::from_str("decode")).unwrap();
                    let c = js_sys::Reflect::apply(&decode_fn.into(), &decoder_instance, &js_sys::Array::of1(&cv)).unwrap().as_string().unwrap_or_default();
                    // デコード後に残った先頭BOM(U+FEFF)を除去（多重BOMファイルも確実にクリーン化）
                    let c = c.trim_start_matches('\u{feff}').to_string();
                    let c_len = c.len() as u64;
                    
                    // DriveのmodifiedTimeを取得して正確なタイムスタンプを使用
                    let sync_ts = if let Ok(meta) = get_file_metadata(&did).await {
                        if let Ok(tv) = js_sys::Reflect::get(&meta, &JsValue::from_str("modifiedTime")) {
                            tv.as_string().map(|ts| crate::drive_interop::parse_date(&ts) as u64)
                        } else { None }
                    } else { None };

                    let mut cs = (*rs_inner.borrow()).clone();
                    let tidx = if cs.len() == 1 && cs[0].drive_id.is_none() && cs[0].content.is_empty() { Some(0) } else { None };
                    // 既に同じdrive_idのシートが開かれている場合はそのタブを更新
                    let existing_idx = cs.iter().position(|s| s.drive_id.as_ref() == Some(&did));
                    let guid = if title.ends_with(".txt") { Some(title.replace(".txt", "")) } else { Some(title.clone()) };
                    let nid = if let Some(idx) = tidx { cs[idx].id.clone() } else if let Some(idx) = existing_idx { cs[idx].id.clone() } else { js_sys::Date::now().to_string() };
                    let title_lc = title.to_lowercase();
                    let is_md_default_preview = title_lc.ends_with(".md") || title_lc.ends_with(".markdown");
                    let ns = Sheet { id: nid.clone(), guid: guid.clone(), category: cat_id.clone(), title: title.clone(), content: c.clone(), is_modified: false, drive_id: Some(did.clone()), temp_content: None, temp_timestamp: None, last_sync_timestamp: sync_ts, tab_color: if let Some(idx) = tidx { cs[idx].tab_color.clone() } else if let Some(idx) = existing_idx { cs[idx].tab_color.clone() } else { generate_random_color() }, total_size: c_len, loaded_bytes: c_len, needs_bom: has_bom, is_preview: is_md_default_preview, is_split: false, editor_state: None, preview_scroll_top: 0.0, created_at: None, local_path: None };
                    let was_replaced = tidx.is_some() || existing_idx.is_some();
                    if let Some(idx) = tidx { cs[idx] = ns.clone(); } else if let Some(idx) = existing_idx { cs[idx] = ns.clone(); } else { cs.push(ns.clone()); }
                    *rs_inner.borrow_mut() = cs.clone(); ss_inner.set(cs);
                    // シートを置換した場合は古いセッション（旧 content 持ち）を破棄して新しい content で作り直す
                    if was_replaced { crate::js_interop::destroy_sheet_session(&nid); }
                    // 新シート用のセッションを作成・アクティブ化（aid 切替前に行う事で他シートのセッションを汚染しない）
                    crate::js_interop::activate_sheet_session(&nid, &c, &title);
                    set_gutter_status("none");
                    // 開いたシートは現在のプロジェクトに所属させる
                    attach_sheet_to_project(
                        &ps_sel_inner,
                        ws_sel_inner.active(),
                        &crate::tabs::guid_from_drive_name(&title),
                        &c,
                        &title,
                        folder_sel_inner.clone(),
                    );
                    aid_inner.set(Some(nid.clone()));
                    // 開いたシートの表示モード（.md はプレビュー、それ以外は編集）に画面を合わせる
                    apply_preview_visibility(&ip_sel_inner, &pop_sel_inner, is_md_default_preview);
                    // スプリット状態をリセット（フェードなし）
                    *ssf_sel_inner.borrow_mut() = true;
                    ts_sel_inner.set(false);
                    *ts_ref_sel_inner.borrow_mut() = false;
                    focus_editor();
                    let js = ns.to_js();
                    let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; }
                    Timeout::new(50, move || {
                        ifo_inner.set(true); let ifo_final = ifo_inner.clone();
                        Timeout::new(300, move || { il_inner.set(false); sp_inner.set(false); ifo_final.set(false); }).forget();
                    }).forget();
                } else { il_inner.set(false); sp_inner.set(false); }
            });
        })
    };

    let on_delete_file_cb = {
        let s_state = sheets.clone(); let rs = sheets_ref.clone();
        Callback::from(move |(drive_id, _filename): (String, String)| {
            let rs_inner = rs.clone(); let ss = s_state.clone(); let d_id = drive_id.clone();
            spawn_local(async move {
                let mut us = (*rs_inner.borrow()).clone();
                if let Some(sheet) = us.iter_mut().find(|s| s.drive_id.as_ref() == Some(&d_id)) {
                    sheet.drive_id = None; 
                    let new_guid = generate_uuid(); 
                    let original_ext = sheet.title.split('.').last().unwrap_or("txt").to_lowercase();
                    let is_supported = SUPPORTED_EXTENSIONS.iter().any(|(ext, _)| *ext == original_ext);
                    let final_ext = if is_supported { original_ext } else { "txt".to_string() };
                    
                    sheet.guid = Some(new_guid.clone()); 
                    sheet.title = format!("{}.{}", new_guid, final_ext); 
                    sheet.is_modified = true; 
                    set_gutter_status("unsaved");
                    let js = sheet.to_js(); let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; }
                }
                *rs_inner.borrow_mut() = us.clone(); ss.set(us); let _ = delete_file(&d_id).await;
            });
        })
    };

    let on_move_file_cb = {
        let s_state = sheets.clone(); let rs = sheets_ref.clone();
        Callback::from(move |(drive_id, new_category_id, modified_time): (String, String, Option<String>)| {
            let mut us = (*rs.borrow()).clone();
            if let Some(sheet) = us.iter_mut().find(|s| s.drive_id.as_ref() == Some(&drive_id)) {
                sheet.category = new_category_id;
                // 移動で Drive の modifiedTime が進むため同期時刻も追従させる
                if let Some(ref ts) = modified_time {
                    sheet.last_sync_timestamp = Some(crate::drive_interop::parse_date(ts) as u64);
                }
                let js = sheet.to_js();
                let ser = serde_wasm_bindgen::Serializer::json_compatible(); 
                if let Ok(v) = js.serialize(&ser) { spawn_local(async move { let _ = save_sheet(v).await; }); }
            }
            *rs.borrow_mut() = us.clone(); s_state.set(us);
        })
    };

    // ファイル一覧ダイアログからのリネーム（拡張子変更）を開いているシートへ反映する
    let on_rename_file_cb = {
        let s_state = sheets.clone(); let rs = sheets_ref.clone(); let aid_ref = active_id_ref.clone();
        Callback::from(move |(drive_id, new_name, modified_time): (String, String, Option<String>)| {
            let mut us = (*rs.borrow()).clone();
            let mut renamed_id: Option<String> = None;
            if let Some(sheet) = us.iter_mut().find(|s| s.drive_id.as_ref() == Some(&drive_id)) {
                sheet.title = new_name.clone();
                // リネームで Drive の modifiedTime が進むため同期時刻も追従させる
                if let Some(ref ts) = modified_time {
                    sheet.last_sync_timestamp = Some(crate::drive_interop::parse_date(ts) as u64);
                }
                renamed_id = Some(sheet.id.clone());
                let js = sheet.to_js();
                let ser = serde_wasm_bindgen::Serializer::json_compatible();
                if let Ok(v) = js.serialize(&ser) { spawn_local(async move { let _ = save_sheet(v).await; }); }
            }
            *rs.borrow_mut() = us.clone(); s_state.set(us);
            // アクティブシートなら editor のシンタックスモードも更新
            if renamed_id.is_some() && *aid_ref.borrow() == renamed_id {
                crate::js_interop::set_editor_mode(&new_name);
            }
        })
    };

    let lock_for_import = is_import_lock.clone();
    let il_for_import = is_loading.clone();
    let ifo_for_import = is_fading_out.clone();
    let lock_fade_for_import = is_import_fading_out.clone();
    let lmk_for_import = loading_message_key.clone();
    let on_import_cb = {
        let s_state = sheets.clone(); let aid_state = active_sheet_id.clone();
        let sp_state = is_suppressing_changes.clone(); let r_s = sheets_ref.clone();
        let lock_h = lock_for_import; let il_h = il_for_import; let ifo_h = ifo_for_import;
        let lock_fade_h = lock_fade_for_import; let lmk_h = lmk_for_import;
        let os = on_save_cb.clone();
        let ts_imp = terminal_split_enabled.clone();
        let ts_ref_imp = terminal_split_ref.clone();
        let ssf_imp = skip_split_fade.clone();
        let atid_imp = active_terminal_id.clone();
        let atref_imp = active_terminal_ref.clone();
        let ts_map_imp = terminal_split_map.clone();
        let tse_imp = terminal_split_edit_mode.clone();
        let tse_ref_imp = terminal_split_edit_ref.clone();
        let spid_imp = split_pane_sheet_id.clone();
        let spid_ref_imp = split_pane_sheet_id_ref.clone();
        let ip_imp = is_preview_visible.clone();
        let pop_imp = preview_overlay_opacity.clone();
        let r_aid_imp = active_id_ref.clone();
        let local_op_imp = queue_local_file_op.clone();
        let sp_map_imp = sheet_project_map.clone();
        let apref_imp = active_project_ref.clone();
        Callback::from(move |_| {
            let tsh_imp = TerminalSplitHandles {
                ts_state: ts_imp.clone(), ts_ref: ts_ref_imp.clone(),
                tse_state: tse_imp.clone(), tse_ref: tse_ref_imp.clone(),
                sps_state: spid_imp.clone(), sps_ref: spid_ref_imp.clone(),
                skip_fade: ssf_imp.clone(), map: ts_map_imp.clone(),
            };
            // このコールバックはキーハンドラに保持されるため、UseStateHandle の値は
            // 古い可能性がある。アクティブなシートは常に RefCell から最新を読む。
            // （古い ID を使うと、既に閉じたシートを対象に表示モードを復元しようとして
            //   プレビュー状態が解除されてしまう）
            let aid_val = (*r_aid_imp.borrow()).clone();
            // ターミナルがアクティブな場合、スプリット状態をts_mapに保存してターミナルコンテキストを抜け、
            // 直前のシート本来の表示モード（編集／プレビュー／スプリット）へ戻す。
            // （ファイルダイアログをキャンセルしてもスプリット表示に化けないようにする）
            leave_terminal_for_sheet(
                &tsh_imp, &atid_imp, &atref_imp, &r_s, aid_val.as_deref(), &ip_imp, &pop_imp,
            );
            let mut save_target_id: Option<String> = None;
            if let Some(id) = aid_val.clone() {
                let cur_s = (*r_s.borrow()).clone();
                if let Some(sheet) = cur_s.iter().find(|x| x.id == id) {
                    let cur_c_val = get_editor_content();
                    if let Some(cur_c) = cur_c_val.as_string() { if !cur_c.trim().is_empty() && (sheet.is_modified || sheet.content != cur_c) { save_target_id = Some(id); } }
                }
            }
            if let Some(target_id) = save_target_id { os.emit((false, Some(target_id))); }

            let s_state_c = s_state.clone(); let aid_state_c = aid_state.clone();
            let sp_state_c = sp_state.clone(); let r_s_c = r_s.clone();
            let lock_cb = lock_h.clone(); let il_cb = il_h.clone(); let ifo_cb = ifo_h.clone();
            let lock_fade_cb = lock_fade_h.clone(); let lmk_cb = lmk_h.clone();
            let ts_imp_c = ts_imp.clone();
            let ts_ref_imp_c = ts_ref_imp.clone();
            let ssf_imp_c = ssf_imp.clone();
            let ip_imp_c = ip_imp.clone();
            let pop_imp_c = pop_imp.clone();
            let tsh_imp_c = tsh_imp.clone();
            let local_op_c = local_op_imp.clone();
            let sp_map_c = sp_map_imp.clone();
            let project_id_c = apref_imp.borrow().clone();
            spawn_local(async move {
                let res = open_local_file().await; if res.is_null() || res.is_undefined() { return; }

                let content_val = js_sys::Reflect::get(&res, &JsValue::from_str("content")).ok().and_then(|v| v.as_string());
                let bytes_val = js_sys::Reflect::get(&res, &JsValue::from_str("bytes")).ok();
                let name_val = js_sys::Reflect::get(&res, &JsValue::from_str("name")).ok().and_then(|v| v.as_string());
                let path_val = js_sys::Reflect::get(&res, &JsValue::from_str("path")).ok().and_then(|v| v.as_string());

                // デスクトップ版でパスのあるファイルは、今のプロジェクトに追加する
                // （このマシンでだけ復元する。docs/PROJECT_LOCAL_FILES_SPEC.md）
                let register_local = |id: &str| {
                    if let Some(path) = path_val.as_ref().filter(|p| !p.is_empty()) {
                        sp_map_c.borrow_mut().insert(id.to_string(), project_id_c.clone());
                        local_op_c(LocalFileOp::Open { project_id: project_id_c.clone(), path: path.clone() });
                    }
                };
                // 既に同じファイルのローカルシートが開かれていればそのタブをアクティブにして終了
                // （パスが同じもの → パスを失ったタブのうちファイル名が同じもの、の順に探す）
                if let Some(ref name) = name_val {
                    let cur_s = (*r_s_c.borrow()).clone();
                    let key = path_val.clone().filter(|p| !p.is_empty()).unwrap_or_else(|| name.clone());
                    let found = crate::tabs::find_local_tab(&local_tabs_of(&cur_s), &key);
                    if let Some(existing) = found.and_then(|id| cur_s.iter().find(|s| s.id == id)) {
                        let existing_id = existing.id.clone();
                        if existing.local_path.is_none() && path_val.is_some() {
                            let mut us = cur_s.clone();
                            if let Some(s) = us.iter_mut().find(|s| s.id == existing_id) { s.local_path = path_val.clone(); }
                            *r_s_c.borrow_mut() = us.clone(); s_state_c.set(us);
                        }
                        register_local(&existing_id);
                        crate::js_interop::activate_sheet_session(&existing_id, &existing.content, &existing.title);
                        // 開くシート本来の表示モード（編集／プレビュー／スプリット）へ合わせる
                        restore_sheet_view_mode(&tsh_imp_c, &r_s_c, Some(existing_id.as_str()), &ip_imp_c, &pop_imp_c);
                        aid_state_c.set(Some(existing_id));
                        set_gutter_status("local");
                        focus_editor();
                        lock_cb.set(false);
                        il_cb.set(false);
                        return;
                    }
                }

                if let (Some(name), Some(content), Some(bytes_js)) = (name_val, content_val, bytes_val) {
                    let bytes = js_sys::Uint8Array::new(&bytes_js).to_vec();
                    let has_bom = has_utf8_bom(&bytes);
                    // デコード後に残った先頭BOM(U+FEFF)を除去（多重BOMファイルも確実にクリーン化）
                    let content = content.trim_start_matches('\u{feff}').to_string();

                    lmk_cb.set("synchronizing"); ifo_cb.set(false); lock_fade_cb.set(false); il_cb.set(true); lock_cb.set(true);
                    let nid = js_sys::Date::now().to_string();
                    let name_lc = name.to_lowercase();
                    let is_md_default_preview = name_lc.ends_with(".md") || name_lc.ends_with(".markdown");
                    register_local(&nid);
                    let ns = Sheet { id: nid.clone(), guid: None, category: "__LOCAL__".to_string(), title: name.clone(), content: content.clone(), is_modified: false, drive_id: None, temp_content: None, temp_timestamp: None, last_sync_timestamp: None, tab_color: generate_random_color(), total_size: content.len() as u64, loaded_bytes: content.len() as u64, needs_bom: has_bom, is_preview: is_md_default_preview, is_split: false, editor_state: None, preview_scroll_top: 0.0, created_at: Some(js_sys::Date::now() as u64), local_path: path_val.clone() };
                    sp_state_c.set(true);
                    let mut current = (*r_s_c.borrow()).clone();
                    // 未保存の新規シート1枚のみなら置換、それ以外はpush
                    if current.len() == 1 && current[0].drive_id.is_none() && current[0].content.is_empty() {
                        current[0] = ns.clone();
                    } else {
                        current.push(ns.clone());
                    }
                    *r_s_c.borrow_mut() = current.clone(); s_state_c.set(current);
                    // スプリット状態をリセット（フェードなし）
                    *ssf_imp_c.borrow_mut() = true;
                    ts_imp_c.set(false);
                    *ts_ref_imp_c.borrow_mut() = false;
                    // 新シート用のセッションを作成・アクティブ化（aid 切替前に他シートのセッションを汚染しないように）
                    crate::js_interop::activate_sheet_session(&nid, &content, &name);
                    set_gutter_status("local");
                    aid_state_c.set(Some(nid.clone()));
                    // 開いたファイルの表示モード（.md はプレビュー、それ以外は編集）に画面を合わせる
                    apply_preview_visibility(&ip_imp_c, &pop_imp_c, is_md_default_preview);
                    let js = ns.to_js(); let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; }
                    Timeout::new(100, move || {
                        lock_fade_cb.set(true); let l = lock_cb.clone(); let lf = lock_fade_cb.clone(); let il = il_cb.clone(); let sp = sp_state_c.clone();
                        Timeout::new(300, move || { lf.set(false); l.set(false); il.set(false); sp.set(false); }).forget();
                    }).forget();
                } else { il_cb.set(false); lock_cb.set(false); }
            });
        })
    };

    let on_change_category_cb = {
        let s_state = sheets.clone(); let aid_state = active_sheet_id.clone();
        let ncid = no_category_folder_id.clone(); let il = is_loading.clone();
        let ifo = is_fading_out.clone(); let lmk = loading_message_key.clone();
        let r_s = sheets_ref.clone(); let os = on_save_cb.clone();
        Callback::from(move |new_cat_id: String| {
            let aid = (*aid_state).clone();
            if let Some(id) = aid {
                let current_sheets = (*s_state).clone();
                if let Some(pos) = current_sheets.iter().position(|s| s.id == id) {
                    let mut sheet = current_sheets[pos].clone();
                    let mut old_cat_id = sheet.category.clone();
                    let file_id_opt = sheet.drive_id.clone();
                    if old_cat_id == "OTHERS" { if let Some(real_id) = (*ncid).clone() { old_cat_id = real_id; } }
                    if old_cat_id == new_cat_id { return; }
                    
                    let s_state_inner = s_state.clone(); let il_inner = il.clone(); let ifo_inner = ifo.clone();
                    let lmk_inner = lmk.clone(); let r_s_inner = r_s.clone(); let os_inner = os.clone();

                    if (old_cat_id == "__LOCAL__" || old_cat_id.is_empty()) && !new_cat_id.is_empty() && new_cat_id != "__LOCAL__" {
                        set_gutter_status("none"); 
                        let guid = generate_uuid(); 
                        let original_ext = sheet.title.split('.').last().unwrap_or("txt").to_lowercase();
                        // フッターの拡張子リストに基づいて判定
                        let is_supported = SUPPORTED_EXTENSIONS.iter().any(|(ext, _)| *ext == original_ext);
                        let final_ext = if is_supported { original_ext } else { "txt".to_string() };
                        
                        sheet.guid = Some(guid.clone()); 
                        sheet.title = format!("{}.{}", guid, final_ext); 
                        sheet.needs_bom = false;
                        clear_local_handle();
                        sheet.category = new_cat_id;
                        let mut us = current_sheets; us[pos] = sheet; *r_s_inner.borrow_mut() = us.clone(); s_state_inner.set(us);
                        Timeout::new(0, move || { os_inner.emit((true, None)); }).forget(); return;
                    }
                    if new_cat_id == "__LOCAL__" { sheet.category = "__LOCAL__".to_string(); let mut us = current_sheets; us[pos] = sheet; *r_s_inner.borrow_mut() = us.clone(); s_state_inner.set(us); Timeout::new(0, move || { os_inner.emit((true, None)); }).forget(); return; }

                    if let Some(fid) = file_id_opt {
                        lmk_inner.set("synchronizing"); il_inner.set(true); ifo_inner.set(false);
                        spawn_local(async move {
                            if let Ok(rv) = move_file(&fid, &old_cat_id, &new_cat_id).await {
                                // 移動も Drive の modifiedTime を更新するため、同期時刻を追従させる
                                let new_ts = extract_modified_time(&rv);
                                let mut us = (*s_state_inner).clone();
                                if let Some(s) = us.iter_mut().find(|x| x.id == id) { s.category = new_cat_id.clone(); if let Some(ts) = new_ts { s.last_sync_timestamp = Some(ts); } let js = s.to_js(); let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; } }
                                *r_s_inner.borrow_mut() = us.clone(); s_state_inner.set(us);
                            }
                            ifo_inner.set(true); let ifo_final = ifo_inner.clone();
                            Timeout::new(300, move || { il_inner.set(false); ifo_final.set(false); }).forget();
                        });
                    } else {
                        // 未保存（drive_idなし）→ guidを付与してカテゴリー変更を確定し、
                        // 内容があればDriveへ保存。ガター（行番号色）も保存済み状態へ更新する。
                        let mut us = current_sheets;
                        let original_ext = us[pos].title.rsplit_once('.').map(|(_, e)| e.to_string()).unwrap_or_else(|| "txt".to_string());
                        let guid = us[pos].guid.clone().unwrap_or_else(generate_uuid);
                        us[pos].guid = Some(guid.clone());
                        us[pos].title = format!("{}.{}", guid, original_ext);
                        us[pos].category = new_cat_id;
                        let s = us[pos].clone();
                        *r_s_inner.borrow_mut() = us.clone(); s_state_inner.set(us);
                        let mode = if s.category == "__LOCAL__" { "local" } else if s.category.is_empty() { if s.title.starts_with("Untitled.txt") { "unsaved" } else { "local" } } else if s.drive_id.is_none() && s.guid.is_none() { "unsaved" } else { "none" };
                        set_gutter_status(mode);
                        { let s2 = s.clone(); spawn_local(async move { let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = s2.to_js().serialize(&ser) { let _ = save_sheet(v).await; } }); }
                        if !s.content.trim().is_empty() {
                            let os_e = os_inner.clone();
                            Timeout::new(0, move || { os_e.emit((true, None)); }).forget();
                        }
                    }
                }
            }
        })
    };

    let on_change_extension_cb = {
        let s_state = sheets.clone(); let aid_state = active_sheet_id.clone();
        let il = is_loading.clone(); let ifo = is_fading_out.clone();
        let lmk = loading_message_key.clone(); let r_s = sheets_ref.clone();
        let os = on_save_cb.clone();
        Callback::from(move |new_ext: String| {
            let aid = (*aid_state).clone();
            if let Some(id) = aid {
                let current_sheets = (*s_state).clone();
                if let Some(pos) = current_sheets.iter().position(|s| s.id == id) {
                    let sheet = current_sheets[pos].clone();
                    let old_name = sheet.title.clone();
                    let base_name = match old_name.rsplit_once('.') { Some((b, _)) => b.to_string(), None => old_name.clone() };

                    if let Some(drive_id) = sheet.drive_id.clone() {
                        // 保存済み → Drive上でファイル名（拡張子）をリネーム
                        let new_name = format!("{}.{}", base_name, new_ext);
                        if old_name == new_name { return; }
                        let s_state_inner = s_state.clone(); let il_inner = il.clone(); let ifo_inner = ifo.clone(); let lmk_inner = lmk.clone(); let r_s_inner = r_s.clone();
                        lmk_inner.set("synchronizing"); il_inner.set(true); ifo_inner.set(false);
                        spawn_local(async move {
                            if let Ok(rv) = crate::drive_interop::rename_file(&drive_id, &new_name).await {
                                // リネームは Drive の modifiedTime を更新するため、同期時刻も必ず追従させる。
                                // 追従しないと次回保存時に「他デバイスの更新」と誤検知して競合ダイアログが出る。
                                let new_ts = extract_modified_time(&rv);
                                let mut us = (*s_state_inner).clone();
                                if let Some(s) = us.iter_mut().find(|x| x.id == id) { s.title = new_name.clone(); if let Some(ts) = new_ts { s.last_sync_timestamp = Some(ts); } let js = s.to_js(); let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; } crate::js_interop::set_editor_mode(&new_name); }
                                *r_s_inner.borrow_mut() = us.clone(); s_state_inner.set(us);
                            }
                            ifo_inner.set(true); let ifo_final = ifo_inner.clone();
                            Timeout::new(300, move || { il_inner.set(false); ifo_final.set(false); }).forget();
                        });
                    } else {
                        // 未保存 → まず拡張子を反映し（guid付与でツールバー表示も更新）、
                        // カテゴリーがあればそのまま保存してDriveへ新拡張子で作成する
                        let has_category = !sheet.category.is_empty() && sheet.category != "__LOCAL__";
                        let guid = sheet.guid.clone().unwrap_or_else(generate_uuid);
                        // Drive保存対象（カテゴリー有り）は guid ベース名、それ以外は元のベース名を維持
                        let new_name = if has_category { format!("{}.{}", guid, new_ext) } else { format!("{}.{}", base_name, new_ext) };
                        if old_name == new_name && sheet.guid.is_some() { return; }
                        let mut us = current_sheets;
                        us[pos].guid = Some(guid);
                        us[pos].title = new_name.clone();
                        crate::js_interop::set_editor_mode(&new_name);
                        let s = us[pos].clone();
                        *r_s.borrow_mut() = us.clone(); s_state.set(us);
                        // ガター（行番号色）を現在のシート状態で更新（guid付与済みなので保存済み色になる）
                        let mode = if s.category == "__LOCAL__" { "local" } else if s.category.is_empty() { if s.title.starts_with("Untitled.txt") { "unsaved" } else { "local" } } else if s.drive_id.is_none() && s.guid.is_none() { "unsaved" } else { "none" };
                        set_gutter_status(mode);
                        // ローカルDBへ即時反映
                        {
                            let s2 = s.clone();
                            spawn_local(async move { let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = s2.to_js().serialize(&ser) { let _ = save_sheet(v).await; } });
                        }
                        // カテゴリーがあり内容が空でない場合は保存をトリガーしてDriveへ作成
                        // （空シートは自動保存に任せ、空ファイル作成や空保存ダイアログの副作用を避ける）
                        if has_category && !sheet.content.trim().is_empty() {
                            let os_inner = os.clone();
                            Timeout::new(0, move || { os_inner.emit((true, None)); }).forget();
                        }
                    }
                }
            }
        })
    };

    let on_open_dialog = { let iv = is_file_open_dialog_visible.clone(); let sp = is_suppressing_changes.clone(); Callback::from(move |_| { sp.set(true); iv.set(true); }) };
    let on_help_cb = { let ih = is_help_visible.clone(); Callback::from(move |_| { ih.set(true); }) };
    let on_sheet_info_cb = { let iv = is_sheet_info_visible.clone(); Callback::from(move |_| { iv.set(true); }) };
    let on_terminal_split_cb = {
        let ts = terminal_split_enabled.clone();
        let ts_ref = terminal_split_ref.clone();
        let spid = split_pane_sheet_id.clone();
        let spid_ref = split_pane_sheet_id_ref.clone();
        let tab_sel = is_tab_select_dialog_visible.clone();
        let aid_ref = active_id_ref.clone();
        let atref_ts = active_terminal_ref.clone();
        let ts_map_ts = terminal_split_map.clone();
        Callback::from(move |_| {
            let split_open = *ts_ref.borrow();
            if split_open {
                *ts_ref.borrow_mut() = false;
                ts.set(false);
                spid.set(None);
                *spid_ref.borrow_mut() = None;
                // ts_map のエントリも更新してシートのロック解除
                if let Some(tid) = atref_ts.borrow().as_ref().cloned() {
                    ts_map_ts.borrow_mut().insert(tid, (false, false, None));
                }
            } else if aid_ref.borrow().is_some() {
                tab_sel.set(true);
            }
        })
    };
    let close_preview = {
        let fo = is_preview_fading_out.clone();
        let iv = is_preview_visible.clone();
        let op = preview_overlay_opacity.clone();
        Callback::from(move |_: ()| {
            fo.set(true);
            op.set(false); // フェードアウト開始
            let iv = iv.clone();
            let fo = fo.clone();
            gloo::timers::callback::Timeout::new(300, move || {
                iv.set(false);
                fo.set(false);
                crate::js_interop::focus_editor();
            }).forget();
        })
    };
    let on_preview_cb = {
        let ip = is_preview_visible.clone();
        let op = preview_overlay_opacity.clone();
        let rs = sheets_ref.clone();
        let s_state = sheets.clone();
        let aid_ref = active_id_ref.clone();
        Callback::from(move |_| {
            let new_val = !*ip;
            ip.set(new_val);
            if new_val {
                // フェードイン: opacity-0 で表示してから opacity-100 へ
                op.set(false);
                let op_c = op.clone();
                gloo::timers::callback::Timeout::new(10, move || { op_c.set(true); }).forget();
            }
            if let Some(id) = (*aid_ref.borrow()).clone() {
                let mut us = (*rs.borrow()).clone();
                if let Some(sheet) = us.iter_mut().find(|s| s.id == id) {
                    sheet.is_preview = new_val;
                    let js = sheet.to_js();
                    let ser = serde_wasm_bindgen::Serializer::json_compatible();
                    if let Ok(v) = js.serialize(&ser) { spawn_local(async move { let _ = save_sheet(v).await; }); }
                }
                *rs.borrow_mut() = us.clone();
                s_state.set(us);
            }
            if !new_val { focus_editor(); }
        })
    };

    {
        let is_auth = is_authenticated.clone();
        let is_ld = is_loading.clone();
        let is_fl_ld = is_file_list_loading.clone();
        let is_fo = is_fading_out.clone();
        let nc = network_connected.clone();
        let aid_ref_effect = active_id_ref.clone();
        let s_ref_effect = sheets_ref.clone();
        let s_handle_effect = sheets.clone();
        let lmk_effect = loading_message_key.clone();
        let on_save_for_net = on_save_cb.clone();
        let cq_effect = conflict_queue.clone();
        let aev_listener = auth_error_visible.clone();
        let isi_listener = is_initial_load.clone();
        let ild_listener = is_loading.clone();
        let ifo_listener = is_fading_out.clone();
        let lmk_migrate_start = loading_message_key.clone();
        let lmk_migrate_end = loading_message_key.clone();

        use_effect_with((), move |_| {
            let window = web_sys::window().unwrap();
            let is_auth_c = is_auth.clone();
            let is_ld_c = is_ld.clone();
            let is_fl_ld_c = is_fl_ld.clone();
            let is_fo_c = is_fo.clone();

            let listener_expired = EventListener::new(&window, "leaf-auth-expired", move |_| {
                gloo::console::warn!("[Leaf-SYSTEM] Auth expired event received. Logging out...");
                is_auth_c.set(false);
                is_ld_c.set(false);
                is_fl_ld_c.set(false);
                is_fo_c.set(false);
            });
            let is_auth_r = is_auth.clone();
            let listener_refreshed = EventListener::new(&window, "leaf-token-refreshed", move |_| { gloo::console::log!("[Leaf-SYSTEM] Token refreshed event received."); is_auth_r.set(true); });

            // 認証エラー (OAuth 後のトークン交換失敗等) でエラーダイアログを表示
            let listener_auth_error = EventListener::new(&window, "leaf-auth-error", move |_| {
                gloo::console::warn!("[Leaf-SYSTEM] Auth error event received.");
                ild_listener.set(false);
                ifo_listener.set(false);
                isi_listener.set(false);
                aev_listener.set(true);
            });

            // データ移行（appDataFolderへのコンバート）中の表示切り替え
            let listener_migrate_start = EventListener::new(&window, "leaf-migration-start", move |_| {
                gloo::console::log!("[Leaf-SYSTEM] Migration started.");
                lmk_migrate_start.set("migrating_data");
            });
            let listener_migrate_end = EventListener::new(&window, "leaf-migration-end", move |_| {
                gloo::console::log!("[Leaf-SYSTEM] Migration finished.");
                lmk_migrate_end.set("synchronizing");
            });
            
            let nc_online = nc.clone();
            let listener_online = {
                let nc = nc_online.clone();
                let aid_ref = aid_ref_effect.clone();
                let s_ref = s_ref_effect.clone();
                let s_st = s_handle_effect.clone();
                let ild = is_ld.clone();
                let ifo = is_fo.clone();
                let lmk = lmk_effect.clone();
                let os_cb = on_save_for_net.clone();
                let cq_online = cq_effect.clone();
                EventListener::new(&window, "online", move |_| {
                    gloo::console::log!("[Leaf-SYSTEM] Network online. Waiting 500ms for stable connection...");
                    nc.set(true);
                    let ar = aid_ref.clone(); let sr = s_ref.clone(); let ss = s_st.clone();
                    let il = ild.clone(); let i = ifo.clone(); let l = lmk.clone(); let o = os_cb.clone();
                    let cq = cq_online.clone();
                    Timeout::new(500, move || {
                        gloo::console::log!("[Leaf-SYSTEM] connection stable. Checking for conflicts...");
                        trigger_conflict_check(ar, sr, ss, il, i, l, None, o, cq);
                    }).forget();
                })
            };

            let nc_offline = nc.clone();
            let listener_offline = EventListener::new(&window, "offline", move |_| {
                gloo::console::warn!("[Leaf-SYSTEM] Network offline.");
                nc_offline.set(false);
            });

            let listener_visibility = {
                let aid_ref = aid_ref_effect.clone();
                let s_ref = s_ref_effect.clone();
                let s_st = s_handle_effect.clone();
                let ild = is_ld.clone();
                let ifo = is_fo.clone();
                let lmk = lmk_effect.clone();
                let doc = web_sys::window().unwrap().document().unwrap();
                let os_cb = on_save_for_net.clone();
                let cq_vis = cq_effect.clone();
                EventListener::new(&doc, "visibilitychange", move |_| {
                    let doc = web_sys::window().unwrap().document().unwrap();
                    if !doc.hidden() {
                        gloo::console::log!("[Leaf-SYSTEM] App visible. Checking for conflicts...");
                        trigger_conflict_check(aid_ref.clone(), s_ref.clone(), s_st.clone(), ild.clone(), ifo.clone(), lmk.clone(), None, os_cb.clone(), cq_vis.clone());
                    }
                })
            };

            move || { drop(listener_expired); drop(listener_refreshed); drop(listener_auth_error); drop(listener_migrate_start); drop(listener_migrate_end); drop(listener_online); drop(listener_offline); drop(listener_visibility); }
        });
    }

    {
        let s_handle = sheets.clone(); let aid_handle = active_sheet_id.clone(); let cats_handle = categories.clone();
        let rs = sheets_ref.clone(); let db_loaded_init = db_ready_state.clone();
        let is_auth_init = is_authenticated.clone(); let is_ld_init = is_loading.clone();
        let is_fo_init = is_fading_out.clone(); let is_in_init = is_initial_load.clone();
        let is_online_init = *network_connected;
        let is_guest_mode_init = is_guest_mode.clone();
        let is_auth_flag_init = is_auth_flag.clone();
        let vim_mode_init = vim_mode.clone();
        let pfs_init = preview_font_size.clone();
        let et_init = editor_theme.clone();

        use_effect_with((), move |_| {
            spawn_local(async move {
                // ゲストモードの自動初期化チェック
                let is_guest_from_storage = web_sys::window()
                    .and_then(|w| w.local_storage().ok().flatten())
                    .and_then(|s| s.get_item(GUEST_MODE_KEY).ok().flatten())
                    .map(|v| v == "true")
                    .unwrap_or(false);
                // Web版でパス "/" でアクセスかつGoogle未ログインの場合もゲストモード自動起動
                let current_path = web_sys::window()
                    .and_then(|w| w.location().pathname().ok())
                    .unwrap_or_default();
                let is_guest = is_guest_from_storage
                    || (current_path == "/" && !crate::auth_interop::is_signed_in() && !crate::js_interop::is_tauri());

                if is_guest {
                    *is_auth_flag_init.borrow_mut() = true;
                    if let Err(_) = crate::db_interop::init_db("LeafDB").await {
                        gloo::console::error!("Guest DB init failed");
                    }
                    let mut has_sheets = false;
                    if let Ok(val) = crate::db_interop::load_sheets().await {
                        if let Ok(loaded) = serde_wasm_bindgen::from_value::<Vec<JSSheet>>(val) {
                            if !loaded.is_empty() {
                                let mapped: Vec<Sheet> = loaded.into_iter().map(|s| Sheet {
                                    id: s.id, guid: s.guid, category: "__LOCAL__".to_string(), title: s.title,
                                    content: s.temp_content.clone().unwrap_or(s.content),
                                    is_modified: s.temp_timestamp.is_some(), drive_id: None,
                                    temp_content: s.temp_content, temp_timestamp: s.temp_timestamp,
                                    last_sync_timestamp: s.last_sync_timestamp,
                                    tab_color: if s.tab_color.is_empty() { generate_random_color() } else { s.tab_color },
                                    total_size: s.total_size, loaded_bytes: s.loaded_bytes,
                                    needs_bom: s.needs_bom, is_preview: s.is_preview,
                                    is_split: false, editor_state: None, preview_scroll_top: 0.0,
                                    created_at: s.created_at,
                                local_path: None,
                    
                                }).collect();
                                let saved_active = web_sys::window()
                                    .and_then(|w| w.local_storage().ok().flatten())
                                    .and_then(|s| s.get_item(ACTIVE_TAB_KEY).ok().flatten());
                                let active_id = saved_active
                                    .and_then(|id| mapped.iter().find(|s| s.id == id).map(|s| s.id.clone()))
                                    .or_else(|| mapped.last().map(|s| s.id.clone()));
                                *rs.borrow_mut() = mapped.clone();
                                s_handle.set(mapped);
                                aid_handle.set(active_id);
                                has_sheets = true;
                            }
                        }
                    }
                    if !has_sheets {
                        let nid = js_sys::Date::now().to_string();
                        let ns = Sheet { id: nid.clone(), guid: None, category: "__LOCAL__".to_string(), title: "Untitled 1.txt".to_string(), content: "".to_string(), is_modified: false, drive_id: None, temp_content: None, temp_timestamp: None, last_sync_timestamp: None, tab_color: generate_random_color(), total_size: 0, loaded_bytes: 0, needs_bom: false, is_preview: false, is_split: false, editor_state: None, preview_scroll_top: 0.0, created_at: Some(js_sys::Date::now() as u64), local_path: None };
                        *rs.borrow_mut() = vec![ns.clone()]; s_handle.set(vec![ns]); aid_handle.set(Some(nid));
                    }
                    // 設定の読み込み
                    let vim_val = web_sys::window().and_then(|w| w.local_storage().ok().flatten()).and_then(|s| s.get_item(VIM_MODE_KEY).ok().flatten()).map(|v| v == "true").unwrap_or(true);
                    vim_mode_init.set(vim_val);
                    crate::js_interop::set_vim_mode(vim_val);
                    if let Some(fs_str) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()).and_then(|s| s.get_item("leaf_preview_font_size").ok().flatten()) {
                        if let Ok(fs) = fs_str.parse::<i32>() { pfs_init.set(fs); }
                    }
                    let theme_val = web_sys::window().and_then(|w| w.local_storage().ok().flatten()).and_then(|s| s.get_item(EDITOR_THEME_KEY).ok().flatten()).unwrap_or_else(|| "gruvbox".to_string());
                    crate::js_interop::set_editor_theme(&theme_val);
                    et_init.set(theme_val);
                    // URLを /editor に更新 (Web版)
                    if !crate::js_interop::is_tauri() {
                        if let Some(win) = web_sys::window() {
                            if let Ok(hist) = win.history() {
                                let path = win.location().pathname().unwrap_or_default();
                                if path == "/login" {
                                    let _ = hist.push_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some("/"));
                                }
                            }
                        }
                    }
                    is_auth_init.set(true);
                    is_guest_mode_init.set(true);
                    is_fo_init.set(true);
                    let ild = is_ld_init.clone(); let ifo = is_fo_init.clone(); let isi = is_in_init.clone();
                    Timeout::new(300, move || { ild.set(false); ifo.set(false); isi.set(false); }).forget();
                    db_loaded_init.set(true);
                    return;
                }

                let db_name = account_db_name();
                let has_account = db_name != "LeafDB"; // メールが取得できた場合のみDBを開く

                if has_account {
                    if let Err(_) = crate::db_interop::init_db(&db_name).await { gloo::console::error!("DB init failed"); }
                    if let Ok(c_val) = crate::db_interop::load_categories().await { if let Ok(loaded_cats) = serde_wasm_bindgen::from_value::<Vec<JSCategory>>(c_val) { cats_handle.set(loaded_cats); } }
                    let mut initial = true;
                    if let Ok(val) = crate::db_interop::load_sheets().await {
                        if let Ok(loaded) = serde_wasm_bindgen::from_value::<Vec<JSSheet>>(val) {
                            if !loaded.is_empty() {
                                let mapped: Vec<Sheet> = loaded.into_iter().map(|s| Sheet { id: s.id, guid: s.guid, category: s.category, title: s.title, content: s.temp_content.clone().unwrap_or(s.content), is_modified: s.temp_timestamp.is_some(), drive_id: s.drive_id, temp_content: s.temp_content, temp_timestamp: s.temp_timestamp, last_sync_timestamp: s.last_sync_timestamp, tab_color: if s.tab_color.is_empty() { generate_random_color() } else { s.tab_color }, total_size: s.total_size, loaded_bytes: s.loaded_bytes, needs_bom: s.needs_bom, is_preview: s.is_preview, is_split: false, editor_state: None, preview_scroll_top: 0.0, created_at: s.created_at, local_path: None }).collect();
                                // 保存されたアクティブタブIDを復元、なければ最後のシート
                                let saved_active = get_account_storage(ACTIVE_TAB_KEY);
                                let active_id = saved_active.and_then(|id| mapped.iter().find(|s| s.id == id).map(|s| s.id.clone())).or_else(|| mapped.last().map(|s| s.id.clone()));
                                *rs.borrow_mut() = mapped.clone(); s_handle.set(mapped); aid_handle.set(active_id); initial = false;
                            }
                        }
                    }
                    if initial {
                        let nid = js_sys::Date::now().to_string();
                        let ns = Sheet { id: nid.clone(), guid: None, category: "".to_string(), title: "Untitled 1.txt".to_string(), content: "".to_string(), is_modified: false, drive_id: None, temp_content: None, temp_timestamp: None, last_sync_timestamp: None, tab_color: generate_random_color(), total_size: 0, loaded_bytes: 0, needs_bom: false, is_preview: false, is_split: false, editor_state: None, preview_scroll_top: 0.0, created_at: Some(js_sys::Date::now() as u64), local_path: None };
                        *rs.borrow_mut() = vec![ns.clone()]; s_handle.set(vec![ns]); aid_handle.set(Some(nid));
                    }
                }

                // オフラインの場合は、認証を待たずに起動
                if !is_online_init {
                    gloo::console::log!("[Leaf-SYSTEM] Offline startup. revealing editor UI.");
                    is_auth_init.set(true);
                    // Web版: URLを /editor に更新
                    if !crate::js_interop::is_tauri() {
                        if let Some(win) = web_sys::window() {
                            if let Ok(hist) = win.history() {
                                let path = win.location().pathname().unwrap_or_default();
                                if path == "/login" {
                                    let _ = hist.push_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some("/"));
                                }
                            }
                        }
                    }
                    is_fo_init.set(true);
                    let ild = is_ld_init.clone(); let isi = is_in_init.clone(); let ifo = is_fo_init.clone();
                    Timeout::new(300, move || {
                        ild.set(false);
                        isi.set(false);
                        ifo.set(false);
                    }).forget();
                }

                db_loaded_init.set(true);
            });
            || ()
        });
    }

    // 安全網: ネットワーク状態に関わらず必ず動作するタイムアウト
    // navigator.onLine が初期 false の場合に auth 効果が早期 return してログイン画面が
    // 永久に出ない事故を防ぐ
    {
        let ild_safety = is_loading.clone();
        let ifo_safety = is_fading_out.clone();
        let isi_safety = is_initial_load.clone();
        let auth_flag_safety = is_auth_flag.clone();
        let aev_safety = auth_error_visible.clone();
        use_effect_with((), move |_| {
            Timeout::new(8000, move || {
                if !*auth_flag_safety.borrow() && *ild_safety {
                    gloo::console::warn!("[Leaf-SYSTEM] Safety timeout fired.");
                    if crate::auth_interop::is_signed_in() {
                        aev_safety.set(true);
                    }
                    ifo_safety.set(true);
                    let ild = ild_safety.clone(); let ifo = ifo_safety.clone(); let isi = isi_safety.clone();
                    Timeout::new(300, move || { ild.set(false); ifo.set(false); isi.set(false); }).forget();
                }
            }).forget();
            || ()
        });
    }

    {
        let is_auth = is_authenticated.clone(); let ncid = no_category_folder_id.clone();
        let ldid = leaf_data_folder_id.clone(); let cats_init = categories.clone();
        let client_id = client_id.clone(); let s_state = sheets.clone(); let rs = sheets_ref.clone();
        let ild_h = is_loading.clone(); let ifo_h = is_fading_out.clone(); let is_init_h = is_initial_load.clone();
        let nc_h = network_connected.clone();
        let lmk_h = loading_message_key.clone();
        let aid_ref_h = active_id_ref.clone();
        let aid_state_h = active_sheet_id.clone();
        let on_save_for_auth = on_save_cb.clone();
        let is_online = *network_connected;
        let is_auth_flag_h = is_auth_flag.clone();
        let aev_h = auth_error_visible.clone();
        let is_ad_free_c = is_ad_free.clone();
        let vim_mode_auth = vim_mode.clone();
        let pfs_auth = preview_font_size.clone();
        let et_auth = editor_theme.clone();
        let cq_for_auth = conflict_queue.clone();

        use_effect_with((is_online, ), move |_| {
            let cleanup = || ();
            if !is_online { return cleanup; }

            let ncid_cb = ncid.clone(); let ldid_cb = ldid.clone();
            let cats_cb = cats_init.clone(); let s_state_cb = s_state.clone(); let rs_cb = rs.clone();
            let ild_cb = ild_h.clone(); let ifo_cb = ifo_h.clone(); let is_init_cb = is_init_h.clone();
            let nc_cb = nc_h.clone();
            let lmk_cb = lmk_h.clone();
            let aid_ref_cb = aid_ref_h.clone();
            let aid_state_cb = aid_state_h.clone();
            let os_cb_inner = on_save_for_auth.clone();
            let cq_auth = cq_for_auth.clone();
            let is_ad_free_cb = is_ad_free_c.clone();

            // タイムアウトによる救済ロジック
            // Auth初期化から数秒経っても応答がない場合はローディングを外す
            let ild_timeout = ild_cb.clone();
            let ifo_timeout = ifo_cb.clone();
            let isi_timeout = is_init_cb.clone();
            let auth_flag_timeout = is_auth_flag_h.clone();
            let aev_timeout = aev_h.clone();
            Timeout::new(5000, move || {
                if !*auth_flag_timeout.borrow() {
                    gloo::console::warn!("[Leaf-SYSTEM] Auth initialization timed out or user not signed in.");
                    if crate::auth_interop::is_signed_in() {
                        aev_timeout.set(true);
                    }
                    ifo_timeout.set(true);
                    let ild = ild_timeout.clone(); let ifo = ifo_timeout.clone(); let isi = isi_timeout.clone();
                    Timeout::new(300, move || { ild.set(false); ifo.set(false); isi.set(false); }).forget();
                }
            }).forget();

            let is_auth_cb_final = is_auth.clone();
            let auth_flag_cb = is_auth_flag_h.clone();
            let callback = Closure::wrap(Box::new(move |_token: String| {
                let is_auth_inner = is_auth_cb_final.clone();
                let os_cb_final = os_cb_inner.clone();
                let cq_init = cq_auth.clone();
                *auth_flag_cb.borrow_mut() = true; // RefCell: タイムアウトからも即座に参照可能
                if !*is_auth_inner {
                    is_auth_inner.set(true);
                    // Web版: URLを /editor に更新
                    if !crate::js_interop::is_tauri() {
                        if let Some(win) = web_sys::window() {
                            if let Ok(hist) = win.history() {
                                let path = win.location().pathname().unwrap_or_default();
                                if path == "/login" {
                                    let _ = hist.push_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some("/"));
                                }
                            }
                        }
                    }
                    let ncid_i = ncid_cb.clone(); let ldid_i = ldid_cb.clone(); let cats_i = cats_cb.clone();
                    let s_inner = s_state_cb.clone(); let rs_inner = rs_cb.clone();
                    let ild_inner = ild_cb.clone(); let ifo_inner = ifo_cb.clone(); let is_init_inner = is_init_cb.clone();
                    let is_auth_err = is_auth_inner.clone();
                    let nc_inner = nc_cb.clone();
                    let lmk_inner = lmk_cb.clone();
                    let aid_ref_inner = aid_ref_cb.clone();
                    let aid_state_inner = aid_state_cb.clone();
                    let is_ad_free_inner = is_ad_free_cb.clone();

                    // メールアドレス取得 → アカウント別DB初期化 → 設定再読み込み → Drive初期化
                    let vim_auth = vim_mode_auth.clone();
                    let et_a = et_auth.clone();
                    let pfs_a = pfs_auth.clone();
                    let s_reload = s_inner.clone();
                    let rs_reload = rs_inner.clone();
                    let cats_reload = cats_i.clone();
                    spawn_local({
                        let ad_free = is_ad_free_inner.clone();
                        let s_handle = s_reload.clone();
                        let rs_ref = rs_reload.clone();
                        let cats_h = cats_reload.clone();
                        let aid_h = aid_state_inner.clone();
                        async move {
                            // 1. メールアドレスを取得
                            let _ = crate::auth_interop::fetch_user_email().await;
                            let email_val = crate::auth_interop::get_user_email();
                            if let Some(email) = email_val.as_string() {
                                const AD_FREE_EMAILS: &[&str] = &["trek.kbd@gmail.com"];
                                if AD_FREE_EMAILS.iter().any(|e| *e == email) {
                                    ad_free.set(true);
                                }
                            }

                            // 2. アカウント別DBに切り替え
                            crate::db_interop::close_db();
                            let db_name = account_db_name();
                            if let Err(_) = crate::db_interop::init_db(&db_name).await {
                                gloo::console::error!("Account DB init failed");
                            }

                            // 3. アカウント別DBからデータ再読み込み
                            if let Ok(c_val) = crate::db_interop::load_categories().await {
                                if let Ok(loaded_cats) = serde_wasm_bindgen::from_value::<Vec<JSCategory>>(c_val) {
                                    cats_h.set(loaded_cats);
                                }
                            }
                            let mut has_sheets = false;
                            if let Ok(val) = crate::db_interop::load_sheets().await {
                                if let Ok(loaded) = serde_wasm_bindgen::from_value::<Vec<JSSheet>>(val) {
                                    if !loaded.is_empty() {
                                        let mapped: Vec<Sheet> = loaded.into_iter().map(|s| Sheet {
                                            id: s.id, guid: s.guid, category: s.category, title: s.title,
                                            content: s.temp_content.clone().unwrap_or(s.content),
                                            is_modified: s.temp_timestamp.is_some(), drive_id: s.drive_id,
                                            temp_content: s.temp_content, temp_timestamp: s.temp_timestamp,
                                            last_sync_timestamp: s.last_sync_timestamp,
                                            tab_color: if s.tab_color.is_empty() { generate_random_color() } else { s.tab_color },
                                            total_size: s.total_size, loaded_bytes: s.loaded_bytes, needs_bom: s.needs_bom, is_preview: s.is_preview, is_split: false, editor_state: None, preview_scroll_top: 0.0,
                                            created_at: s.created_at,
                                local_path: None,
                            
                                        }).collect();
                                        let saved_active = get_account_storage(ACTIVE_TAB_KEY);
                                        let active_id = saved_active.and_then(|id| mapped.iter().find(|s| s.id == id).map(|s| s.id.clone())).or_else(|| mapped.last().map(|s| s.id.clone()));
                                        *rs_ref.borrow_mut() = mapped.clone();
                                        s_handle.set(mapped);
                                        aid_h.set(active_id);
                                        has_sheets = true;
                                    }
                                }
                            }
                            if !has_sheets {
                                let nid = js_sys::Date::now().to_string();
                                let ns = Sheet { id: nid.clone(), guid: None, category: "".to_string(), title: "Untitled 1.txt".to_string(), content: "".to_string(), is_modified: false, drive_id: None, temp_content: None, temp_timestamp: None, last_sync_timestamp: None, tab_color: generate_random_color(), total_size: 0, loaded_bytes: 0, needs_bom: false, is_preview: false, is_split: false, editor_state: None, preview_scroll_top: 0.0, created_at: Some(js_sys::Date::now() as u64), local_path: None };
                                *rs_ref.borrow_mut() = vec![ns.clone()];
                                s_handle.set(vec![ns]);
                                aid_h.set(Some(nid));
                            }

                            // 4. アカウント別localStorage設定の再読み込み
                            let vim_val = get_account_storage(VIM_MODE_KEY).map(|v| v == "true").unwrap_or(true);
                            vim_auth.set(vim_val);
                            crate::js_interop::set_vim_mode(vim_val);
                            if let Some(fs_str) = get_account_storage(PREVIEW_FONT_SIZE_KEY) {
                                if let Ok(fs) = fs_str.parse::<i32>() {
                                    pfs_a.set(fs);
                                }
                            }
                            let theme_val = get_account_storage(EDITOR_THEME_KEY).unwrap_or_else(|| "gruvbox".to_string());
                            crate::js_interop::set_editor_theme(&theme_val);
                            et_a.set(theme_val);
                        }
                    });

                    spawn_local(async move {
                        match ensure_directory_structure().await {
                            Ok(res) => {
                                nc_inner.set(true);
                                if let Ok(id_val) = js_sys::Reflect::get(&res, &JsValue::from_str("othersId")) {
                                    if let Some(id) = id_val.as_string() {
                                        ncid_i.set(Some(id.clone()));
                                        let mut us = rs_inner.borrow().clone(); let mut changed = false;
                                        for s in us.iter_mut() { if s.category.is_empty() || s.category == "OTHERS" { s.category = id.clone(); changed = true; } }
                                        if changed {
                                            *rs_inner.borrow_mut() = us.clone(); s_inner.set(us.clone()); set_gutter_status("none");
                                            for s in us.iter() { let js = s.to_js(); let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; } }
                                        }
                                    }
                                }
                                if let Ok(id_val) = js_sys::Reflect::get(&res, &JsValue::from_str("leafDataId")) {
                                    if let Some(id) = id_val.as_string() {
                                        ldid_i.set(Some(id.clone()));
                                        let c_state = cats_i.clone();
                                        if let Ok(c_res) = list_folders(&id).await {
                                            if let Ok(f_val) = js_sys::Reflect::get(&c_res, &JsValue::from_str("files")) {
                                                let f_arr = js_sys::Array::from(&f_val); let mut n_cats = Vec::new();
                                                for i in 0..f_arr.length() { let v = f_arr.get(i); let ci = js_sys::Reflect::get(&v, &JsValue::from_str("id")).unwrap().as_string().unwrap(); let cn = js_sys::Reflect::get(&v, &JsValue::from_str("name")).unwrap().as_string().unwrap(); n_cats.push(JSCategory { id: ci, name: cn }); }
                                                if let Ok(v) = serde_wasm_bindgen::to_value(&n_cats) { let _ = save_categories(v).await; }
                                                c_state.set(n_cats);
                                            }
                                        }
                                        
                                        // 初期化の最後に衝突チェックを実行
                                        trigger_conflict_check(
                                            aid_ref_inner,
                                            rs_inner.clone(),
                                            s_inner.clone(),
                                            ild_inner.clone(),
                                            ifo_inner.clone(),
                                            lmk_inner,
                                            Some(is_init_inner.clone()),
                                            os_cb_final,
                                            cq_init.clone()
                                        );
                                    }
                                }
                            },
                            Err(_) => {
                                is_auth_err.set(true);
                                nc_inner.set(false);
                                ifo_inner.set(true); 
                                let ifo_final = ifo_inner.clone(); 
                                Timeout::new(300, move || { ild_inner.set(false); is_init_inner.set(false); ifo_final.set(false); }).forget(); 
                            },
                        }
                    });
                }
            }) as Box<dyn FnMut(String)>);
            crate::auth_interop::init_google_auth(&client_id, &callback); callback.forget(); cleanup
        });
    }

    {
        let os = on_save_cb.clone(); let on = on_new_sheet_cb.clone();
        let oi = on_import_cb.clone(); let ip = is_preview_visible.clone();
        let iv = is_file_open_dialog_visible.clone(); let ih = is_help_visible.clone();
        let r_prev = is_preview_ref.clone(); let r_open = is_file_open_ref.clone(); let r_help = is_help_ref.clone();
        let is_auth = is_authenticated.clone(); let ast = auto_save_timer.clone(); let s_init = sheets.clone(); 
        let v_init = vim_mode.clone(); let ncid = no_category_folder_id.clone();
        let sp_init = is_suppressing_changes.clone(); let r_s = sheets_ref.clone(); let r_aid = active_id_ref.clone();
        let db_ready = db_ready_state.clone(); let aid_for_editor_init = active_sheet_id.clone();
        let is_first_edit_done_cb = is_first_edit_done_ref.clone();
        let local_auto_save_ref_cb = local_auto_save_ref.clone();
        use_effect_with((is_auth, ncid.clone(), db_ready), move |deps| {
            let (auth, _, ready) = deps;
            if **auth && **ready {
                let os_i = os.clone(); let on_i = on.clone(); let oi_i = oi.clone();
                let ip_i = ip.clone(); let iv_i = iv.clone(); let ih_i = ih.clone();
                let s_state = s_init.clone(); let r_prev_i = r_prev.clone();
                let r_open_i = r_open.clone(); let r_help_i = r_help.clone();
                let timer = ast.clone(); let vim_val = *v_init; 
                let sp_ref_cb = is_suppressing_ref.clone(); let r_s_i = r_s.clone(); let r_aid_i = r_aid.clone();
                let aid_state_for_cb = aid_for_editor_init.clone();
                let is_first_done_i = is_first_edit_done_cb.clone();
                let las_ref_i = local_auto_save_ref_cb.clone();
                let callback = Closure::wrap(Box::new(move |cmd: String| {
                    if cmd == "save" { os_i.emit((true, None)); }
                    else if cmd == "new_sheet" { on_i.emit(()); }
                    else if cmd == "new_local_sheet" {
                        let s = s_state.clone(); let aid_ref = r_aid_i.clone(); let sp = sp_init.clone();
                        let aid_state = aid_state_for_cb.clone(); let rs = r_s_i.clone(); let os_cb = os_i.clone();
                        let aid_val = (*aid_ref.borrow()).clone();
                        let mut needs_save = false;
                        if let Some(id) = aid_val {
                            let cur_s = (*rs.borrow()).clone();
                            if let Some(sheet) = cur_s.iter().find(|x| x.id == id) {
                                let cur_c_val = get_editor_content();
                                if let Some(cur_c) = cur_c_val.as_string() { if !cur_c.trim().is_empty() && (sheet.is_modified || sheet.content != cur_c) { needs_save = true; } }
                            }
                        }
                        if needs_save { os_cb.emit((false, None)); }
                        sp.set(true); let delay = if needs_save { 100 } else { 0 };
                        Timeout::new(delay, move || {
                            clear_local_handle();
                            let nid = js_sys::Date::now().to_string();
                            let ns = Sheet { id: nid.clone(), guid: None, category: "__LOCAL__".to_string(), title: "Untitled.txt".to_string(), content: "".to_string(), is_modified: false, drive_id: None, temp_content: None, temp_timestamp: None, last_sync_timestamp: None, tab_color: generate_random_color(), total_size: 0, loaded_bytes: 0, needs_bom: false, is_preview: false, is_split: false, editor_state: None, preview_scroll_top: 0.0, created_at: Some(js_sys::Date::now() as u64), local_path: None };
                            let mut current_sheets = (*rs.borrow()).clone(); current_sheets.push(ns.clone());
                            *rs.borrow_mut() = current_sheets.clone(); s.set(current_sheets);
                            crate::js_interop::activate_sheet_session(&nid, "", "Untitled.txt");
                            set_gutter_status("local");
                            aid_ref.borrow_mut().replace(nid.clone()); aid_state.set(Some(nid.clone()));
                            focus_editor(); let spr = sp.clone(); Timeout::new(500, move || { spr.set(false); }).forget();
                            let os_final = os_cb.clone();
                            spawn_local(async move { let js = ns.to_js(); let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; } os_final.emit((true, None)); });
                        }).forget();
                    }
                    else if cmd == "open" { let val = !*r_open_i.borrow(); iv_i.set(val); sp_init.set(val); }
                    else if cmd == "import" { oi_i.emit(()); }
                    else if cmd == "preview" { let cur_c_val = get_editor_content(); let is_empty = cur_c_val.as_string().map(|s| s.trim().is_empty()).unwrap_or(true); if !*r_prev_i.borrow() && is_empty { return; } ip_i.set(!*r_prev_i.borrow()); }
                    else if cmd == "help" { ih_i.set(!*r_help_i.borrow()); }
                    else if cmd == "change" {
                        if *sp_ref_cb.borrow() { return; }
                        let cur_c_val = get_editor_content(); let cur_c = if let Some(s) = cur_c_val.as_string() { s } else { return; };

                        let aid = (*r_aid_i.borrow()).clone();
                        gloo::console::log!(format!("[Leaf-DBG] CHANGE aid={:?} cur_c.len={} first20={:?}", aid, cur_c.len(), cur_c.chars().take(20).collect::<String>()));
                        if let Some(id) = aid {
                            let mut cur_s = (*r_s_i.borrow()).clone();
                            let mut trigger_drive_sync = false; let mut needs_upd = false;
                            if let Some(sheet) = cur_s.iter_mut().find(|s| s.id == id) {
                                let mut is_first_done = is_first_done_i.borrow_mut();
                                if !*is_first_done {
                                    // 初期化時の空データ保護：最初の同期時に空データなら無視、そうでない場合はフラグを立てて以降の空保存を許可
                                    if cur_c.is_empty() && !sheet.content.is_empty() { return; }
                                    *is_first_done = true;
                                }

                                if sheet.content != cur_c {
                                    gloo::console::log!(format!("[Leaf-DBG] CHANGE update sheet.id={} OLD.first20={:?} NEW.first20={:?}", sheet.id, sheet.content.chars().take(20).collect::<String>(), cur_c.chars().take(20).collect::<String>()));
                                    let now = js_sys::Date::now() as u64;
                                    sheet.content = cur_c.clone();
                                    sheet.is_modified = true;
                                    sheet.temp_content = Some(cur_c.clone());
                                    sheet.temp_timestamp = Some(now);
                                    needs_upd = true; 
                                    let js = JSSheet { id: sheet.id.clone(), guid: sheet.guid.clone(), category: sheet.category.clone(), title: sheet.title.clone(), content: sheet.content.clone(), is_modified: true, drive_id: sheet.drive_id.clone(), temp_content: Some(cur_c.clone()), temp_timestamp: Some(now), last_sync_timestamp: sheet.last_sync_timestamp, tab_color: sheet.tab_color.clone(), total_size: sheet.total_size, loaded_bytes: sheet.loaded_bytes, needs_bom: sheet.needs_bom, is_preview: sheet.is_preview, created_at: sheet.created_at };
                                    spawn_local(async move { let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; } });
                                }
                                trigger_drive_sync = (sheet.category != "__LOCAL__" && !sheet.category.is_empty()) || (sheet.category != "__LOCAL__" && sheet.category.is_empty() && !sheet.title.starts_with("Untitled.txt")) || (sheet.category == "__LOCAL__" && *las_ref_i.borrow());
                            }
                            if needs_upd { *r_s_i.borrow_mut() = cur_s.clone(); s_state.set(cur_s); }
                            // 3秒間変更がなければファイル保存。captured id (= 編集時の aid) を渡し、
                            // タイマー発火時に aid が変わっていても元のシートを保存する。
                            if trigger_drive_sync && needs_upd {
                                let osa = os_i.clone();
                                let id_for_timer = id.clone();
                                timer.set(Some(Timeout::new(3000, move || { osa.emit((false, Some(id_for_timer))); })));
                            }
                        }
                    }
                }) as Box<dyn FnMut(String)>);
                init_editor("editor", &callback); set_vim_mode(vim_val); callback.forget();
            }
            || ()
        });
    }

    {
        let aid = active_sheet_id.clone(); let is_ld = is_loading.clone();
        let db_ready = db_ready_state.clone(); let sheets_rf = sheets_ref.clone();
        let ip_init = is_preview_visible.clone();
        let op_init = preview_overlay_opacity.clone();
        let sp = is_suppressing_changes.clone();
        let is_first_edit_done_cb = is_first_edit_done_ref.clone();
        use_effect_with((aid, is_ld, db_ready), move |deps| {
            let (aid_val, ld_val, ready_val) = deps;
            if **ready_val && !**ld_val {
                if let Some(id) = &**aid_val {
                    let current_sheets = (*sheets_rf.borrow()).clone();
                    if let Some(s) = current_sheets.iter().find(|x| x.id == *id) {
                        sp.set(true);
                        // 新しいシート（または別のシート）がロードされた時点で、初回編集フラグを落とす
                        // これで、意図的に空にして保存する際は 1 回何文字か打たないといけないのではなく、
                        // "ロード直後の自動セーブだけ" 防ぐ形になる
                        *is_first_edit_done_cb.borrow_mut() = false;

                        // エディタ起動時のバグが起きなかった場合、フラグが永遠に false のままになるのを防ぐため、
                        // 1.5秒経過したら自動的に「保護」を解除する。
                        let timeout_cb = is_first_edit_done_cb.clone();
                        Timeout::new(1500, move || {
                            *timeout_cb.borrow_mut() = true;
                        }).forget();

                        // シート別セッションに切替（既存なら content/undo を保持して再アクティブ化）
                        crate::js_interop::activate_sheet_session(id, &s.content, &s.title);
                        let mode = if s.category == "__LOCAL__" { "local" } else if s.category.is_empty() { if s.title.starts_with("Untitled.txt") { "unsaved" } else { "local" } } else if s.drive_id.is_none() && s.guid.is_none() { "unsaved" } else { "none" };
                        set_gutter_status(mode); focus_editor();
                        ip_init.set(s.is_preview);
                        if s.is_preview {
                            op_init.set(false);
                            let op_c = op_init.clone();
                            Timeout::new(10, move || { op_c.set(true); }).forget();
                        } else {
                            op_init.set(false);
                        }
                        let sp_c = sp.clone();
                        Timeout::new(100, move || { sp_c.set(false); }).forget();
                    }
                }
            }
            || ()
        });
    }

    {
        let is_preview = is_preview_visible.clone();
        use_effect_with(*is_preview, move |visible| { set_preview_active(*visible); || () });
    }

    // 検索バーの状態を ref に同期（keydownリスナーから最新値を読むため）
    {
        let psr = preview_search_ref.clone();
        use_effect_with(*is_preview_search_visible, move |v| { *psr.borrow_mut() = *v; || () });
    }
    {
        let esr = editor_search_ref.clone();
        use_effect_with(*is_editor_search_visible, move |v| { *esr.borrow_mut() = *v; || () });
    }

    // プレビューの切替時／シート切替時／ターミナル切替時は検索バーを閉じる
    {
        let ips = is_preview_search_visible.clone();
        let ies = is_editor_search_visible.clone();
        use_effect_with((*is_preview_visible, (*active_sheet_id).clone(), (*active_terminal_id).clone()), move |_| {
            if *ips { ips.set(false); }
            if *ies { ies.set(false); }
            || ()
        });
    }

    // 保存完了待ちタブ閉じ
    {
        let psc = pending_save_close_tab.clone();
        let saving = saving_sheet_id.clone();
        let rs = sheets_ref.clone();
        let s_state = sheets.clone();
        let aid = active_sheet_id.clone();
        let sp = is_suppressing_changes.clone();
        let ncid = no_category_folder_id.clone();
        let aid_ref = active_id_ref.clone();
        let to = tab_order_ref.clone();
        let atid = active_terminal_id.clone();
        let atref = active_terminal_ref.clone();
        let ws_sc = workspace.clone();
        let ps_sc = project_store.clone();
        let sp_map_sc = sheet_project_map.clone();
        let tp_map_sc = terminal_project_map.clone();
        let tsh_save_close = TerminalSplitHandles {
            ts_state: terminal_split_enabled.clone(),
            ts_ref: terminal_split_ref.clone(),
            tse_state: terminal_split_edit_mode.clone(),
            tse_ref: terminal_split_edit_ref.clone(),
            sps_state: split_pane_sheet_id.clone(),
            sps_ref: split_pane_sheet_id_ref.clone(),
            skip_fade: skip_split_fade.clone(),
            map: terminal_split_map.clone(),
        };
        use_effect_with(((*saving).clone(), (*psc).clone()), move |deps| {
            let (saving_val, psc_val) = deps;
            if saving_val.is_none() {
                if let Some(close_id) = psc_val.clone() {
                    psc.set(None);
                    let scoped_order = project_scoped_order(&to.borrow(), &rs.borrow(), ws_sc.active(), &sp_map_sc.borrow(), &tp_map_sc.borrow(), &ps_sc);
                    close_tab_direct(close_id, rs.clone(), s_state.clone(), aid.clone(), sp.clone(), ncid.clone(), Some(aid_ref.clone()), scoped_order, Some(atid.clone()), Some(atref.clone()), Some(tsh_save_close.clone()), Some((ws_sc.active().to_string(), sp_map_sc.clone())));
                }
            }
            || ()
        });
    }

    // アクティブタブIDをlocalStorageに保存
    {
        let aid = active_sheet_id.clone();
        use_effect_with((*aid).clone(), move |aid_val| {
            if let Some(id) = aid_val { set_account_storage(ACTIVE_TAB_KEY, id); }
            || ()
        });
    }

    {
        let is_auth = is_authenticated.clone(); let is_ld = is_loading.clone();
        let is_file_open = is_file_open_dialog_visible.clone(); let is_prev = is_preview_visible.clone();
        let is_help = is_help_visible.clone(); let is_logout_conf = is_logout_confirm_visible.clone();
        let has_del = pending_delete_category.clone(); let has_conf = conflict_queue.clone();
        let has_nc = name_conflict_queue.clone(); let has_fall = fallback_queue.clone();
        let is_imp_lock = is_import_lock.clone();
        let is_drop = is_category_dropdown_open.clone(); let last_obscured = use_state(|| true);
        let atref_obscured = active_terminal_ref.clone();
        use_effect_with( ((is_auth, is_ld, is_file_open, is_prev, is_help, is_logout_conf), (has_del, has_conf, has_nc, has_fall, is_imp_lock, is_drop)), move |deps| {
                let ((auth, ld, file_open, prev, help, logout_conf), (del, conf, nc, fall, imp_lock, drop_open)) = deps;
                let obscured = !**auth || **ld || **file_open || **prev || **help || **logout_conf || (*del).is_some() || !(*conf).is_empty() || !(*nc).is_empty() || !(*fall).is_empty() || **imp_lock || **drop_open;
                if *last_obscured && !obscured {
                    if let Some(ref tid) = *atref_obscured.borrow() {
                        crate::js_interop::terminal_focus(tid);
                    } else {
                        focus_editor();
                    }
                }
                last_obscured.set(obscured); || ()
            }
        );
    }

    // 新規ターミナルを起動する共通処理（タブバーのドロップダウン / ステータスバーのボタン / Alt+T）
    let on_new_terminal_cb = {
        let tids_ref = terminal_ids_ref.clone();
        let counter = terminal_counter.clone();
        let atid = active_terminal_id.clone();
        let atref = active_terminal_ref.clone();
        let ttids = terminal_tab_ids.clone();
        let ts = terminal_split_enabled.clone();
        let ts_ref = terminal_split_ref.clone();
        let ssf = skip_split_fade.clone();
        let to_ref = tab_order_ref.clone();
        let last_term = last_terminal_ref.clone();
        let tp_map = terminal_project_map.clone();
        let apr_term = active_project_ref.clone();
        Callback::from(move |_: ()| {
            let mut c = counter.borrow_mut();
            *c += 1;
            let tid = format!("__TERM__{}", *c);
            tids_ref.borrow_mut().push(tid.clone());
            ttids.set(tids_ref.borrow().clone());
            // 起動したターミナルは現在のプロジェクトに属する
            tp_map.borrow_mut().insert(tid.clone(), (*apr_term.borrow()).clone());
            // ターミナルは左端固定のドロップダウンに入るため、
            // タブの並び順（tab_order）には末尾へ追加するだけでよい
            to_ref.borrow_mut().push(tid.clone());
            // 新規ターミナルは非スプリット状態で開く（フェードなし）
            *ssf.borrow_mut() = true;
            ts.set(false);
            *ts_ref.borrow_mut() = false;
            atid.set(Some(tid.clone()));
            *atref.borrow_mut() = Some(tid.clone());
            *last_term.borrow_mut() = Some(tid);
        })
    };

    // 既存のターミナルを表示する共通処理（タブ選択 / Alt+T / ドロップダウン）
    let on_show_terminal_cb = {
        let aid_ref = active_id_ref.clone();
        let rs = sheets_ref.clone();
        let atid = active_terminal_id.clone();
        let atref = active_terminal_ref.clone();
        let ts = terminal_split_enabled.clone();
        let ts_ref = terminal_split_ref.clone();
        let ts_map = terminal_split_map.clone();
        let ssf = skip_split_fade.clone();
        let tse = terminal_split_edit_mode.clone();
        let tse_ref = terminal_split_edit_ref.clone();
        let sps = split_pane_sheet_id.clone();
        let sps_ref = split_pane_sheet_id_ref.clone();
        let last_term = last_terminal_ref.clone();
        Callback::from(move |new_id: String| {
            // 現在がターミナルならそのスプリット状態を保存、シートならシートの is_split を保存
            let prev_term = (*atref.borrow()).clone();
            if let Some(ref prev_tid) = prev_term {
                ts_map.borrow_mut().insert(
                    prev_tid.clone(),
                    (*ts_ref.borrow(), *tse_ref.borrow(), (*sps_ref.borrow()).clone()),
                );
            } else if let Some(sheet_id) = (*aid_ref.borrow()).clone() {
                let mut us = (*rs.borrow()).clone();
                if let Some(sheet) = us.iter_mut().find(|x| x.id == sheet_id) {
                    sheet.is_split = *ts_ref.borrow();
                }
                *rs.borrow_mut() = us;
            }
            // ターミナルのスプリット状態・編集モード・ペインシートIDを復元（フェードなし）
            let (terminal_split, terminal_edit, pane_sheet) =
                ts_map.borrow().get(&new_id).cloned().unwrap_or((false, false, None));
            *ssf.borrow_mut() = true;
            ts.set(terminal_split);
            *ts_ref.borrow_mut() = terminal_split;
            *tse_ref.borrow_mut() = terminal_edit;
            tse.set(terminal_edit);
            sps.set(pane_sheet.clone());
            *sps_ref.borrow_mut() = pane_sheet;
            atid.set(Some(new_id.clone()));
            *atref.borrow_mut() = Some(new_id.clone());
            *last_term.borrow_mut() = Some(new_id);
        })
    };

    {
                let is_auth = is_authenticated.clone(); let is_file_open = is_file_open_dialog_visible.clone();
                let is_preview = is_preview_visible.clone(); let is_help = is_help_visible.clone();
                let pending_del = pending_delete_category.clone();
                let conflicts = conflict_queue.clone(); let fallbacks = fallback_queue.clone(); let sp = is_suppressing_changes.clone();
                let is_logout_conf = is_logout_confirm_visible.clone();
                let ncq_esc = name_conflict_queue.clone(); let is_imp_lock = is_import_lock.clone();
                let oi_cb = on_import_cb.clone(); let is_drop_ev = is_category_dropdown_open.clone();
                let is_settings_ev = is_settings_visible.clone();
                let is_fd_sub = is_file_dialog_sub_active.clone(); let is_creating_cat_ev = is_creating_category.clone();
                let is_ld_ev = is_loading.clone(); let is_fo_ev = is_fading_out.clone();
                let lmk_ev = loading_message_key.clone();
                let plr_ev = pending_local_reload.clone();
                let os_cb_ev = on_save_cb.clone(); let sheets_ev = sheets.clone();
                let aid_ev = active_sheet_id.clone();
                let file_close_trigger_ev = file_close_trigger.clone();
                let close_preview_ev = close_preview.clone();
                let preview_overlay_opacity_ev = preview_overlay_opacity.clone();
                let sheets_ref_ev = sheets_ref.clone();
                let active_id_ref_ev = active_id_ref.clone();
                let saving_id_ref_ev = saving_id_ref.clone();
                let ncid_ev = no_category_folder_id.clone();
                let pending_close_tab_ev = pending_close_tab.clone();
                let terminal_ids_ref_ev = terminal_ids_ref.clone();
                let active_terminal_id_ev = active_terminal_id.clone();
                let active_terminal_ref_ev = active_terminal_ref.clone();
                let tab_order_ref_ev = tab_order_ref.clone();
                let pfs_ev = preview_font_size.clone();
                let pending_close_unsynced_tab_ev = pending_close_unsynced_tab.clone();
                let nc_ev = network_connected.clone();
                let pending_save_close_tab_ev = pending_save_close_tab.clone();
                let is_tab_select_ev = is_tab_select_dialog_visible.clone();
                let is_split_close_ev = is_split_close_dialog_visible.clone();
                let split_pane_sheet_id_ev = split_pane_sheet_id.clone();
                let split_pane_sheet_id_ref_ev = split_pane_sheet_id_ref.clone();
                let split_content_opacity_ev = split_content_opacity.clone();
                let terminal_split_ev = terminal_split_enabled.clone();
                let terminal_split_ref_ev = terminal_split_ref.clone();
                let terminal_split_map_ev = terminal_split_map.clone();
                let skip_split_fade_ev = skip_split_fade.clone();
                let terminal_split_edit_ev = terminal_split_edit_mode.clone();
                let terminal_split_edit_ref_ev = terminal_split_edit_ref.clone();
                let tci_ev = tab_closing_id.clone();
                let tfs_ev = terminal_font_size.clone();
                let tfs_ref_ev = terminal_font_size_ref.clone();
                let font_step_ev = font_step_ref.clone();
                let is_guest_mode_ev = is_guest_mode.clone();
                let is_project_ev = is_project_dialog_visible.clone();
                let project_close_ev = project_dialog_close_trigger.clone();
                let app_folder_ev = (*leaf_data_folder_id).clone();
                let is_switcher_ev = is_project_switcher_visible.clone();
                let tab_menu_close_ev = tab_menu_close_trigger.clone();
                let new_term_ev = on_new_terminal_cb.clone();
                let tp_map_ev = terminal_project_map.clone();
                let active_project_ev = active_project_ref.clone();
                let ps_key_ev = (*project_store).clone();
                let sp_map_key_ev = sheet_project_map.clone();
                let show_term_ev = on_show_terminal_cb.clone();
                let last_term_ev = last_terminal_ref.clone();
                let is_tab_menu_open_ev = *is_tab_menu_open;
                let switcher_close_ev = project_switcher_close_trigger.clone();
                let is_sticky_ev = is_sticky_composer_visible.clone();
                // 作成画面か編集画面が開いている間は、他のショートカットを付箋側に譲る
                let sticky_open_ev = *is_sticky_composer_visible || (*editing_sticky_note).is_some();
                let is_sticky_board_ev = is_sticky_board_visible.clone();
                // デフォルトプロジェクトが常に開いているため Alt+R は常に有効
                let has_active_project_ev = true;
                let is_char_code_ev = is_char_code_visible.clone();
                let char_code_char_ev = char_code_char.clone();
                let is_sheet_info_ev = is_sheet_info_visible.clone();
                let local_auto_save_ref_ev = local_auto_save_ref.clone();
                let is_preview_search_ev = is_preview_search_visible.clone();
                let preview_search_ref_ev = preview_search_ref.clone();
                let is_editor_search_ev = is_editor_search_visible.clone();
                let editor_search_ref_ev = editor_search_ref.clone();
                let editor_search_pane_ev = editor_search_pane.clone();
                use_effect_with((*is_auth, (*is_file_open, *is_preview, *is_help, *is_logout_conf, *is_imp_lock, *is_drop_ev, *is_fd_sub, *is_creating_cat_ev, *is_ld_ev, *is_fo_ev, *is_tab_select_ev, *is_split_close_ev), ((*pending_del).is_some(), !(*conflicts).is_empty(), !(*fallbacks).is_empty(), !(*ncq_esc).is_empty(), *is_settings_ev, *is_project_ev, app_folder_ev.is_some(), *is_switcher_ev, has_active_project_ev, is_tab_menu_open_ev, sticky_open_ev, *is_sticky_board_ev)), move |deps| {
                    let (auth, (file_open, _preview, help, logout_conf, imp_lock, drop_open, fd_sub, is_creating_cat, is_loading, is_fading_out, is_tab_select, is_split_close_dialog), (has_del, has_conf, has_fall, has_nc, settings_open, project_open, has_app_folder, switcher_open, has_active_project, tab_menu_open, sticky_open, _sticky_board_visible)) = *deps;
                    if !auth { return Box::new(|| ()) as Box<dyn FnOnce()>; }
                    let window = web_sys::window().unwrap();
                    let is_file_open_c = is_file_open.clone(); let is_preview_c = is_preview.clone();
                    let is_help_c = is_help.clone(); let pending_del_c = pending_del.clone();
                    let is_settings_c = is_settings_ev.clone(); 
                    let conflicts_c = conflicts.clone(); let fallbacks_c = fallbacks.clone(); 
                    let sp_c = sp.clone();
                    let is_logout_conf_c = is_logout_conf.clone(); let ncq_esc_c = ncq_esc.clone();
                    let oi_c = oi_cb.clone(); let is_drop_c = is_drop_ev.clone();
                    let is_creating_cat_c = is_creating_cat_ev.clone();
                    let os_c = os_cb_ev.clone(); let sheets_c = sheets_ev.clone();
                    // Alt+Shift+R（Drive からの再読み込み）で既存の同期チェックを呼ぶためのハンドル
                    let ild_reload = is_ld_ev.clone(); let ifo_reload = is_fo_ev.clone();
                    let lmk_reload = lmk_ev.clone(); let cq_reload = conflicts.clone();
                    let plr_reload = plr_ev.clone();
                    let aid_c = aid_ev.clone();
                    let las_c = local_auto_save_ref_ev.clone();
                    let file_close_trigger_c = file_close_trigger_ev.clone();
                    let _close_preview_c = close_preview_ev.clone();
                    let preview_overlay_opacity_c = preview_overlay_opacity_ev.clone();
                    let rs_c = sheets_ref_ev.clone();
                    let aid_ref_c = active_id_ref_ev.clone();
                    let saving_ref_c = saving_id_ref_ev.clone();
                    let ncid_c = ncid_ev.clone();
                    let pending_close_tab_c = pending_close_tab_ev.clone();
                    let term_ids_ref_c = terminal_ids_ref_ev.clone();
                    let atid_c = active_terminal_id_ev.clone();
                    let atref_c = active_terminal_ref_ev.clone();
                    let tab_order_ref_c = tab_order_ref_ev.clone();
                    let tci_c = tci_ev.clone();
                    let pfs_c = pfs_ev.clone();
                    let pending_close_unsynced_c = pending_close_unsynced_tab_ev.clone();
                    let nc_c = nc_ev.clone();
                    let pending_save_close_c = pending_save_close_tab_ev.clone();
                    let is_tab_select_c = is_tab_select_ev.clone();
                    let is_split_close_c = is_split_close_ev.clone();
                    let split_pane_sheet_id_c = split_pane_sheet_id_ev.clone();
                    let split_pane_sheet_id_ref_c = split_pane_sheet_id_ref_ev.clone();
                    let terminal_split_c = terminal_split_ev.clone();
                    let terminal_split_ref_c = terminal_split_ref_ev.clone();
                    let ts_map_c = terminal_split_map_ev.clone();
                    let ssf_c = skip_split_fade_ev.clone();
                    let terminal_split_edit_c = terminal_split_edit_ev.clone();
                    let terminal_split_edit_ref_c = terminal_split_edit_ref_ev.clone();
                    let tfs_c = tfs_ev.clone();
                    let tfs_ref_c = tfs_ref_ev.clone();
                    let font_step_c = font_step_ev.clone();
                    let split_content_opacity_c = split_content_opacity_ev.clone();
                    let is_guest_c = is_guest_mode_ev.clone();
                    let is_project_c = is_project_ev.clone();
                    let project_close_c = project_close_ev.clone();
                    let is_switcher_c = is_switcher_ev.clone();
                    let tab_menu_close_c = tab_menu_close_ev.clone();
                    let new_term_c = new_term_ev.clone();
                    let tp_map_c = tp_map_ev.clone();
                    let active_project_c = active_project_ev.clone();
                    // キーハンドラは長命なので、プロジェクトIDは都度 ref から読む
                    let apr_kc = active_project_c.clone();
                    let ps_kc = ps_key_ev.clone();
                    let sp_map_kc = sp_map_key_ev.clone();
                    let tp_map_kc = tp_map_ev.clone();
                    let show_term_c = show_term_ev.clone();
                    let last_term_c = last_term_ev.clone();
                    let switcher_close_c = switcher_close_ev.clone();
                    let is_sticky_c = is_sticky_ev.clone();
                    let is_sticky_board_c = is_sticky_board_ev.clone();
                    let is_char_code_c = is_char_code_ev.clone();
                    let char_code_char_c = char_code_char_ev.clone();
                    let is_sheet_info_c = is_sheet_info_ev.clone();
                    let is_preview_search_c = is_preview_search_ev.clone();
                    let preview_search_ref_c = preview_search_ref_ev.clone();
                    let is_editor_search_c = is_editor_search_ev.clone();
                    let editor_search_ref_c = editor_search_ref_ev.clone();
                    let editor_search_pane_c = editor_search_pane_ev.clone();
                    let mut opts = EventListenerOptions::run_in_capture_phase(); opts.passive = false;
                    let listener = EventListener::new_with_options(&window, "keydown", opts, move |e| {
                        let ke = e.unchecked_ref::<web_sys::KeyboardEvent>();
                        let key = ke.key(); let code = ke.code();
                        // Cmd/Ctrl 併用時はアプリショートカットとして扱わない（DevTools の Cmd+Opt+I 等を通す）
                        let modifier_active = ke.alt_key() && !ke.meta_key() && !ke.ctrl_key();
                        let is_dialog_open = file_open || help || has_del || has_conf || has_fall || logout_conf || has_nc || drop_open || is_loading || is_fading_out || is_creating_cat || settings_open || is_tab_select || is_split_close_dialog || project_open || switcher_open || sticky_open;
                        let is_overlay_active = is_dialog_open || imp_lock;
                        let key_lower = key.to_lowercase();
                        let is_l_key = code == "KeyL" || key_lower == "l" || key_lower == "¬";
                        let is_h_key = code == "KeyH" || key_lower == "h" || key_lower == "˙";
                        let is_m_key = code == "KeyM" || key_lower == "m" || key_lower == "µ";
                        let is_e_key = code == "KeyE" || key_lower == "e" || key_lower == "´";
                        let is_c_key = code == "KeyC" || key_lower == "c" || key == "©";
                        let is_i_key = code == "KeyI" || key_lower == "i" || key_lower == "ˆ";
                        let is_o_key = code == "KeyO" || key_lower == "o" || key_lower == "ø";
                        let is_f_key = code == "KeyF" || key_lower == "f" || key_lower == "ƒ";
                        // macOS では Option+P が "π"、Option+Shift+P が "∏" になるため
                        // key だけでは判定できない。keyCode も見て取りこぼしを防ぐ。
                        // Shift の有無は問わない（環境によっては OS 側が Option+P を横取りするため、
                        // Alt+Shift+P を代替として使えるようにしておく）。
                        let is_p_key = code == "KeyP" || key_lower == "p" || key_lower == "π"
                            || key_lower == "∏" || ke.key_code() == 80;
                        // macOS では Option+R が "®" になる
                        let is_r_key = code == "KeyR" || key_lower == "r" || key_lower == "®"
                            || ke.key_code() == 82;
                        // macOS では Option+K が "˚" になる
                        let is_k_key = code == "KeyK" || key_lower == "k" || key == "˚" || ke.key_code() == 75;
                        let is_plus_key = code == "Equal" || key == "=" || key == "+" || key == "≠";
                        let is_minus_key = code == "Minus" || key == "-" || key == "–";
                        let is_toggle_shortcut = modifier_active && (is_l_key || is_h_key || is_m_key);
                        let is_font_size_shortcut = modifier_active && (is_plus_key || is_minus_key);
                        // Modifier+アプリショートカットキーはブラウザデフォルト動作を先にブロック
                        // 注意: Cmd+N, Cmd+W はブラウザが最優先で処理するため preventDefault では防げない
                        if modifier_active {
                            let is_app_key = is_l_key || is_h_key || is_m_key || is_plus_key || is_minus_key
                                || code == "KeyN" || code == "KeyS" || code == "KeyO" || code == "KeyF" || code == "KeyW"
                                || code == "BracketLeft" || code == "BracketRight"
                                || code == "Comma" || code == "KeyT" || code == "KeyE" || code == "KeyI"
                                || code == "KeyP" || code == "KeyR" || code == "KeyK";
                            if is_app_key { e.prevent_default(); e.stop_immediate_propagation(); }
                        }
                        if is_loading || is_fading_out { e.prevent_default(); e.stop_immediate_propagation(); return; }

                        // 付箋メモの入力中（作成画面・貼り付けたメモの編集）は、Esc や Enter などの
                        // キーを付箋側の処理に任せる（Esc でプレビューが閉じる等を防ぐ）
                        let in_sticky_note = e
                            .target()
                            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                            .map(|el| el.has_attribute("data-leaf-sticky"))
                            .unwrap_or(false);
                        if sticky_open || (in_sticky_note && !modifier_active) {
                            return;
                        }

                        // Alt + K: 付箋メモの作成画面を開く（docs/STICKY_NOTES_SPEC.md）
                        // Alt + Shift + K: 付箋専用の列の表示／非表示を切り替える
                        if modifier_active && is_k_key && !is_overlay_active {
                            e.prevent_default(); e.stop_immediate_propagation();
                            if ke.shift_key() {
                                let visible = !*is_sticky_board_c;
                                set_account_storage(STICKY_BOARD_KEY, crate::components::sticky_notes::sticky_board_storage_value(visible));
                                is_sticky_board_c.set(visible);
                            } else {
                                is_sticky_c.set(true);
                            }
                            return;
                        }

                        // タブバーの固定タブのドロップダウンが開いている時、Esc は
                        // それを閉じるだけに使う（プレビューの解除などに取られないよう最優先で処理する）
                        if key == "Escape" && tab_menu_open {
                            e.prevent_default(); e.stop_immediate_propagation();
                            tab_menu_close_c.set(*tab_menu_close_c + 1);
                            return;
                        }
                        
                        // Alt + L
                        // [シート] 編集 ↔ フル画面プレビュー のトグル（スプリット状態は変えない）
                        // [ターミナル] フル画面ターミナル ↔ スプリットプレビュー のトグル（フル画面時はタブ選択ダイアログ経由）
                        // ターミナルスプリットの判定: split_pane_sheet_id が Some = ターミナルから開いたスプリット
                        if modifier_active && is_l_key && !is_overlay_active {
                            e.prevent_default(); e.stop_immediate_propagation();
                            let split_open = *terminal_split_ref_c.borrow();
                            let is_terminal_ctx = atref_c.borrow().is_some()
                                || (split_open && (*split_pane_sheet_id_c).is_some());
                            if is_terminal_ctx {
                                if split_open {
                                    // ターミナルスプリット中 → 閉じる
                                    *terminal_split_ref_c.borrow_mut() = false;
                                    terminal_split_c.set(false);
                                    split_pane_sheet_id_c.set(None);
                                    *split_pane_sheet_id_ref_c.borrow_mut() = None;
                                    // ts_map のエントリも更新してシートのロック解除
                                    if let Some(tid) = atref_c.borrow().as_ref().cloned() {
                                        ts_map_c.borrow_mut().insert(tid, (false, false, None));
                                    }
                                } else {
                                    // スプリット未表示 → タブ選択ダイアログ
                                    if aid_ref_c.borrow().is_some() {
                                        is_tab_select_c.set(true);
                                    }
                                }
                            } else {
                                // シートがアクティブ: フル画面プレビュー切り替え
                                let new_val = !*is_preview_c;
                                if new_val {
                                    is_preview_c.set(true);
                                    preview_overlay_opacity_c.set(false);
                                    let op_c = preview_overlay_opacity_c.clone();
                                    gloo::timers::callback::Timeout::new(10, move || { op_c.set(true); }).forget();
                                } else {
                                    preview_overlay_opacity_c.set(false);
                                    let iv_c = is_preview_c.clone();
                                    gloo::timers::callback::Timeout::new(300, move || { iv_c.set(false); focus_editor(); }).forget();
                                }
                                if let Some(id) = (*aid_ref_c.borrow()).clone() {
                                    let mut us = (*rs_c.borrow()).clone();
                                    if let Some(sheet) = us.iter_mut().find(|s| s.id == id) {
                                        sheet.is_preview = new_val;
                                        let js = sheet.to_js();
                                        let ser = serde_wasm_bindgen::Serializer::json_compatible();
                                        if let Ok(v) = js.serialize(&ser) { spawn_local(async move { let _ = save_sheet(v).await; }); }
                                    }
                                    *rs_c.borrow_mut() = us.clone();
                                    sheets_c.set(us);
                                }
                            }
                            return;
                        }

                        // Alt + E
                        // [シート] フル画面編集 ↔ スプリット（左:編集、右:プレビュー） のトグル
                        // [ターミナル] スプリット中のみ、プレビュー ↔ Ace編集モード のトグル
                        // ターミナルがスプリット中はシートのプレビュー状態に関わらず通す
                        let terminal_split_active = atref_c.borrow().is_some() && *terminal_split_ref_c.borrow();
                        if modifier_active && is_e_key && !is_overlay_active && (!_preview || terminal_split_active) {
                            e.prevent_default(); e.stop_immediate_propagation();
                            let split_open = *terminal_split_ref_c.borrow();
                            if atref_c.borrow().is_some() {
                                // ターミナルがアクティブ: スプリット中のみAce編集モードをトグル（300msフェード）
                                if split_open {
                                    let new_val = !*terminal_split_edit_ref_c.borrow();
                                    *terminal_split_edit_ref_c.borrow_mut() = new_val;
                                    // 編集モード終了時の保存は destroy_split_editor 経由の
                                    // split-editor-changed { final: true } ディスパッチに委譲する。
                                    // ここで get_split_editor_content を呼ぶと _splitEditor 未初期化の
                                    // タイミング（連打など）で空文字列を誤保存してしまうため。
                                    // フェードアウト → モード切替 → フェードイン
                                    split_content_opacity_c.set(false);
                                    let tse_c2 = terminal_split_edit_c.clone();
                                    let atref_c2 = atref_c.clone();
                                    let sco_c = split_content_opacity_c.clone();
                                    gloo::timers::callback::Timeout::new(300, move || {
                                        tse_c2.set(new_val);
                                        if !new_val {
                                            if let Some(tid) = atref_c2.borrow().as_ref().cloned() {
                                                crate::js_interop::terminal_focus(&tid);
                                            }
                                        }
                                        let sco_c2 = sco_c.clone();
                                        gloo::timers::callback::Timeout::new(10, move || {
                                            sco_c2.set(true);
                                        }).forget();
                                    }).forget();
                                }
                                // スプリット未表示時は何もしない
                            } else {
                                // シートがアクティブ: スプリットプレビューのトグル（Web/Desktop共通）
                                if split_open {
                                    *terminal_split_ref_c.borrow_mut() = false;
                                    terminal_split_c.set(false);
                                    split_pane_sheet_id_c.set(None);
                                    *split_pane_sheet_id_ref_c.borrow_mut() = None;
                                } else if aid_ref_c.borrow().is_some() {
                                    split_pane_sheet_id_c.set(None);
                                    *split_pane_sheet_id_ref_c.borrow_mut() = None;
                                    *terminal_split_ref_c.borrow_mut() = true;
                                    terminal_split_c.set(true);
                                }
                            }
                            return;
                        }

                        // Alt + [ / ] : タブ切り替え（全画面プレビューモード含む全モードで有効）
                        if modifier_active && (code == "BracketLeft" || code == "BracketRight") && !is_overlay_active {
                            e.prevent_default(); e.stop_immediate_propagation();
                            let is_bracket_left = code == "BracketLeft";
                            let current_sheets = (*rs_c.borrow()).clone();
                            // 切り替え対象は現在のプロジェクトのタブだけに絞る
                            let all_tab_ids: Vec<String> = project_scoped_order(
                                &tab_order_ref_c.borrow(),
                                &rs_c.borrow(),
                                &apr_kc.borrow(),
                                &sp_map_kc.borrow(),
                                &tp_map_kc.borrow(),
                                &ps_kc,
                            );
                            if all_tab_ids.len() <= 1 { return; }
                            let current_id = if let Some(ref tid) = *atref_c.borrow() {
                                tid.clone()
                            } else if let Some(ref sid) = *aid_ref_c.borrow() {
                                sid.clone()
                            } else { return; };
                            if let Some(cur_idx) = all_tab_ids.iter().position(|id| *id == current_id) {
                                // ロックされたシートをスキップしながら次のタブを探す
                                let len = all_tab_ids.len();
                                let mut new_idx = cur_idx;
                                let ts_map_snap = ts_map_c.borrow().clone();
                                for _ in 0..len {
                                    new_idx = if is_bracket_left {
                                        if new_idx == 0 { len - 1 } else { new_idx - 1 }
                                    } else {
                                        if new_idx == len - 1 { 0 } else { new_idx + 1 }
                                    };
                                    let candidate = &all_tab_ids[new_idx];
                                    // ターミナルタブ、または非ロックのシートタブなら採用
                                    if candidate.starts_with("__TERM__")
                                        || !is_sheet_locked_by_terminal(candidate, &ts_map_snap) {
                                        break;
                                    }
                                }
                                let new_id = all_tab_ids[new_idx].clone();
                                if new_id == current_id { return; }
                                if new_id.starts_with("__TERM__") {
                                    // 現在のタブのスプリット状態を保存
                                    if current_id.starts_with("__TERM__") {
                                        ts_map_c.borrow_mut().insert(current_id.clone(), (*terminal_split_ref_c.borrow(), *terminal_split_edit_ref_c.borrow(), (*split_pane_sheet_id_ref_c.borrow()).clone()));
                                    } else {
                                        let mut us = current_sheets.clone();
                                        if let Some(sheet) = us.iter_mut().find(|x| x.id == current_id) {
                                            sheet.is_split = *terminal_split_ref_c.borrow();
                                        }
                                        *rs_c.borrow_mut() = us;
                                    }
                                    // ターミナルのスプリット状態・編集モード・ペインシートIDを復元（フェードなし）
                                    let (terminal_split, terminal_edit, pane_sheet) = ts_map_c.borrow().get(&new_id).cloned().unwrap_or((false, false, None));
                                    *ssf_c.borrow_mut() = true;
                                    terminal_split_c.set(terminal_split);
                                    *terminal_split_ref_c.borrow_mut() = terminal_split;
                                    *terminal_split_edit_ref_c.borrow_mut() = terminal_edit;
                                    terminal_split_edit_c.set(terminal_edit);
                                    split_pane_sheet_id_c.set(pane_sheet.clone());
                                    *split_pane_sheet_id_ref_c.borrow_mut() = pane_sheet;
                                    atid_c.set(Some(new_id));
                                } else {
                                    let was_on_terminal = current_id.starts_with("__TERM__");
                                    if was_on_terminal {
                                        ts_map_c.borrow_mut().insert(current_id.clone(), (*terminal_split_ref_c.borrow(), *terminal_split_edit_ref_c.borrow(), (*split_pane_sheet_id_ref_c.borrow()).clone()));
                                        // シートに戻る際は編集モードとペインシートIDをリセット
                                        *terminal_split_edit_ref_c.borrow_mut() = false;
                                        terminal_split_edit_c.set(false);
                                        split_pane_sheet_id_c.set(None);
                                        *split_pane_sheet_id_ref_c.borrow_mut() = None;
                                    }
                                    atid_c.set(None);
                                    sp_c.set(true);
                                    if !was_on_terminal {
                                        // Undo履歴を保存
                                        crate::js_interop::save_undo_state(&current_id);
                                        let editor_state = crate::js_interop::get_editor_state();
                                        let preview_scroll = web_sys::window()
                                            .and_then(|w| w.document())
                                            .and_then(|d| {
                                                d.query_selector(".absolute.inset-0.overflow-y-auto").ok().flatten()
                                                    .or_else(|| d.get_element_by_id("split-preview-scroll"))
                                            })
                                            .map(|el| el.scroll_top() as f64)
                                            .unwrap_or(0.0);
                                        let cur_c_val = get_editor_content();
                                        if let Some(cur_c) = cur_c_val.as_string() {
                                            let mut us = current_sheets.clone();
                                            let mut should_drive_save = false;
                                            if let Some(sheet) = us.iter_mut().find(|x| x.id == current_id) {
                                                sheet.editor_state = Some(editor_state);
                                                sheet.preview_scroll_top = preview_scroll;
                                                sheet.is_split = *terminal_split_ref_c.borrow(); // スプリット状態を保存
                                                if sheet.content != cur_c {
                                                    sheet.content = cur_c.clone();
                                                    if sheet.drive_id.is_some() || sheet.guid.is_some() { sheet.is_modified = true; }
                                                }
                                                if sheet.is_modified {
                                                    sheet.temp_content = Some(sheet.content.clone());
                                                    sheet.temp_timestamp = Some(js_sys::Date::now() as u64);
                                                    let js = sheet.to_js();
                                                    let ser = serde_wasm_bindgen::Serializer::json_compatible();
                                                    if let Ok(v) = js.serialize(&ser) { spawn_local(async move { let _ = save_sheet(v).await; }); }
                                                    let is_drive = (sheet.category != "__LOCAL__" && !sheet.category.is_empty())
                                                        || (sheet.category != "__LOCAL__" && sheet.category.is_empty() && !sheet.title.starts_with("Untitled.txt"))
                                                        || (sheet.category == "__LOCAL__" && *las_c.borrow());
                                                    if is_drive {
                                                        should_drive_save = true;
                                                    }
                                                }
                                            }
                                            *rs_c.borrow_mut() = us.clone();
                                            sheets_c.set(us);
                                            // aid 切替前に Drive 保存を発火（override_id で current_id を明示指定）
                                            if should_drive_save {
                                                os_c.emit((false, Some(current_id.clone())));
                                            }
                                        }
                                    }
                                    let sheets_list = (*rs_c.borrow()).clone();
                                    if let Some(sheet) = sheets_list.iter().find(|s| s.id == new_id) {
                                        crate::js_interop::activate_sheet_session(&new_id, &sheet.content, &sheet.title);
                                        if let Some(ref state) = sheet.editor_state {
                                            crate::js_interop::set_editor_state(state);
                                        }
                                        if sheet.drive_id.is_none() && sheet.guid.is_none() {
                                            if sheet.category == "__LOCAL__" { set_gutter_status("local"); } else { set_gutter_status("unsaved"); }
                                        } else if sheet.is_modified { set_gutter_status("unsaved"); } else { set_gutter_status("none"); }
                                        is_preview_c.set(sheet.is_preview);
                                        // シートのスプリット状態を復元（フェードなし）
                                        *ssf_c.borrow_mut() = true;
                                        terminal_split_c.set(sheet.is_split);
                                        *terminal_split_ref_c.borrow_mut() = sheet.is_split;
                                    }
                                    aid_c.set(Some(new_id.clone()));
                                    *aid_ref_c.borrow_mut() = Some(new_id);
                                    let sp_inner = sp_c.clone();
                                    Timeout::new(100, move || { sp_inner.set(false); focus_editor(); }).forget();
                                }
                            }
                            return;
                        }

                        // Markdownモード中のキー操作（全画面プレビューのみ・分割モード・ターミナルアクティブ時は除く）
                        if _preview && !is_overlay_active && atref_c.borrow().is_none() {
                            let search_open = *preview_search_ref_c.borrow();
                            // 検索バー表示中の ESC は検索バーのみを閉じる（プレビューは維持）
                            if search_open && key == "Escape" {
                                e.prevent_default(); e.stop_immediate_propagation();
                                is_preview_search_c.set(false);
                                return;
                            }
                            // ESCで編集モードに戻る
                            if key == "Escape" {
                                e.prevent_default(); e.stop_immediate_propagation();
                                // フェードアウト
                                preview_overlay_opacity_c.set(false);
                                let iv_esc = is_preview_c.clone();
                                gloo::timers::callback::Timeout::new(300, move || { iv_esc.set(false); focus_editor(); }).forget();
                                // アクティブシートのis_previewを更新
                                if let Some(id) = (*aid_ref_c.borrow()).clone() {
                                    let mut us = (*rs_c.borrow()).clone();
                                    if let Some(sheet) = us.iter_mut().find(|s| s.id == id) {
                                        sheet.is_preview = false;
                                        let js = sheet.to_js();
                                        let ser = serde_wasm_bindgen::Serializer::json_compatible();
                                        if let Ok(v) = js.serialize(&ser) { spawn_local(async move { let _ = save_sheet(v).await; }); }
                                    }
                                    *rs_c.borrow_mut() = us.clone();
                                    sheets_c.set(us);
                                }
                                return;
                            }

                            let is_up = key == "PageUp";
                            let is_down = key == "PageDown";
                            let is_arrow_up = key == "ArrowUp";
                            let is_arrow_down = key == "ArrowDown";
                            let is_space = key == " ";
                            let is_home = key == "Home";
                            let is_end = key == "End";

                            // Alt+フォントサイズ変更はプレビュー用に処理
                            if modifier_active && is_font_size_shortcut {
                                e.prevent_default(); e.stop_immediate_propagation();
                                let current = get_account_storage(PREVIEW_FONT_SIZE_KEY)
                                    .and_then(|s| s.parse::<i32>().ok())
                                    .unwrap_or(14);
                                let delta = if is_plus_key { 1 } else { -1 };
                                let new_size = std::cmp::max(8, std::cmp::min(72, current + delta));
                                pfs_c.set(new_size);
                                set_account_storage(PREVIEW_FONT_SIZE_KEY, &new_size.to_string());
                                return;
                            }
                            // Alt+F: プレビュー内検索バーのトグル（Aceの検索はプレビューでは使えない）
                            // 検索バーは全画面プレビューにのみ描画されるため、分割中は対象外
                            if modifier_active && is_f_key && !*terminal_split_ref_c.borrow() {
                                e.prevent_default(); e.stop_immediate_propagation();
                                is_preview_search_c.set(!search_open);
                                return;
                            }
                            // 検索バー表示中の通常キーは入力欄へ委譲（Alt系ショートカットは従来処理）
                            if search_open && !modifier_active {
                                return;
                            }
                            // Alt+許可ショートカットのみ通す（L,H,M,O,[,],W,,,フォントサイズ）
                            if modifier_active {
                                let is_allowed = is_l_key || is_h_key || is_m_key || is_o_key
                                    || is_p_key || is_r_key
                                    || code == "BracketLeft" || code == "BracketRight"
                                    || code == "KeyW" || code == "Comma"
                                    || code == "KeyN" || code == "KeyT";
                                if is_allowed {
                                    // 検索バーを開いたまま他の操作へ移る場合は閉じる
                                    if search_open { is_preview_search_c.set(false); }
                                    /* fall through to normal shortcut handling */
                                } else {
                                    e.prevent_default(); e.stop_immediate_propagation();
                                    return;
                                }
                            }
                            // スクロール操作
                            else if is_up || is_down || is_arrow_up || is_arrow_down || is_home || is_end || is_space {
                                e.prevent_default(); e.stop_immediate_propagation();
                                if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
                                    if let Ok(Some(el)) = doc.query_selector(".absolute.inset-0.overflow-y-auto") {
                                        let client_height = el.client_height();
                                        let current_scroll = el.scroll_top();
                                        if is_up { el.set_scroll_top(current_scroll - client_height / 2); }
                                        else if is_down || is_space { el.set_scroll_top(current_scroll + client_height / 2); }
                                        else if is_arrow_up { el.set_scroll_top(current_scroll - 40); }
                                        else if is_arrow_down { el.set_scroll_top(current_scroll + 40); }
                                        else if is_home { el.set_scroll_top(0); }
                                        else if is_end { el.set_scroll_top(el.scroll_height()); }
                                    }
                                }
                                return;
                            }
                            // Cmd / Ctrl 併用時はブラウザ標準のショートカット
                            // （コピー・検索・リロード等）を邪魔しない
                            else if ke.meta_key() || ke.ctrl_key() {
                                return;
                            }
                            // その他すべてのキー入力をブロック（エディタに渡さない）
                            else {
                                e.prevent_default(); e.stop_immediate_propagation();
                                return;
                            }
                        }

                        // Alt + Shift + T: 新規ターミナルを起動する
                        if modifier_active && code == "KeyT" && ke.shift_key() && !is_overlay_active {
                            if crate::js_interop::is_tauri() {
                                e.prevent_default(); e.stop_immediate_propagation();
                                new_term_c.emit(());
                                return;
                            }
                        }

                        // Alt + T: ターミナルが1つも起動していなければ起動して表示、
                        // 既に起動していれば最後に使っていたターミナルを表示する
                        if modifier_active && code == "KeyT" && !is_overlay_active {
                            if crate::js_interop::is_tauri() {
                                e.prevent_default(); e.stop_immediate_propagation();
                                let existing: Vec<String> = {
                                    let map = tp_map_c.borrow();
                                    term_ids_ref_c
                                        .borrow()
                                        .iter()
                                        .filter(|tid| map.get(*tid).map(|p| p == &*active_project_c.borrow()).unwrap_or(false))
                                        .cloned()
                                        .collect()
                                };
                                if existing.is_empty() {
                                    new_term_c.emit(());
                                } else {
                                    // 終了済みの ID が残っている場合に備えて存在確認する
                                    let target = (*last_term_c.borrow())
                                        .clone()
                                        .filter(|id| existing.contains(id))
                                        .or_else(|| existing.last().cloned());
                                    if let Some(id) = target {
                                        show_term_c.emit(id);
                                    }
                                }
                                return;
                            }
                        }

                        // Alt + , (設定) のトグル
                        if modifier_active && (code == "Comma" || key == ",") && (!is_overlay_active || settings_open) {
                            e.prevent_default(); e.stop_immediate_propagation();
                            let new_val = !settings_open;
                            is_settings_c.set(new_val);
                            if !new_val {
                                if let Some(ref tid) = *atref_c.borrow() {
                                    crate::js_interop::terminal_focus(tid);
                                } else {
                                    focus_editor();
                                }
                            }
                            return;
                        }

                        // Alt + M (FileOpen) のトグル
                        if modifier_active && is_m_key && (!is_overlay_active || *is_file_open_c) && !*is_guest_c {
                            e.prevent_default(); e.stop_immediate_propagation();
                            if *is_file_open_c {
                                // 閉じる時はダイアログのアニメーション付きclose処理をトリガー
                                file_close_trigger_c.set(*file_close_trigger_c + 1);
                            } else {
                                is_file_open_c.set(true); sp_c.set(true);
                            }
                            return;
                        }
                        
                        // Alt + P: プロジェクトダイアログのトグル。
                        // 設定を Drive のアプリケーションフォルダに置くため、
                        // ゲストモード・未ログインでは開かない。
                        if modifier_active && is_p_key && (!is_overlay_active || project_open) && !*is_guest_c {
                            e.prevent_default(); e.stop_immediate_propagation();
                            if project_open {
                                // 直接消すとアニメーションが飛ぶため、Esc と同じ
                                // ダイアログ側の閉じる処理を走らせる
                                project_close_c.set(*project_close_c + 1);
                            } else if has_app_folder {
                                is_project_c.set(true);
                            }
                            return;
                        }

                        // Alt + Shift + R: アクティブなシートを読み直す。
                        // Drive のシートは Drive から、ローカルファイルはパス（デスクトップ版）か
                        // 保持しているファイルハンドル（Web 版）から読み、今の本文と比べる。
                        // 同じなら何もしない、違っていて未保存の編集が無ければ置き換え、あれば確認。
                        if modifier_active && is_r_key && ke.shift_key() && !is_overlay_active {
                            e.prevent_default(); e.stop_immediate_propagation();
                            use crate::sheet_reload::{reload_source, ReloadSource, ReloadTarget};
                            let terminal_active = atref_c.borrow().is_some();
                            let aid_now = (*aid_ref_c.borrow()).clone();
                            let web_handle = if crate::js_interop::is_tauri() { String::new() } else { crate::js_interop::local_handle_name() };
                            let (source, local_path) = {
                                let sheets_now = rs_c.borrow();
                                match aid_now.as_ref().and_then(|id| sheets_now.iter().find(|s| &s.id == id)) {
                                    Some(s) => (
                                        reload_source(&ReloadTarget {
                                            terminal_active,
                                            drive_id: s.drive_id.as_deref(),
                                            category: &s.category,
                                            local_path: s.local_path.as_deref(),
                                            title: &s.title,
                                            web_handle_name: if web_handle.is_empty() { None } else { Some(web_handle.as_str()) },
                                        }),
                                        s.local_path.clone(),
                                    ),
                                    None => (ReloadSource::None, None),
                                }
                            };
                            gloo::console::log!(format!(
                                "[Leaf-SYSTEM] Reload requested: source={:?}, terminal_active={}, local_path={:?}, web_handle={:?}",
                                source, terminal_active, local_path, web_handle,
                            ));
                            match (source, aid_now) {
                                (ReloadSource::Drive, Some(sheet_id)) => {
                                    spawn_local(reload_sheet_from_drive(
                                        sheet_id, rs_c.clone(), sheets_c.clone(),
                                        ild_reload.clone(), ifo_reload.clone(), lmk_reload.clone(), cq_reload.clone(),
                                    ));
                                }
                                (ReloadSource::LocalPath | ReloadSource::LocalHandle, Some(sheet_id)) => {
                                    spawn_local(reload_local_sheet(
                                        sheet_id, local_path, rs_c.clone(), sheets_c.clone(), plr_reload.clone(),
                                    ));
                                }
                                _ => {}
                            }
                            return;
                        }

                        // Alt + R: プロジェクトのシート切り替えダイアログ。
                        // プロジェクトを開いている時だけ有効。
                        if modifier_active && is_r_key && !ke.shift_key() && (!is_overlay_active || switcher_open) {
                            e.prevent_default(); e.stop_immediate_propagation();
                            if switcher_open {
                                // 直接消すとアニメーションが飛ぶため、Esc と同じ
                                // ダイアログ側の閉じる処理を走らせる
                                switcher_close_c.set(*switcher_close_c + 1);
                            } else if has_active_project {
                                is_switcher_c.set(true);
                            }
                            return;
                        }

                        // Alt + H (Help) のトグル
                        if modifier_active && is_h_key && (!is_overlay_active || *is_help_c) {
                            e.prevent_default(); e.stop_immediate_propagation();
                            let val = !*is_help_c;
                            is_help_c.set(val);
                            if !val {
                                if let Some(ref tid) = *atref_c.borrow() {
                                    crate::js_interop::terminal_focus(tid);
                                } else {
                                    focus_editor();
                                }
                            }
                            return;
                        }

                        // Alt + I: シート情報ダイアログ（シート表示中またはターミナルスプリット中）
                        let sheet_info_allowed = atref_c.borrow().is_none()
                            || (*terminal_split_ref_c.borrow() && (*split_pane_sheet_id_c).is_some());
                        if modifier_active && is_i_key && !is_overlay_active && sheet_info_allowed {
                            e.prevent_default(); e.stop_immediate_propagation();
                            is_sheet_info_c.set(true);
                            return;
                        }

                        // Alt + C: カーソル位置の文字コードダイアログ
                        // シート表示中、またはターミナルスプリットの右ペイン編集中に使用可能
                        let terminal_split_edit_active =
                            atref_c.borrow().is_some() && *terminal_split_edit_ref_c.borrow();
                        if modifier_active && is_c_key && !is_overlay_active
                            && (atref_c.borrow().is_none() || terminal_split_edit_active)
                        {
                            e.prevent_default(); e.stop_immediate_propagation();
                            let ch = if terminal_split_edit_active {
                                crate::js_interop::get_char_at_split_editor_cursor()
                            } else {
                                crate::js_interop::get_char_at_cursor()
                            };
                            if !ch.is_empty() {
                                char_code_char_c.set(ch);
                                is_char_code_c.set(true);
                            }
                            return;
                        }

                        // ターミナルアクティブ時: Alt+=/- でターミナルフォントサイズ変更
                        if modifier_active && is_font_size_shortcut && !is_overlay_active && atref_c.borrow().is_some() {
                            e.prevent_default(); e.stop_immediate_propagation();
                            let delta = if is_plus_key { 1 } else { -1 };
                            let current = *tfs_ref_c.borrow();
                            let new_size = crate::js_interop::terminal_set_font_size(current + delta);
                            *tfs_ref_c.borrow_mut() = new_size;
                            tfs_c.set(new_size);
                            set_account_storage(TERMINAL_FONT_SIZE_KEY, &new_size.to_string());
                            return;
                        }

                        if modifier_active && !is_overlay_active {
                            // 表示しているもの（エディタ・プレビュー・スプリット）の文字サイズを変える（「− ＋」と同じ）
                            if is_font_size_shortcut { e.prevent_default(); e.stop_immediate_propagation(); let step = font_step_c.borrow().clone(); step.emit(if is_plus_key { 1 } else { -1 }); return; }
                            let is_o = is_o_key;
                            let is_f = is_f_key;
                            let is_s = code == "KeyS" || key_lower == "s" || key_lower == "ß";
                            let is_n = code == "KeyN" || key_lower == "n" || key_lower == "˜";
                            let is_shift_n = (code == "KeyN" || key_lower == "n" || key_lower == "˜") && ke.shift_key();
                            if is_o { e.prevent_default(); e.stop_immediate_propagation(); oi_c.emit(()); return; }
                            if is_f {
                                e.prevent_default(); e.stop_immediate_propagation();
                                // ターミナルがアクティブな場合は対象が無いので何もしない
                                if atref_c.borrow().is_some() && !*terminal_split_ref_c.borrow() { return; }
                                if *editor_search_ref_c.borrow() {
                                    is_editor_search_c.set(false);
                                } else {
                                    // 対象エディタと検索起点カーソルを確定してから表示する
                                    let pane = crate::js_interop::editor_search_begin();
                                    if pane.is_empty() { return; }
                                    editor_search_pane_c.set(pane);
                                    is_editor_search_c.set(true);
                                }
                                return;
                            }
                            if is_s { e.prevent_default(); e.stop_immediate_propagation(); crate::js_interop::exec_editor_command("saveSheet"); return; }
                            if is_shift_n { e.prevent_default(); e.stop_immediate_propagation(); crate::js_interop::exec_editor_command("newLocalSheet"); return; }
                            if is_n && !ke.shift_key() {
                                e.prevent_default(); e.stop_immediate_propagation();
                                // 現在のシートに変更があれば保存
                                // （キーハンドラが保持する UseStateHandle は古い可能性があるため
                                //   RefCell から最新のアクティブIDとシート一覧を読む）
                                let current_aid = (*aid_ref_c.borrow()).clone();
                                let current_sheets = (*rs_c.borrow()).clone();
                                if let Some(aid) = current_aid {
                                    if let Some(sheet) = current_sheets.iter().find(|s| s.id == aid) {
                                        if sheet.is_modified {
                                            gloo::console::log!("[Leaf-SYSTEM] Current sheet is modified. Saving before creating new sheet...");
                                            os_c.emit((false, Some(aid.clone()))); // 切替元シートを明示指定して保存
                                        }
                                    }
                                }
                                crate::js_interop::exec_editor_command("newSheet");
                                return;
                            }
                            // Alt + W : タブを閉じる
                            let is_w = code == "KeyW";
                            if is_w {
                                e.prevent_default(); e.stop_immediate_propagation();
                                // ターミナルタブがアクティブかつスプリット中はどちらを閉じるか選択ダイアログを表示
                                if *terminal_split_ref_c.borrow() && atref_c.borrow().is_some() {
                                    is_split_close_c.set(true);
                                    return;
                                }
                                // 非スプリットのターミナルがアクティブな場合は何もしない
                                // （ターミナルを閉じるにはタブの×ボタンを使う）
                                if atref_c.borrow().is_some() {
                                    return;
                                }
                                let close_id = (*aid_ref_c.borrow()).clone();
                                if let Some(close_id) = close_id {
                                    // 現在のエディタ内容を反映
                                    let cur_c_val = get_editor_content();
                                    if let Some(cur_c) = cur_c_val.as_string() {
                                        let mut us = (*rs_c.borrow()).clone();
                                        if let Some(sheet) = us.iter_mut().find(|x| x.id == close_id) {
                                            if sheet.content != cur_c { sheet.content = cur_c; }
                                        }
                                        *rs_c.borrow_mut() = us.clone();
                                        sheets_c.set(us);
                                    }
                                    // 保存中チェック（RefCellから最新値を取得）
                                    let is_saving = saving_ref_c.borrow().contains(&close_id);
                                    if is_saving {
                                        pending_save_close_c.set(Some(close_id));
                                        return;
                                    }
                                    // 未同期チェック（オフライン＋未保存変更あり）
                                    let sheets_list = (*rs_c.borrow()).clone();
                                    if let Some(sheet) = sheets_list.iter().find(|s| s.id == close_id) {
                                        if sheet.is_modified && !*nc_c {
                                            pending_close_unsynced_c.set(Some(close_id));
                                            return;
                                        }
                                        if sheet.is_modified {
                                            pending_close_tab_c.set(Some(close_id));
                                            return;
                                        }
                                    }
                                    // フェードアウト後に閉じる
                                    tci_c.set(Some(close_id.clone()));
                                    let tci2 = tci_c.clone();
                                    let rs2 = rs_c.clone(); let sc2 = sheets_c.clone(); let ac2 = aid_c.clone(); let sp2 = sp_c.clone(); let nc2 = ncid_c.clone(); let ar2 = aid_ref_c.clone();
                                    let to2 = tab_order_ref_c.clone(); let atid2 = atid_c.clone(); let atref2 = atref_c.clone();
                                    let tsh_close2 = TerminalSplitHandles {
                                        ts_state: terminal_split_c.clone(),
                                        ts_ref: terminal_split_ref_c.clone(),
                                        tse_state: terminal_split_edit_c.clone(),
                                        tse_ref: terminal_split_edit_ref_c.clone(),
                                        sps_state: split_pane_sheet_id_c.clone(),
                                        sps_ref: split_pane_sheet_id_ref_c.clone(),
                                        skip_fade: ssf_c.clone(),
                                        map: ts_map_c.clone(),
                                    };
                                    let rs_c2 = rs_c.clone();
                                    // Timeout のクロージャへ移動するため、ここで複製しておく
                                    let apr_kc2 = apr_kc.clone();
                                    let ps_kc2 = ps_kc.clone();
                                    let sp_map_kc2 = sp_map_kc.clone();
                                    let tp_map_kc2 = tp_map_kc.clone();
                                    Timeout::new(300, move || {
                                        tci2.set(None);
                                        let project_id_now = (*apr_kc2.borrow()).clone();
                                        let scoped_order = project_scoped_order(&to2.borrow(), &rs_c2.borrow(), &project_id_now, &sp_map_kc2.borrow(), &tp_map_kc2.borrow(), &ps_kc2);
                                        close_tab_direct(close_id, rs2, sc2, ac2, sp2, nc2, Some(ar2), scoped_order, Some(atid2.clone()), Some(atref2.clone()), Some(tsh_close2), Some((project_id_now, sp_map_kc2.clone())));
                                    }).forget();
                                }
                                return;
                            }
                        }
                        if is_overlay_active {
                            let target = e.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok());
                            let is_target_in_editor = target.as_ref().map(|t| t.closest("#editor").unwrap_or(None).is_some()).unwrap_or(false);
                            let is_target_body = target.as_ref().map(|t| t.tag_name().to_lowercase() == "body").unwrap_or(false);
                            if key == "Tab" && is_target_body {
                                e.prevent_default(); e.stop_immediate_propagation(); let doc = web_sys::window().unwrap().document().unwrap();
                                if let Some(overlays) = doc.get_element_by_id("overlays-layer") { if let Ok(Some(el)) = overlays.query_selector("[tabindex='0']") { let html_el = el.dyn_into::<web_sys::HtmlElement>().unwrap(); let _ = html_el.focus(); let _ = html_el.dispatch_event(&web_sys::Event::new("leaf-focus-recovery").unwrap()); } }
                                return;
                            }
                            let is_nav_key = key == "ArrowUp" || key == "ArrowDown" || key == "ArrowLeft" || key == "ArrowRight" || key == "Enter" || key == " " || key == "Tab" || key == "PageUp" || key == "PageDown" || key == "Home" || key == "End";
                            let is_char_input = key.len() == 1 && !ke.ctrl_key() && !ke.meta_key() && !modifier_active;
                            let is_edit_key = ke.ctrl_key() || ke.meta_key() || (modifier_active && !is_toggle_shortcut && !is_font_size_shortcut) || is_char_input;
                            let skip_nav_block = help && is_nav_key;
                            if (is_nav_key || is_edit_key) && !skip_nav_block { if is_target_in_editor || is_target_body { e.stop_immediate_propagation(); let is_input = target.as_ref().map(|t| t.tag_name().to_lowercase() == "input" || t.tag_name().to_lowercase() == "textarea").unwrap_or(false); if !is_input { e.prevent_default(); } } }
                            if key == "Escape" {
                                if fd_sub || file_open || project_open || switcher_open {
                                    // FileOpenDialog / ProjectDialog / シート切り替えが表示中は、
                                    // ダイアログ自身の on_keydown に処理を委譲する。
                                    // これによりスライドアウト/フェードアウトアニメーションが正しく再生される。
                                    return;
                                }
                                // input要素にフォーカスがある場合（カテゴリー名編集中など）はスキップ
                                // ただし設定ダイアログが開いている場合はESCで閉じる（スライダーのフォーカスは無視）
                                let esc_target = e.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok());
                                let is_input_focused = esc_target.as_ref().map(|t| { let tag = t.tag_name().to_lowercase(); tag == "input" || tag == "textarea" }).unwrap_or(false);
                                if is_input_focused && !settings_open { return; }
                                e.stop_immediate_propagation(); e.prevent_default();
                                if is_creating_cat { is_creating_cat_c.set(false); }
                                else if drop_open { is_drop_c.set(false); }
                                else if logout_conf { is_logout_conf_c.set(false); }
                                else if has_nc { ncq_esc_c.set(Vec::new()); }
                                else if has_del { pending_del_c.set(None); }
                                else if has_conf { conflicts_c.set(Vec::new()); }
                                else if has_fall { fallbacks_c.set(Vec::new()); }
                                else if settings_open { is_settings_c.set(false); }
                                else if help { is_help_c.set(false); }
                                else if file_open { is_file_open_c.set(false); sp_c.set(false); }
                                else if is_split_close_dialog { is_split_close_c.set(false); }
                                if let Some(ref tid) = *atref_c.borrow() {
                                    crate::js_interop::terminal_focus(tid);
                                } else {
                                    focus_editor();
                                }
                                return;
                            }
                        }
                    });
                    Box::new(move || drop(listener)) as Box<dyn FnOnce()>
        });
    }

    let current_cat = active_sheet_id.as_ref().and_then(|id| sheets.iter().find(|s| s.id == *id)).map(|s| s.category.clone()).unwrap_or_else(|| (*no_category_folder_id).clone().unwrap_or_else(|| "NO_CATEGORY".to_string()));

    let (current_cat_name, current_file_name, current_file_ext) = if let Some(aid) = active_sheet_id.as_ref() {
        let rs = sheets_ref.borrow();
        if let Some(sheet) = rs.iter().find(|s| s.id == *aid) {
            let cn = if sheet.category == "__LOCAL__" { "__LOCAL__".to_string() } else if sheet.category.is_empty() { "".to_string() } else { categories.iter().find(|c| c.id == sheet.category).map(|c| if c.name == "OTHERS" { i18n::t("OTHERS", lang) } else { c.name.clone() }).unwrap_or_else(|| i18n::t("OTHERS", lang)) };
            let mut file_name = sheet.title.clone();
            let mut file_ext = file_name.split('.').last().unwrap_or("txt").to_string().to_lowercase();
            let supported_exts = vec!["txt", "md", "js", "ts", "rs", "c", "cpp", "h", "m", "cs", "java", "php", "rb", "pl", "py", "sh", "coffee", "toml", "json", "xml", "html", "css", "sql", "yaml"];
            if !supported_exts.contains(&file_ext.as_str()) { file_ext = "txt".to_string(); }
            if sheet.drive_id.is_none() && sheet.guid.is_none() {
                if sheet.category == "__LOCAL__" && file_name == "Untitled.txt" { file_name = i18n::t("filename_not_specified", lang); file_ext = "txt".to_string(); }
                else if sheet.category != "__LOCAL__" && file_name.starts_with("Untitled") { file_name = "----".to_string(); file_ext = "txt".to_string(); }
            }
            (cn, file_name, file_ext)
        } else { ("".to_string(), "".to_string(), "txt".to_string()) }
    } else { ("".to_string(), "".to_string(), "txt".to_string()) };

    let is_current_new_sheet = if let Some(aid) = active_sheet_id.as_ref() { let rs = sheets_ref.borrow(); rs.iter().find(|s| s.id == *aid).map(|s| s.title.starts_with("Untitled.txt")).unwrap_or(false) } else { false };
    let is_sub_overlay_active = *is_creating_category || (*pending_delete_category).is_some() || !(*conflict_queue).is_empty() || !(*fallback_queue).is_empty() || !(*name_conflict_queue).is_empty() || *is_logout_confirm_visible || *is_install_confirm_visible || *is_install_manual_visible || (*pending_close_tab).is_some() || (*pending_close_unsynced_tab).is_some() || (*pending_save_close_tab).is_some() || (*pending_empty_delete).is_some() || *is_split_close_dialog_visible;

    // --- Tab Bar ---
    // tab_order_stateの順序でtab_infosを構築（シート+ターミナル統合）
    // RefCellから直接読み、sheets/terminalsと即時同期して1フレーム遅延を防ぐ
    // プロジェクトダイアログを開いた時に Drive から設定ファイルを読み込む。
    // 別デバイスでの変更を取り込むため、開くたびに読み直す。
    {
        let ps = project_store.clone();
        let folder = (*leaf_data_folder_id).clone();
        use_effect_with((*is_project_dialog_visible, folder.clone()), move |(visible, folder)| {
            if *visible {
                if let Some(app_folder) = folder.clone() {
                    let ps = ps.clone();
                    spawn_local(async move {
                        let mut loaded = crate::project_store::load(&app_folder).await;
                        // デフォルトプロジェクトは常に存在させる
                        if loaded.ensure_default(js_sys::Date::now() as u64) {
                            let _ = crate::project_store::save(&app_folder, &loaded).await;
                        }
                        ps.set(loaded);
                    });
                }
            }
            || ()
        });
    }

    // プロジェクトを切り替える（開いているもの同士）
    let on_switch_project_cb = {
        let ws = workspace.clone();
        let ps = project_store.clone();
        let rs = sheets_ref.clone();
        let s_state = sheets.clone();
        let sp_map = sheet_project_map.clone();
        let aid = active_sheet_id.clone();
        let aid_ref = active_id_ref.clone();
        let atid = active_terminal_id.clone();
        let atref = active_terminal_ref.clone();
        let last_sheet = project_last_sheet.clone();
        let last_term = project_last_terminal.clone();
        let to_sw = tab_order_ref.clone();
        let tids_sw = terminal_ids_ref.clone();
        let tp_map_sw = terminal_project_map.clone();
        let tsel_sw = on_show_terminal_cb.clone();
        Callback::from(move |project_id: String| {
            // 切り替える前に、今見ていたシート・ターミナルを覚えておく
            if let Some(current) = (*aid_ref.borrow()).clone() {
                last_sheet.borrow_mut().insert(ws.active().to_string(), current);
            }
            if let Some(tid) = (*atref.borrow()).clone() {
                last_term.borrow_mut().insert(ws.active().to_string(), tid);
            }
            let mut next_ws = (*ws).clone();
            if !next_ws.switch(&project_id) {
                return;
            }
            persist_workspace(&next_ws);
            ws.set(next_ws);

            // 切り替え先で前回見ていたシート（無ければ先頭）を表示する
            let project = match ps.find(&project_id) {
                Some(p) => p.clone(),
                None => return,
            };
            activate_project_sheet(
                &project, &rs, &s_state, &aid, &aid_ref, &atid, &atref, &sp_map, &last_sheet,
            );
            // ターミナルがあればターミナルを優先する
            activate_project_terminal(&project_id, &to_sw, &tids_sw, &tp_map_sw, &last_term, &tsel_sw);
        })
    };

    // プロジェクトを閉じる: 所属シートを保存して閉じ、ターミナルも終了する
    let on_close_project_cb = {
        let ws = workspace.clone();
        let ps = project_store.clone();
        let rs = sheets_ref.clone();
        let s_state = sheets.clone();
        let aid = active_sheet_id.clone();
        let aid_ref = active_id_ref.clone();
        let atid = active_terminal_id.clone();
        let atref = active_terminal_ref.clone();
        let tids_ref = terminal_ids_ref.clone();
        let ttids = terminal_tab_ids.clone();
        let tp_map = terminal_project_map.clone();
        let last_sheet = project_last_sheet.clone();
        let os = on_save_cb.clone();
        let switch_cb = on_switch_project_cb.clone();
        let snapshot_close = open_guid_snapshot.clone();
        Callback::from(move |project_id: String| {
            let project = match ps.find(&project_id) {
                // デフォルトプロジェクトは閉じられない
                Some(p) if !p.is_default() => p.clone(),
                _ => return,
            };
            // プロジェクトを閉じる＝タブを片付けるだけで「何を開いていたか」は覚えておく。
            // タブが消えても閉じた扱いにならないよう、先にスナップショットから外しておく
            snapshot_close
                .borrow_mut()
                .retain(|g| !project.sheets.iter().any(|s| s == g));

            // 所属シートのうち未保存のものを保存する
            let current = (*rs.borrow()).clone();
            let belongs = |sheet: &Sheet| {
                sheet_project_keys_of(sheet)
                    .iter()
                    .any(|k| project.sheets.iter().any(|g| g == k))
            };
            let editor_content = get_editor_content().as_string();
            let active_id = (*aid_ref.borrow()).clone();
            for sheet in current.iter().filter(|s| belongs(s)) {
                let is_active = active_id.as_deref() == Some(sheet.id.as_str());
                let changed = if is_active {
                    editor_content
                        .as_ref()
                        .map(|c| !c.trim().is_empty() && (sheet.is_modified || &sheet.content != c))
                        .unwrap_or(sheet.is_modified)
                } else {
                    sheet.is_modified
                };
                if changed {
                    os.emit((false, Some(sheet.id.clone())));
                }
            }

            // 所属シートのタブを閉じる（他のプロジェクトにも属している場合は残す）
            let mut kept: Vec<Sheet> = Vec::new();
            for sheet in current.iter() {
                let keys = sheet_project_keys_of(sheet);
                let in_this = keys.iter().any(|k| project.sheets.iter().any(|g| g == k));
                let in_other_open = ws
                    .open_ids()
                    .iter()
                    .filter(|pid| *pid != &project_id)
                    .any(|pid| keys.iter().any(|k| ps.contains_sheet(pid, k)));
                if in_this && !in_other_open {
                    crate::js_interop::clear_undo_state(&sheet.id);
                    crate::js_interop::destroy_sheet_session(&sheet.id);
                } else {
                    kept.push(sheet.clone());
                }
            }
            *rs.borrow_mut() = kept.clone();
            s_state.set(kept);

            // このプロジェクトのターミナルを終了する
            let closing_terminals: Vec<String> = tp_map
                .borrow()
                .iter()
                .filter(|(_, pid)| *pid == &project_id)
                .map(|(tid, _)| tid.clone())
                .collect();
            for tid in closing_terminals.iter() {
                crate::js_interop::terminal_close(tid);
                tids_ref.borrow_mut().retain(|x| x != tid);
                tp_map.borrow_mut().remove(tid);
                if (*atref.borrow()).as_deref() == Some(tid.as_str()) {
                    atid.set(None);
                    *atref.borrow_mut() = None;
                }
            }
            ttids.set(tids_ref.borrow().clone());
            last_sheet.borrow_mut().remove(&project_id);

            // ワークスペースから外し、隣のプロジェクトへ移る
            let mut next_ws = (*ws).clone();
            if !next_ws.close(&project_id) {
                return;
            }
            let next_active = next_ws.active().to_string();
            persist_workspace(&next_ws);
            ws.set(next_ws);
            // 表示するシートを切り替え処理に任せる
            aid.set(None);
            *aid_ref.borrow_mut() = None;
            switch_cb.emit(next_active);
        })
    };

    // 起動時に重複タブを整理する。
    //
    // 同じ Drive ファイルを指すタブが複数ある場合、最初の 1 つだけを残す。
    // 未保存の変更を抱えているタブは重複でも残し、編集内容を失わないようにする。
    // 対象は開いているタブの情報のみで、Drive 上のファイルには一切触れない。
    {
        let rs = sheets_ref.clone();
        let s_state = sheets.clone();
        let aid = active_sheet_id.clone();
        let aid_ref = active_id_ref.clone();
        let is_auth = *is_authenticated;
        let cleaned_ref = use_mut_ref(|| false);
        use_effect_with(is_auth, move |is_auth| {
            if !*is_auth || *cleaned_ref.borrow() {
                return;
            }
            *cleaned_ref.borrow_mut() = true;
            spawn_local(async move {
                // IndexedDB からのタブ復元が終わるのを待つ
                for _ in 0..30 {
                    if !rs.borrow().is_empty() {
                        break;
                    }
                    sleep_ms(300).await;
                }
                sleep_ms(500).await;

                let entries: Vec<crate::tabs::DedupeEntry> = rs
                    .borrow()
                    .iter()
                    .map(|sheet| crate::tabs::DedupeEntry {
                        id: sheet.id.clone(),
                        keys: crate::tabs::sheet_project_keys(sheet.guid.as_deref(), &sheet.title),
                        drive_id: sheet.drive_id.clone(),
                        has_unsaved: sheet.is_modified || sheet.temp_content.is_some(),
                    })
                    .collect();
                let removable = crate::tabs::duplicate_tab_ids(&entries);
                if removable.is_empty() {
                    return;
                }

                let kept: Vec<Sheet> = rs
                    .borrow()
                    .iter()
                    .filter(|sheet| !removable.contains(&sheet.id))
                    .cloned()
                    .collect();
                // 最後の 1 枚まで消えることは無い（最初の 1 つは必ず残す）が念のため確認する
                if kept.is_empty() {
                    return;
                }
                for id in removable.iter() {
                    crate::js_interop::clear_undo_state(id);
                    crate::js_interop::destroy_sheet_session(id);
                    let _ = crate::db_interop::delete_sheet(id).await;
                }
                // 閉じたタブがアクティブだった場合は残った側へ移す
                let active_removed = (*aid_ref.borrow())
                    .as_ref()
                    .map(|id| removable.contains(id))
                    .unwrap_or(false);
                *rs.borrow_mut() = kept.clone();
                s_state.set(kept.clone());
                if active_removed {
                    let next = kept[0].clone();
                    crate::js_interop::activate_sheet_session(&next.id, &next.content, &next.title);
                    aid.set(Some(next.id.clone()));
                    *aid_ref.borrow_mut() = Some(next.id);
                }
                gloo::console::log!(format!("[Leaf] 重複タブを{}件整理しました", removable.len()));
            });
        });
    }

    // 起動時に、開いていたプロジェクトの一覧とアクティブなプロジェクトを復元する。
    //
    // タブ自体は IndexedDB から復元済みなので開き直さない（Drive 通信を避けて起動を速く保つ）。
    // デフォルトプロジェクトは必ず存在させ、常に開いた状態にする。
    // 他の端末で追加された所属シートだけを後から追加で開く。
    {
        let ws_restore = workspace.clone();
        let sp_map = sheet_project_map.clone();
        let ps = project_store.clone();
        let cats = categories.clone();
        let rs = sheets_ref.clone();
        let s_state = sheets.clone();
        let is_auth = *is_authenticated;
        let folder = (*leaf_data_folder_id).clone();
        let il_restore = is_loading.clone();
        let ifo_restore = is_fading_out.clone();
        let lmk_restore = loading_message_key.clone();
        let sp_restore = is_suppressing_changes.clone();
        let ilr_restore = is_loading_ref.clone();
        let restored_ref = use_mut_ref(|| false);
        use_effect_with((is_auth, folder.clone()), move |(is_auth, folder)| {
            let app_folder = match (is_auth, folder.clone()) {
                (true, Some(f)) => f,
                _ => return,
            };
            // 1 セッションにつき 1 回だけ実行する
            if *restored_ref.borrow() {
                return;
            }
            *restored_ref.borrow_mut() = true;

            let saved_open: Vec<String> = get_account_storage(OPEN_PROJECTS_KEY)
                .map(|v| v.split(',').filter(|x| !x.is_empty()).map(|x| x.to_string()).collect())
                .unwrap_or_default();
            let saved_active = get_account_storage(ACTIVE_PROJECT_KEY).filter(|v| !v.is_empty());

            // 「同期中」の表示が消えてから復元が始まるまでの隙間で操作できてしまうのを
            // 防ぐため、待機・取得を始める前からローディングを出しておく。
            // 終了は下の finish_loading() に集約する。
            lmk_restore.set("restoring_project");
            ifo_restore.set(false);
            il_restore.set(true);
            sp_restore.set(true);

            let ps = ps.clone();
            let cats = cats.clone();
            let rs = rs.clone();
            let s_state = s_state.clone();
            let ws_async = ws_restore.clone();
            let il = il_restore.clone();
            let ifo = ifo_restore.clone();
            let lmk = lmk_restore.clone();
            let sp = sp_restore.clone();
            let ilr = ilr_restore.clone();
            spawn_local(async move {
                // 起動時の同期処理がローディングを閉じることがあるため、
                // 復元が終わるまで監視して、閉じられていたら出し直す。
                // これで「同期中」から「プロジェクト復元中」の間に操作できる隙間が無くなる。
                let restore_done = std::rc::Rc::new(std::cell::RefCell::new(false));
                {
                    let restore_done = restore_done.clone();
                    let il = il.clone();
                    let ifo = ifo.clone();
                    let lmk = lmk.clone();
                    let sp = sp.clone();
                    let ilr = ilr.clone();
                    spawn_local(async move {
                        // Drive が応答しない等で復元が終わらない場合に操作不能のまま
                        // 固まらないよう、監視には上限（30秒）を設ける
                        let mut ticks = 0;
                        while !*restore_done.borrow() {
                            if ticks >= 300 {
                                gloo::console::warn!("[Leaf-SYSTEM] Project restore watchdog timed out.");
                                ifo.set(true);
                                let il = il.clone();
                                let ifo = ifo.clone();
                                let sp = sp.clone();
                                Timeout::new(300, move || {
                                    il.set(false);
                                    sp.set(false);
                                    ifo.set(false);
                                })
                                .forget();
                                return;
                            }
                            if !*ilr.borrow() {
                                lmk.set("restoring_project");
                                ifo.set(false);
                                il.set(true);
                                sp.set(true);
                            }
                            ticks += 1;
                            sleep_ms(100).await;
                        }
                    });
                }
                // IndexedDB からのタブ復元が終わるのを待ってから差分を見る。
                // 復元前に判定するとタブが二重に開かれるため、実際にシートが
                // 載るまで待つ（載らない場合も一定時間で打ち切る）。
                // 設定ファイルの取得は IndexedDB の復元とは独立なので、待つ間に並行して走らせる。
                let wait_sheets = async {
                    for _ in 0..30 {
                        if !rs.borrow().is_empty() {
                            break;
                        }
                        sleep_ms(300).await;
                    }
                };
                let (_, loaded_store) =
                    futures::future::join(wait_sheets, crate::project_store::load(&app_folder)).await;
                let mut store = loaded_store;
                // デフォルトプロジェクトが無ければ作って保存する
                if store.ensure_default(js_sys::Date::now() as u64) {
                    let _ = crate::project_store::save(&app_folder, &store).await;
                }

                // 復元したシートのうち、どのプロジェクトにも属さないものは
                // デフォルトプロジェクトの所属として扱う（表示先が無くならないようにする）
                {
                    let sheets_now = (*rs.borrow()).clone();
                    let mut map = sp_map.borrow_mut();
                    for sheet in sheets_now.iter() {
                        // ローカルファイルは下でプロジェクトのローカルファイルと突き合わせる。
                        // 対応が無いもの（Web 版など）は、従来どおりどのプロジェクトにも出す
                        if map.contains_key(&sheet.id) || is_local_sheet(sheet) {
                            continue;
                        }
                        let keys = sheet_project_keys_of(sheet);
                        let owned = store
                            .projects
                            .iter()
                            .any(|p| keys.iter().any(|k| p.sheets.iter().any(|g| g == k)));
                        if !owned {
                            map.insert(sheet.id.clone(), crate::project::DEFAULT_PROJECT_ID.to_string());
                        }
                    }
                }

                let restored = crate::workspace::Workspace::restore(
                    &saved_open,
                    saved_active.as_deref(),
                    &store,
                );
                persist_workspace(&restored);
                let open_ids: Vec<String> = restored.open_ids().to_vec();
                ws_async.set(restored);
                ps.set(store.clone());

                // 開いている各プロジェクトの、このマシンで追加したローカルファイルを開く
                // （前回から開いていたタブはパスを付け直してそのプロジェクトに戻す。ファイルが無いものは開かない。
                //   docs/PROJECT_LOCAL_FILES_SPEC.md）
                if let Some(machine) = machine_id() {
                    for pid in open_ids.iter() {
                        for path in store.local_files_to_restore(pid, &machine) {
                            let _ = open_local_file_tab(&path, pid, &rs, &s_state, &sp_map).await;
                        }
                    }
                }

                // 開いている各プロジェクトのうち、まだタブになっていないシートを開く
                let open_guids: std::collections::HashSet<String> =
                    rs.borrow().iter().flat_map(sheet_project_keys_of).collect();
                let mut missing: Vec<String> = Vec::new();
                for pid in open_ids.iter() {
                    if let Some(project) = store.find(pid) {
                        // 「開いていた」シートのうち、まだタブになっていないものだけを対象にする
                        let restore: std::collections::HashSet<String> =
                            project.open_sheets_to_restore().into_iter().collect();
                        for guid in project.missing_sheets(&open_guids).into_iter().filter(|g| restore.contains(g)) {
                            if !missing.contains(&guid) {
                                missing.push(guid);
                            }
                        }
                    }
                }
                // 途中で終了しても必ずローディングを閉じられるようにまとめておく
                let finish_loading = {
                    let il = il.clone();
                    let ifo = ifo.clone();
                    let sp = sp.clone();
                    let restore_done = restore_done.clone();
                    move || {
                        *restore_done.borrow_mut() = true;
                        Timeout::new(50, move || {
                            ifo.set(true);
                            let ifo_final = ifo.clone();
                            Timeout::new(300, move || {
                                il.set(false);
                                sp.set(false);
                                ifo_final.set(false);
                            })
                            .forget();
                        })
                        .forget();
                    }
                };

                if missing.is_empty() {
                    finish_loading();
                    return;
                }

                // 起動時の同期処理がローディングを閉じている場合があるため、
                // Drive から取得する前にもう一度出し直す
                lmk.set("restoring_project");
                ifo.set(false);
                il.set(true);
                sp.set(true);

                let by_guid = collect_drive_sheets_by_guid(&cats).await;
                // シートの取得も互いに独立なので、逐次ではなく並列で投げる
                let targets: Vec<(String, String, String)> = missing
                    .iter()
                    .filter_map(|guid| by_guid.get(guid).cloned())
                    .collect();
                let mut added: Vec<Sheet> = Vec::new();
                for chunk in targets.chunks(DRIVE_FETCH_CONCURRENCY) {
                    let fetched = futures::future::join_all(
                        chunk
                            .iter()
                            .map(|(drive_id, title, cat_id)| load_sheet_from_drive(drive_id, title, cat_id)),
                    )
                    .await;
                    added.extend(fetched.into_iter().flatten());
                }
                if added.is_empty() {
                    finish_loading();
                    return;
                }

                // 取得中に同じシートが開かれた場合に備え、直前でもう一度重複を除く。
                // guid だけでなく drive_id でも突き合わせる。
                let mut current = (*rs.borrow()).clone();
                let already: std::collections::HashSet<String> =
                    current.iter().flat_map(sheet_project_keys_of).collect();
                let open_drive_ids: std::collections::HashSet<String> =
                    current.iter().filter_map(|s| s.drive_id.clone()).collect();
                added.retain(|s| {
                    let dup_drive = s.drive_id.as_ref().map(|d| open_drive_ids.contains(d)).unwrap_or(false);
                    let dup_key = sheet_project_keys_of(s).iter().any(|k| already.contains(k));
                    !dup_drive && !dup_key
                });
                if added.is_empty() {
                    finish_loading();
                    return;
                }
                // アクティブタブは変えずに末尾へ追加するだけに留める
                current.extend(added.iter().cloned());
                *rs.borrow_mut() = current.clone();
                s_state.set(current);
                for sheet in added.iter() {
                    let js = sheet.to_js();
                    let ser = serde_wasm_bindgen::Serializer::json_compatible();
                    if let Ok(v) = js.serialize(&ser) {
                        let _ = save_sheet(v).await;
                    }
                }
                finish_loading();
            });
        });
    }

    // プロジェクトを開く／切り替える。
    //
    // 既に開いていれば切り替えるだけ。未オープンならワークスペースへ追加し、
    // まだ開いていない所属シートを Drive から読み込んでタブに加える。
    // 他のプロジェクトのシートは閉じない（表示から外れるだけ）。
    let on_open_project_cb = {
        let ps = project_store.clone();
        let cats = categories.clone();
        let rs = sheets_ref.clone();
        let s_state = sheets.clone();
        let aid = active_sheet_id.clone();
        let aid_ref = active_id_ref.clone();
        let atid = active_terminal_id.clone();
        let atref = active_terminal_ref.clone();
        let il = is_loading.clone();
        let ifo = is_fading_out.clone();
        let lmk = loading_message_key.clone();
        let sp = is_suppressing_changes.clone();
        let pv = is_project_dialog_visible.clone();
        let ws = workspace.clone();
        let last_sheet = project_last_sheet.clone();
        let sp_map_open = sheet_project_map.clone();
        let folder = (*leaf_data_folder_id).clone();
        let last_term_open = project_last_terminal.clone();
        let to_open = tab_order_ref.clone();
        let tids_open = terminal_ids_ref.clone();
        let tp_map_open = terminal_project_map.clone();
        let tsel_open = on_show_terminal_cb.clone();
        Callback::from(move |project_id: String| {
            let store = (*ps).clone();
            let target = match store.find(&project_id) {
                Some(p) => p.clone(),
                None => return,
            };

            // 切り替える前に、今使っていたターミナルを覚えておく
            if let Some(tid) = (*atref.borrow()).clone() {
                last_term_open.borrow_mut().insert(ws.active().to_string(), tid);
            }
            // ワークスペースへ追加してアクティブにする
            let mut next_ws = (*ws).clone();
            let was_open = next_ws.is_open(&project_id);
            next_ws.open_project(&project_id);
            persist_workspace(&next_ws);
            ws.set(next_ws);
            pv.set(false);

            // 既に開いていたプロジェクトなら、読み込みは不要で切り替えるだけ
            if was_open {
                activate_project_sheet(
                    &target, &rs, &s_state, &aid, &aid_ref, &atid, &atref, &sp_map_open, &last_sheet,
                );
                // ターミナルがあればターミナルを優先する（docs/PROJECT_SWITCH_ACTIVATE_TERMINAL_SPEC.md）
                activate_project_terminal(&project_id, &to_open, &tids_open, &tp_map_open, &last_term_open, &tsel_open);
                return;
            }

            // 未オープン: まだ開いていない所属シートを Drive から読み込む
            let open_guids: std::collections::HashSet<String> =
                rs.borrow().iter().flat_map(sheet_project_keys_of).collect();
            // 所属シート全てではなく、「開いていた」シートのうちまだタブになっていないものだけを読み込む
            let restore: std::collections::HashSet<String> = target.open_sheets_to_restore().into_iter().collect();
            let missing: Vec<String> = target
                .missing_sheets(&open_guids)
                .into_iter()
                .filter(|g| restore.contains(g))
                .collect();
            // このマシンで追加したローカルファイルのうち「開いていた」もの（docs/PROJECT_LOCAL_FILES_SPEC.md）
            let local_paths: Vec<String> = machine_id()
                .map(|m| store.local_files_to_restore(&project_id, &m))
                .unwrap_or_default();
            if missing.is_empty() {
                if local_paths.is_empty() {
                    // 読み込むものが無い（空のプロジェクト等）場合もここで表示を切り替える
                    activate_project_sheet(
                        &target, &rs, &s_state, &aid, &aid_ref, &atid, &atref, &sp_map_open, &last_sheet,
                    );
                    return;
                }
                // ローカルファイルだけを読み込んでから表示を切り替える（ファイルが無いものは開かない）
                let (rs, s_state, aid, aid_ref, atid, atref, sp_map_open, last_sheet) = (
                    rs.clone(), s_state.clone(), aid.clone(), aid_ref.clone(), atid.clone(), atref.clone(),
                    sp_map_open.clone(), last_sheet.clone(),
                );
                spawn_local(async move {
                    for path in local_paths.iter() {
                        let _ = open_local_file_tab(path, &target.id, &rs, &s_state, &sp_map_open).await;
                    }
                    activate_project_sheet(
                        &target, &rs, &s_state, &aid, &aid_ref, &atid, &atref, &sp_map_open, &last_sheet,
                    );
                });
                return;
            }

            lmk.set("synchronizing");
            il.set(true);
            ifo.set(false);
            sp.set(true);

            let ps_inner = ps.clone();
            let cats_inner = (*cats).clone();
            let rs_inner = rs.clone();
            let s_inner = s_state.clone();
            let aid_inner = aid.clone();
            let aid_ref_inner = aid_ref.clone();
            let atid_inner = atid.clone();
            let atref_inner = atref.clone();
            let il_inner = il.clone();
            let ifo_inner = ifo.clone();
            let sp_inner = sp.clone();
            let folder_inner = folder.clone();
            let target_inner = target.clone();
            let sp_map_inner = sp_map_open.clone();
            let last_sheet_inner = last_sheet.clone();
            spawn_local(async move {
                let by_guid = collect_drive_sheets_by_guid(&cats_inner).await;
                let mut opened: Vec<Sheet> = Vec::new();
                let mut not_found: Vec<String> = Vec::new();
                for guid in missing.iter() {
                    match by_guid.get(guid) {
                        Some((drive_id, title, cat_id)) => {
                            match load_sheet_from_drive(drive_id, title, cat_id).await {
                                Some(sheet) => opened.push(sheet),
                                None => not_found.push(guid.clone()),
                            }
                        }
                        None => not_found.push(guid.clone()),
                    }
                }
                // このマシンで追加したローカルファイルも開く（ファイルが無いものは開かない）
                for path in local_paths.iter() {
                    let _ = open_local_file_tab(path, &target_inner.id, &rs_inner, &s_inner, &sp_map_inner).await;
                }

                if !opened.is_empty() {
                    // 取得中に開かれた場合に備えて重複を除いてから追加する
                    let mut current = (*rs_inner.borrow()).clone();
                    let already: std::collections::HashSet<String> =
                        current.iter().flat_map(sheet_project_keys_of).collect();
                    let open_drive_ids: std::collections::HashSet<String> =
                        current.iter().filter_map(|s| s.drive_id.clone()).collect();
                    opened.retain(|s| {
                        let dup_drive = s.drive_id.as_ref().map(|d| open_drive_ids.contains(d)).unwrap_or(false);
                        let dup_key = sheet_project_keys_of(s).iter().any(|k| already.contains(k));
                        !dup_drive && !dup_key
                    });
                    if !opened.is_empty() {
                        current.extend(opened.iter().cloned());
                        *rs_inner.borrow_mut() = current.clone();
                        s_inner.set(current);
                        for sheet in opened.iter() {
                            let js = sheet.to_js();
                            let ser = serde_wasm_bindgen::Serializer::json_compatible();
                            if let Ok(v) = js.serialize(&ser) {
                                let _ = save_sheet(v).await;
                            }
                        }
                    }
                }
                // 読み込めたかどうかに関わらず、開いたプロジェクトの表示へ切り替える
                activate_project_sheet(
                    &target_inner, &rs_inner, &s_inner, &aid_inner, &aid_ref_inner,
                    &atid_inner, &atref_inner, &sp_map_inner, &last_sheet_inner,
                );

                // Drive 上に存在しなかったシートを設定ファイルから取り除く
                if !not_found.is_empty() {
                    if let Some(app_folder) = folder_inner {
                        let existing: std::collections::HashSet<String> = by_guid.keys().cloned().collect();
                        let mut store = (*ps_inner).clone();
                        if store.prune_missing_sheets(&existing, js_sys::Date::now() as u64) {
                            ps_inner.set(store.clone());
                            let _ = crate::project_store::save(&app_folder, &store).await;
                        }
                    }
                }

                focus_editor();
                Timeout::new(50, move || {
                    ifo_inner.set(true);
                    let ifo_final = ifo_inner.clone();
                    Timeout::new(300, move || {
                        il_inner.set(false);
                        sp_inner.set(false);
                        ifo_final.set(false);
                    })
                    .forget();
                })
                .forget();
            });
        })
    };

    // プロジェクトダイアログの右ペイン用。保存済みプレビューを基本にしつつ、
    // 開いているシートは現在の本文から作り直して最新の内容を見せる。
    let project_sheet_previews: Vec<crate::components::project_dialog::ProjectSheetInfo> = {
        let mut items: Vec<crate::components::project_dialog::ProjectSheetInfo> = project_store
            .previews
            .iter()
            .map(|(guid, preview)| crate::components::project_dialog::ProjectSheetInfo {
                guid: guid.clone(),
                preview: preview.clone(),
                lang: String::new(),
            })
            .collect();
        for sheet in sheets.iter() {
            let guid = match sheet.guid.as_ref() {
                Some(g) => g.clone(),
                None => continue,
            };
            let preview = crate::project::preview_from_content(&sheet.content);
            let lang = sheet
                .title
                .rsplit('.')
                .next()
                .filter(|e| *e != sheet.title)
                .unwrap_or("")
                .to_uppercase();
            match items.iter_mut().find(|i| i.guid == guid) {
                Some(existing) => {
                    if !preview.trim().is_empty() {
                        existing.preview = preview;
                    }
                    existing.lang = lang;
                }
                None => items.push(crate::components::project_dialog::ProjectSheetInfo { guid, preview, lang }),
            }
        }
        items
    };

    // 開いていた所属シートのタブが閉じられたら、設定ファイルの open_sheets からも外す。
    // 閉じる経路は複数ある（Alt+W / × / ダイアログ経由）ため、個別に処理せず
    // 「タブとして開いている guid の集合」の変化から検出する。
    {
        let snapshot = open_guid_snapshot.clone();
        let ps_sync = project_store.clone();
        let folder_sync = (*leaf_data_folder_id).clone();
        let open_now: Vec<String> = {
            let mut v: Vec<String> = sheets_ref.borrow().iter().flat_map(sheet_project_keys_of).collect();
            v.sort();
            v.dedup();
            v
        };
        use_effect_with(open_now, move |open_now| {
            let now_set: std::collections::HashSet<String> = open_now.iter().cloned().collect();
            let closed: Vec<String> = snapshot
                .borrow()
                .iter()
                .filter(|g| !now_set.contains(*g))
                .cloned()
                .collect();
            *snapshot.borrow_mut() = now_set;
            if !closed.is_empty() {
                if let Some(app_folder) = folder_sync {
                    let mut store = (*ps_sync).clone();
                    let now = js_sys::Date::now() as u64;
                    let ids: Vec<String> = store.projects.iter().map(|p| p.id.clone()).collect();
                    let mut changed = false;
                    for guid in closed.iter() {
                        for pid in ids.iter() {
                            if store.set_sheet_open(pid, guid, false, now) == Some(true) {
                                changed = true;
                            }
                        }
                    }
                    if changed {
                        persist_project_store(&ps_sync, store, app_folder);
                    }
                }
            }
            || ()
        });
    }

    // Alt+R で未オープンの所属シートを選んだ時: その 1 件だけ Drive から読み込んで開く
    let on_open_project_sheet_cb = {
        let ps = project_store.clone();
        let cats = categories.clone();
        let rs = sheets_ref.clone();
        let s_state = sheets.clone();
        let aid = active_sheet_id.clone();
        let aid_ref = active_id_ref.clone();
        let atid = active_terminal_id.clone();
        let atref = active_terminal_ref.clone();
        let il = is_loading.clone();
        let ifo = is_fading_out.clone();
        let lmk = loading_message_key.clone();
        let sp = is_suppressing_changes.clone();
        let ip = is_preview_visible.clone();
        let pop = preview_overlay_opacity.clone();
        let ssf = skip_split_fade.clone();
        let ts = terminal_split_enabled.clone();
        let ts_ref = terminal_split_ref.clone();
        let folder = (*leaf_data_folder_id).clone();
        let apr = active_project_ref.clone();
        let sp_map = sheet_project_map.clone();
        let notice = notice_dialog.clone();
        Callback::from(move |guid: String| {
            let project_id = (*apr.borrow()).clone();
            lmk.set("synchronizing");
            il.set(true);
            ifo.set(false);
            sp.set(true);

            let ps = ps.clone();
            let cats = (*cats).clone();
            let rs = rs.clone();
            let s_state = s_state.clone();
            let aid = aid.clone();
            let aid_ref = aid_ref.clone();
            let atid = atid.clone();
            let atref = atref.clone();
            let il = il.clone();
            let ifo = ifo.clone();
            let sp = sp.clone();
            let ip = ip.clone();
            let pop = pop.clone();
            let ssf = ssf.clone();
            let ts = ts.clone();
            let ts_ref = ts_ref.clone();
            let folder = folder.clone();
            let sp_map = sp_map.clone();
            let notice = notice.clone();
            spawn_local(async move {
                // どの経路で抜けても必ずローディングを閉じる
                let finish_loading = {
                    let il = il.clone();
                    let ifo = ifo.clone();
                    let sp = sp.clone();
                    move || {
                        ifo.set(true);
                        let ifo_final = ifo.clone();
                        Timeout::new(300, move || {
                            il.set(false);
                            sp.set(false);
                            ifo_final.set(false);
                        })
                        .forget();
                    }
                };
                let now = js_sys::Date::now() as u64;

                let by_guid = collect_drive_sheets_by_guid(&cats).await;
                let loaded = match by_guid.get(&guid) {
                    Some((drive_id, title, cat_id)) => load_sheet_from_drive(drive_id, title, cat_id).await,
                    None => None,
                };
                let sheet = match loaded {
                    Some(sheet) => sheet,
                    None => {
                        // Drive 上に無い: 通知して、設定ファイルからも外す
                        let lang = crate::i18n::Language::detect();
                        notice.set(Some((
                            i18n::t("file_not_found", lang),
                            i18n::t("missing_file_message", lang).replace("{}", &guid),
                        )));
                        if let Some(app_folder) = folder.clone() {
                            let existing: std::collections::HashSet<String> = by_guid.keys().cloned().collect();
                            let mut store = (*ps).clone();
                            if store.prune_missing_sheets(&existing, now) {
                                persist_project_store(&ps, store, app_folder);
                            }
                        }
                        finish_loading();
                        return;
                    }
                };

                // 取得中に同じシートが開かれていた場合は、そのタブを使う（二重に開かない）
                let mut current = (*rs.borrow()).clone();
                let new_keys = sheet_project_keys_of(&sheet);
                let existing_id = current
                    .iter()
                    .find(|s| {
                        (s.drive_id.is_some() && s.drive_id == sheet.drive_id)
                            || sheet_project_keys_of(s).iter().any(|k| new_keys.contains(k))
                    })
                    .map(|s| s.id.clone());
                let target_id = match existing_id {
                    Some(id) => id,
                    None => {
                        current.push(sheet.clone());
                        *rs.borrow_mut() = current.clone();
                        s_state.set(current.clone());
                        let js = sheet.to_js();
                        let ser = serde_wasm_bindgen::Serializer::json_compatible();
                        if let Ok(v) = js.serialize(&ser) {
                            let _ = save_sheet(v).await;
                        }
                        sheet.id.clone()
                    }
                };
                let (title, content) = current
                    .iter()
                    .find(|s| s.id == target_id)
                    .map(|s| (s.title.clone(), s.content.clone()))
                    .unwrap_or((sheet.title.clone(), sheet.content.clone()));

                // 所属の対応表と、設定ファイルの「開いている」状態を更新する
                sp_map.borrow_mut().insert(target_id.clone(), project_id.clone());
                if let Some(app_folder) = folder.clone() {
                    let mut store = (*ps).clone();
                    let mut changed = store.set_sheet_open(&project_id, &guid, true, now) == Some(true);
                    if store.set_sheet_preview(&guid, &content) {
                        changed = true;
                    }
                    if store.set_sheet_extension(&guid, &title) {
                        changed = true;
                    }
                    if changed {
                        persist_project_store(&ps, store, app_folder);
                    }
                }

                // 開いたシートを表示する（ファイル選択ダイアログから開いた時と同じ手順）
                atid.set(None);
                *atref.borrow_mut() = None;
                crate::js_interop::activate_sheet_session(&target_id, &content, &title);
                set_gutter_status("none");
                aid.set(Some(target_id.clone()));
                *aid_ref.borrow_mut() = Some(target_id);
                let title_lc = title.to_lowercase();
                let is_md_default_preview = title_lc.ends_with(".md") || title_lc.ends_with(".markdown");
                apply_preview_visibility(&ip, &pop, is_md_default_preview);
                *ssf.borrow_mut() = true;
                ts.set(false);
                *ts_ref.borrow_mut() = false;
                finish_loading();
                Timeout::new(150, || focus_editor()).forget();
            });
        })
    };

    let tab_infos: Vec<TabInfo> = {
        let rs = sheets_ref.borrow();
        let active_id = active_sheet_id.as_ref();
        let editor_content = active_id.and_then(|_| get_editor_content().as_string());
        let term_ids_current = (*terminal_tab_ids).clone();
        let sheet_ids_current: Vec<String> = rs.iter().map(|s| s.id.clone()).collect();

        // tab_order_refをsheets/terminalsと即時同期
        {
            let mut order = tab_order_ref.borrow_mut();
            order.retain(|id| sheet_ids_current.contains(id) || term_ids_current.contains(id));
            for id in sheet_ids_current.iter().chain(term_ids_current.iter()) {
                if !order.contains(id) {
                    order.push(id.clone());
                }
            }
        }
        let order = tab_order_ref.borrow();

        let mut term_counter = 0u32;
        order.iter().filter_map(|id| {
            if id.starts_with("__TERM__") {
                term_counter += 1;
                Some(TabInfo {
                    id: id.clone(),
                    title: format!("{} {}", i18n::t("terminal", lang), term_counter),
                    is_modified: false,
                    tab_color: "".to_string(),
                    is_local: false,
                })
            } else {
                rs.iter().find(|s| s.id == *id).map(|s| {
                    let content_for_display = if active_id == Some(&s.id) {
                        editor_content.as_deref().unwrap_or(&s.content)
                    } else {
                        &s.content
                    };
                    let is_local_file = s.category == "__LOCAL__";
                    let first_line = content_for_display.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
                    let is_unsaved_new = s.drive_id.is_none() && s.guid.is_none() && !is_local_file;
                    let display = if is_local_file {
                        s.title.clone()
                    } else if first_line.is_empty() || is_unsaved_new {
                        "---".to_string()
                    } else {
                        first_line
                    };
                    TabInfo {
                        id: s.id.clone(),
                        title: display,
                        is_modified: s.is_modified,
                        tab_color: s.tab_color.clone(),
                        is_local: is_local_file,
                    }
                })
            }
        }).collect()
    };


    // タブを「ターミナル」「プロジェクトのシート」「通常のシート」に振り分ける。
    // 同じシートを 2 箇所に出さないため、プロジェクト所属ならドロップダウン側にだけ入れる。
    let active_project = project_store.find(workspace.active()).cloned();
    // 現在のプロジェクトの付箋メモ（docs/STICKY_NOTES_SPEC.md）
    let sticky_notes: Vec<crate::project::StickyNote> =
        active_project.as_ref().map(|p| p.sticky_notes.clone()).unwrap_or_default();
    // 付箋の列が出る／消えるとエディタの幅が変わるので、Ace に大きさを測り直させる
    // （ターミナルは ResizeObserver で追従する）
    // 列は幅を開け閉めするアニメーション（100ms）なので、途中と終わった後に測り直す
    use_effect_with((sticky_notes.is_empty(), *is_sticky_board_visible, *is_mobile_layout), |_| {
        gloo::timers::callback::Timeout::new(50, crate::js_interop::resize_editor).forget();
        gloo::timers::callback::Timeout::new(140, crate::js_interop::resize_editor).forget();
        || ()
    });
    let project_sheet_guids: std::collections::HashSet<String> = active_project
        .as_ref()
        .map(|p| p.sheets.iter().cloned().collect())
        .unwrap_or_default();
    // 現在のプロジェクトに属するタブだけを取り出す。
    // 所属は「実行時の対応表」→「設定ファイルの guid」の順に見る。
    let active_project_id_now = workspace.active().to_string();
    let (terminal_tabs, normal_tabs) = {
        let rs = sheets_ref.borrow();
        let sp_map = sheet_project_map.borrow();
        let tp_map = terminal_project_map.borrow();
        let mut terminals: Vec<TabInfo> = Vec::new();
        let mut normals: Vec<TabInfo> = Vec::new();
        let mut locals: Vec<TabInfo> = Vec::new();
        for tab in tab_infos.iter() {
            if crate::tabs::is_terminal_tab(&tab.id) {
                if tp_map.get(&tab.id).map(|p| p == &active_project_id_now).unwrap_or(false) {
                    // 表示名はプロジェクト内での連番にする
                    terminals.push(TabInfo {
                        title: format!("{} {}", i18n::t("terminal", lang), terminals.len() + 1),
                        ..tab.clone()
                    });
                }
                continue;
            }
            let sheet = rs.iter().find(|s| s.id == tab.id);
            // プロジェクトに追加していないローカルファイルのシート（Web 版など）は常に表示する。
            // デスクトップ版で追加したものは、追加したプロジェクトにだけ出す（docs/PROJECT_LOCAL_FILES_SPEC.md）
            if sheet.map(is_local_sheet).unwrap_or(false) {
                match sp_map.get(&tab.id) {
                    Some(pid) if pid != &active_project_id_now => {}
                    _ => locals.push(tab.clone()),
                }
                continue;
            }
            let belongs = match sp_map.get(&tab.id) {
                Some(pid) => pid == &active_project_id_now,
                None => match sheet {
                    Some(sheet) => sheet_project_keys_of(sheet)
                        .iter()
                        .any(|k| project_sheet_guids.contains(k)),
                    None => false,
                },
            };
            if belongs {
                normals.push(tab.clone());
            }
        }
        // プロジェクトのシートの右側にローカルシートを並べる
        normals.extend(locals);
        (terminals, normals)
    };
    let project_tab_ids: Vec<String> = normal_tabs.iter().map(|t| t.id.clone()).collect();

    // プロジェクトタブのドロップダウンに出す「開いているプロジェクト」一覧
    let open_project_infos: Vec<crate::components::tab_bar::ProjectTabInfo> = workspace
        .open_ids()
        .iter()
        .filter_map(|id| {
            project_store.find(id).map(|p| crate::components::tab_bar::ProjectTabInfo {
                id: p.id.clone(),
                // デフォルトプロジェクトの名前は保存せず、表示時に i18n で解決する
                name: if p.is_default() { i18n::t("default_project", lang) } else { p.name.clone() },
                is_default: p.is_default(),
            })
        })
        .collect();


    let on_tab_select_cb = {
        let aid = active_sheet_id.clone();
        let aid_ref = active_id_ref.clone();
        let rs = sheets_ref.clone();
        let s_state = sheets.clone();
        let sp = is_suppressing_changes.clone();
        let ip = is_preview_visible.clone();
        let atid = active_terminal_id.clone();
        let ts = terminal_split_enabled.clone();
        let ts_ref = terminal_split_ref.clone();
        let ts_map = terminal_split_map.clone();
        let ssf = skip_split_fade.clone();
        let tse = terminal_split_edit_mode.clone();
        let tse_ref = terminal_split_edit_ref.clone();
        let sps_tab = split_pane_sheet_id.clone();
        let sps_tab_ref = split_pane_sheet_id_ref.clone();
        let atref_tab = active_terminal_ref.clone();
        let os_for_tab_select = on_save_cb.clone();
        let las_for_tab_select = local_auto_save_ref.clone();
        let show_term_for_tab = on_show_terminal_cb.clone();
        Callback::from(move |new_id: String| {
            // シートタブかつターミナルのスプリットペインに選択されている場合はクリックを無効化
            if !new_id.starts_with("__TERM__")
                && is_sheet_locked_by_terminal(&new_id, &ts_map.borrow()) {
                return;
            }
            // ターミナルタブ選択（表示処理は共通化した on_show_terminal_cb に委譲）
            if new_id.starts_with("__TERM__") {
                show_term_for_tab.emit(new_id);
                return;
            }
            // シートタブ選択
            let was_on_terminal = (*atref_tab.borrow()).is_some();
            let leaving_terminal_id = (*atref_tab.borrow()).clone();
            atid.set(None);
            *atref_tab.borrow_mut() = None;
            // ターミナルから来た場合: スプリット状態・編集モード・ペインシートIDを保存し、シートへはリセット
            if let Some(ref tid) = leaving_terminal_id {
                ts_map.borrow_mut().insert(tid.clone(), (*ts_ref.borrow(), *tse_ref.borrow(), (*sps_tab_ref.borrow()).clone()));
                *tse_ref.borrow_mut() = false;
                tse.set(false);
                sps_tab.set(None);
                *sps_tab_ref.borrow_mut() = None;
            }
            // RefCellから最新のactive_idを取得
            let current_aid = (*aid_ref.borrow()).clone();
            if current_aid.as_ref() == Some(&new_id) {
                // ターミナルから同じシートに戻る場合: スプリット状態を復元（フェードなし）
                if was_on_terminal {
                    let sheets_list = (*rs.borrow()).clone();
                    if let Some(sheet) = sheets_list.iter().find(|s| s.id == new_id) {
                        *ssf.borrow_mut() = true;
                        ts.set(sheet.is_split);
                        *ts_ref.borrow_mut() = sheet.is_split;
                    }
                }
                return;
            }
            // 現在のエディタ状態を保存し、変更があればIndexedDBに直接保存
            sp.set(true);
            if let Some(old_id) = current_aid {
                if was_on_terminal {
                    // ターミナルから来た場合: エディタ内容は変わっていないので保存不要
                } else {
                    // Undo履歴を保存
                    crate::js_interop::save_undo_state(&old_id);
                    let editor_state = crate::js_interop::get_editor_state();
                    let cur_c_val = get_editor_content();
                    if let Some(cur_c) = cur_c_val.as_string() {
                        // プレビュースクロール位置を保存（全画面・スプリット両対応）
                        let preview_scroll = web_sys::window()
                            .and_then(|w| w.document())
                            .and_then(|d| {
                                d.query_selector(".absolute.inset-0.overflow-y-auto").ok().flatten()
                                    .or_else(|| d.get_element_by_id("split-preview-scroll"))
                            })
                            .map(|el| el.scroll_top() as f64)
                            .unwrap_or(0.0);
                        let mut us = (*rs.borrow()).clone();
                        let mut should_drive_save = false;
                        if let Some(sheet) = us.iter_mut().find(|x| x.id == old_id) {
                            sheet.editor_state = Some(editor_state);
                            sheet.preview_scroll_top = preview_scroll;
                            sheet.is_split = *ts_ref.borrow(); // スプリット状態を保存
                            if sheet.content != cur_c {
                                sheet.content = cur_c.clone();
                                if sheet.drive_id.is_some() || sheet.guid.is_some() {
                                    sheet.is_modified = true;
                                }
                            }
                            // IndexedDBにtemp保存（on_save_cbを使わず直接保存）
                            if sheet.is_modified {
                                sheet.temp_content = Some(sheet.content.clone());
                                sheet.temp_timestamp = Some(js_sys::Date::now() as u64);
                                let js = sheet.to_js();
                                let ser = serde_wasm_bindgen::Serializer::json_compatible();
                                if let Ok(v) = js.serialize(&ser) {
                                    spawn_local(async move { let _ = save_sheet(v).await; });
                                }
                                // タブ切り替え時の Drive/Local 保存トリガー条件
                                // （change handler の trigger_drive_sync と同じロジック）
                                let is_drive = (sheet.category != "__LOCAL__" && !sheet.category.is_empty())
                                    || (sheet.category != "__LOCAL__" && sheet.category.is_empty() && !sheet.title.starts_with("Untitled.txt"))
                                    || (sheet.category == "__LOCAL__" && *las_for_tab_select.borrow());
                                if is_drive {
                                    should_drive_save = true;
                                }
                            }
                        }
                        *rs.borrow_mut() = us.clone();
                        s_state.set(us);
                        // aid を切り替える前に Drive 保存を発火
                        // override_id で切替元シートを明示指定（on_save_cb は sheets_ref から content を読む）
                        if should_drive_save {
                            os_for_tab_select.emit((false, Some(old_id.clone())));
                        }
                    }
                }
            }
            // 新タブの内容をロード（シート別 EditSession に切替）
            let sheets_list = (*rs.borrow()).clone();
            if let Some(sheet) = sheets_list.iter().find(|s| s.id == new_id) {
                gloo::console::log!(format!("[Leaf-DBG] TAB_SELECT load new_id={} content.first20={:?}", new_id, sheet.content.chars().take(20).collect::<String>()));
                crate::js_interop::activate_sheet_session(&new_id, &sheet.content, &sheet.title);
                if let Some(ref state) = sheet.editor_state {
                    crate::js_interop::set_editor_state(state);
                }
                if sheet.drive_id.is_none() && sheet.guid.is_none() {
                    if sheet.category == "__LOCAL__" { set_gutter_status("local"); } else { set_gutter_status("unsaved"); }
                } else if sheet.is_modified {
                    set_gutter_status("unsaved");
                } else {
                    set_gutter_status("none");
                }
                // タブ毎の表示モードを復元（フェードなし）
                ip.set(sheet.is_preview);
                *ssf.borrow_mut() = true;
                ts.set(sheet.is_split);
                *ts_ref.borrow_mut() = sheet.is_split;
            }
            aid.set(Some(new_id.clone()));
            *aid_ref.borrow_mut() = Some(new_id);
            let sp_inner = sp.clone();
            Timeout::new(100, move || { sp_inner.set(false); focus_editor(); }).forget();
        })
    };

    let on_tab_close_cb = {
        let tp_map_for_close = terminal_project_map.clone();
        let sp_map_close = sheet_project_map.clone();
        let local_op_close = queue_local_file_op.clone();
        let ws_close = workspace.clone();
        let ps_close = project_store.clone();
        let folder_close = (*leaf_data_folder_id).clone();
        let rs = sheets_ref.clone();
        let pending = pending_close_tab.clone();
        let pending_unsynced = pending_close_unsynced_tab.clone();
        let s_state = sheets.clone();
        let tids_ref_close = terminal_ids_ref.clone();
        let ttids_close = terminal_tab_ids.clone();
        let atid_close = active_terminal_id.clone();
        let atref_close = active_terminal_ref.clone();
        let aid = active_sheet_id.clone();
        let aid_ref = active_id_ref.clone();
        let tci_close = tab_closing_id.clone();
        let sp = is_suppressing_changes.clone();
        let ncid = no_category_folder_id.clone();
        let nc = network_connected.clone();
        let to_ref_close = tab_order_ref.clone();
        let tsh_close = TerminalSplitHandles {
            ts_state: terminal_split_enabled.clone(),
            ts_ref: terminal_split_ref.clone(),
            tse_state: terminal_split_edit_mode.clone(),
            tse_ref: terminal_split_edit_ref.clone(),
            sps_state: split_pane_sheet_id.clone(),
            sps_ref: split_pane_sheet_id_ref.clone(),
            skip_fade: skip_split_fade.clone(),
            map: terminal_split_map.clone(),
        };
        Callback::from(move |close_id: String| {
            // シートを閉じたら、現在のプロジェクトからも外す
            // （所属したままだと次にそのプロジェクトを開いた時に復活してしまう）
            if !close_id.starts_with("__TERM__") {
                // プロジェクトに追加したローカルファイルは、プロジェクトに残したまま「閉じた」にする
                // （Alt+R の下段から開き直せる。docs/PROJECT_LOCAL_FILES_SPEC.md）
                let local_path = rs
                    .borrow()
                    .iter()
                    .find(|s| s.id == close_id && is_local_sheet(s))
                    .and_then(|s| s.local_path.clone());
                if let (Some(path), Some(project_id)) = (local_path, sp_map_close.borrow().get(&close_id).cloned()) {
                    local_op_close(LocalFileOp::Close { project_id, path });
                }
                if let Some(app_folder) = folder_close.clone() {
                    let sheet = rs.borrow().iter().find(|s| s.id == close_id).cloned();
                    // ローカルシートはプロジェクトに属さないので対象外
                    if let Some(sheet) = sheet.filter(|s| !is_local_sheet(s)) {
                        let mut next = (*ps_close).clone();
                        let now = js_sys::Date::now() as u64;
                        let pid = ws_close.active().to_string();
                        let removed = sheet_project_keys_of(&sheet)
                            .iter()
                            .any(|k| next.remove_sheet(&pid, k, now));
                        if removed {
                            persist_project_store(&ps_close, next, app_folder);
                        }
                    }
                }
            }
            // ターミナルタブの閉じ処理
            if close_id.starts_with("__TERM__") {
                let was_active = atref_close.borrow().as_ref() == Some(&close_id);
                // 閉じる前に隣接タブを特定（左優先）
                let next_tab = if was_active {
                    let order = to_ref_close.borrow();
                    let idx = order.iter().position(|x| x == &close_id);
                    idx.and_then(|i| {
                        if i > 0 { order.get(i - 1).cloned() } else { order.get(i + 1).cloned() }
                    })
                } else { None };
                // フェードアウト後にターミナルを閉じる
                tci_close.set(Some(close_id.clone()));
                let tci2 = tci_close.clone();
                let close_id2 = close_id.clone();
                let tids2 = tids_ref_close.clone();
                let tp_map_close = tp_map_for_close.clone();
                let ttids2 = ttids_close.clone();
                let atid2 = atid_close.clone();
                let atref2 = atref_close.clone();
                let aid2 = aid.clone();
                let aid_ref2 = aid_ref.clone();
                Timeout::new(300, move || {
                tci2.set(None);
                crate::js_interop::terminal_close(&close_id2);
                    tp_map_close.borrow_mut().remove(&close_id2);
                    tids2.borrow_mut().retain(|x| x != &close_id2);
                    ttids2.set(tids2.borrow().clone());
                    if was_active {
                        atid2.set(None);
                        *atref2.borrow_mut() = None;
                        if let Some(ref next) = next_tab {
                            if next.starts_with("__TERM__") {
                                atid2.set(Some(next.clone()));
                                *atref2.borrow_mut() = Some(next.clone());
                            } else {
                                aid2.set(Some(next.clone()));
                                *aid_ref2.borrow_mut() = Some(next.clone());
                            }
                        }
                        Timeout::new(50, || {
                            crate::js_interop::resize_editor();
                            crate::js_interop::focus_editor();
                        }).forget();
                    }
                }).forget();
                return;
            }
            // 現在のエディタ内容を反映
            if let Some(current_aid) = (*aid).clone() {
                if current_aid == close_id {
                    let cur_c_val = get_editor_content();
                    if let Some(cur_c) = cur_c_val.as_string() {
                        let mut us = (*rs.borrow()).clone();
                        if let Some(sheet) = us.iter_mut().find(|x| x.id == close_id) {
                            if sheet.content != cur_c { sheet.content = cur_c; }
                        }
                        *rs.borrow_mut() = us.clone();
                        s_state.set(us);
                    }
                }
            }
            // 未同期チェック（オフライン＋未保存変更あり）
            let sheets_list = (*rs.borrow()).clone();
            if let Some(sheet) = sheets_list.iter().find(|s| s.id == close_id) {
                if sheet.is_modified && !*nc {
                    pending_unsynced.set(Some(close_id));
                    return;
                }
                if sheet.is_modified {
                    pending.set(Some(close_id));
                    return;
                }
            }
            // 未保存でなければ直接閉じる
            // 閉じた後に選ぶ隣のタブが別プロジェクトのシートにならないよう、
            // 並び順を現在のプロジェクトのものだけに絞る
            let project_id_now = ws_close.active().to_string();
            let scoped_order = project_scoped_order(
                &to_ref_close.borrow(),
                &rs.borrow(),
                &project_id_now,
                &sp_map_close.borrow(),
                &tp_map_for_close.borrow(),
                &ps_close,
            );
            close_tab_direct(close_id, rs.clone(), s_state.clone(), aid.clone(), sp.clone(), ncid.clone(), Some(aid_ref.clone()), scoped_order, Some(atid_close.clone()), Some(atref_close.clone()), Some(tsh_close.clone()), Some((project_id_now.clone(), sp_map_close.clone())));
        })
    };

    // スプリットクローズダイアログのキーボードハンドラ
    {
        let is_open = *is_split_close_dialog_visible;
        let sel_state = split_close_selected.clone();
        let sel_ref = split_close_selected_ref.clone();
        let d = is_split_close_dialog_visible.clone();
        let atref = active_terminal_ref.clone();
        let tab_close = on_tab_close_cb.clone();
        let ts_enabled = terminal_split_enabled.clone();
        let ts_ref = terminal_split_ref.clone();
        let sp_sheet = split_pane_sheet_id.clone();
        let sp_sheet_ref = split_pane_sheet_id_ref.clone();
        let ts_map_split_close = terminal_split_map.clone();
        use_effect_with(is_open, move |&open| {
            if !open {
                return Box::new(|| ()) as Box<dyn FnOnce()>;
            }
            // ダイアログ表示時に選択をリセット
            *sel_ref.borrow_mut() = 0;
            sel_state.set(0);
            let window = web_sys::window().unwrap();
            let mut opts = gloo::events::EventListenerOptions::run_in_capture_phase();
            opts.passive = false;
            let listener = gloo::events::EventListener::new_with_options(&window, "keydown", opts, move |e| {
                let ke = e.unchecked_ref::<web_sys::KeyboardEvent>();
                match ke.key().as_str() {
                    "ArrowLeft" | "ArrowRight" => {
                        e.stop_immediate_propagation(); e.prevent_default();
                        let cur = *sel_ref.borrow();
                        let new_sel = if cur == 0 { 1 } else { 0 };
                        *sel_ref.borrow_mut() = new_sel;
                        sel_state.set(new_sel);
                    }
                    "Enter" => {
                        e.stop_immediate_propagation(); e.prevent_default();
                        let sel = *sel_ref.borrow();
                        d.set(false);
                        if sel == 0 {
                            // ターミナルを閉じる
                            if let Some(tid) = atref.borrow().as_ref().cloned() {
                                *ts_ref.borrow_mut() = false;
                                ts_enabled.set(false);
                                sp_sheet.set(None);
                                *sp_sheet_ref.borrow_mut() = None;
                                ts_map_split_close.borrow_mut().insert(tid.clone(), (false, false, None));
                                tab_close.emit(tid);
                            }
                        } else {
                            // プレビューを閉じる
                            *ts_ref.borrow_mut() = false;
                            ts_enabled.set(false);
                            sp_sheet.set(None);
                            *sp_sheet_ref.borrow_mut() = None;
                            if let Some(tid) = atref.borrow().as_ref().cloned() {
                                ts_map_split_close.borrow_mut().insert(tid.clone(), (false, false, None));
                                gloo::timers::callback::Timeout::new(50, move || {
                                    crate::js_interop::terminal_focus(&tid);
                                }).forget();
                            }
                        }
                    }
                    "Escape" => {
                        e.stop_immediate_propagation(); e.prevent_default();
                        d.set(false);
                        if let Some(tid) = atref.borrow().as_ref().cloned() {
                            gloo::timers::callback::Timeout::new(50, move || {
                                crate::js_interop::terminal_focus(&tid);
                            }).forget();
                        }
                    }
                    _ => {}
                }
            });
            Box::new(move || drop(listener)) as Box<dyn FnOnce()>
        });
    }

    let on_close_tab_confirm = {
        let pending = pending_close_tab.clone();
        let rs = sheets_ref.clone();
        let s_state = sheets.clone();
        let aid = active_sheet_id.clone();
        let aid_ref = active_id_ref.clone();
        let sp = is_suppressing_changes.clone();
        let ncid = no_category_folder_id.clone();
        let to = tab_order_ref.clone();
        let atid = active_terminal_id.clone();
        let atref = active_terminal_ref.clone();
        let ws_sc = workspace.clone();
        let ps_sc = project_store.clone();
        let sp_map_sc = sheet_project_map.clone();
        let tp_map_sc = terminal_project_map.clone();
        let tsh_cc = TerminalSplitHandles {
            ts_state: terminal_split_enabled.clone(),
            ts_ref: terminal_split_ref.clone(),
            tse_state: terminal_split_edit_mode.clone(),
            tse_ref: terminal_split_edit_ref.clone(),
            sps_state: split_pane_sheet_id.clone(),
            sps_ref: split_pane_sheet_id_ref.clone(),
            skip_fade: skip_split_fade.clone(),
            map: terminal_split_map.clone(),
        };
        Callback::from(move |_: ()| {
            if let Some(close_id) = (*pending).clone() {
                pending.set(None);
                let scoped_order = project_scoped_order(&to.borrow(), &rs.borrow(), ws_sc.active(), &sp_map_sc.borrow(), &tp_map_sc.borrow(), &ps_sc);
                close_tab_direct(close_id, rs.clone(), s_state.clone(), aid.clone(), sp.clone(), ncid.clone(), Some(aid_ref.clone()), scoped_order, Some(atid.clone()), Some(atref.clone()), Some(tsh_cc.clone()), Some((ws_sc.active().to_string(), sp_map_sc.clone())));
            }
        })
    };

    let on_close_unsynced_tab_confirm = {
        let pending = pending_close_unsynced_tab.clone();
        let rs = sheets_ref.clone();
        let s_state = sheets.clone();
        let aid = active_sheet_id.clone();
        let aid_ref = active_id_ref.clone();
        let sp = is_suppressing_changes.clone();
        let ncid = no_category_folder_id.clone();
        let to = tab_order_ref.clone();
        let atid = active_terminal_id.clone();
        let atref = active_terminal_ref.clone();
        let ws_sc = workspace.clone();
        let ps_sc = project_store.clone();
        let sp_map_sc = sheet_project_map.clone();
        let tp_map_sc = terminal_project_map.clone();
        let tsh_ucc = TerminalSplitHandles {
            ts_state: terminal_split_enabled.clone(),
            ts_ref: terminal_split_ref.clone(),
            tse_state: terminal_split_edit_mode.clone(),
            tse_ref: terminal_split_edit_ref.clone(),
            sps_state: split_pane_sheet_id.clone(),
            sps_ref: split_pane_sheet_id_ref.clone(),
            skip_fade: skip_split_fade.clone(),
            map: terminal_split_map.clone(),
        };
        Callback::from(move |_: ()| {
            if let Some(close_id) = (*pending).clone() {
                pending.set(None);
                let scoped_order = project_scoped_order(&to.borrow(), &rs.borrow(), ws_sc.active(), &sp_map_sc.borrow(), &tp_map_sc.borrow(), &ps_sc);
                close_tab_direct(close_id, rs.clone(), s_state.clone(), aid.clone(), sp.clone(), ncid.clone(), Some(aid_ref.clone()), scoped_order, Some(atid.clone()), Some(atref.clone()), Some(tsh_ucc.clone()), Some((ws_sc.active().to_string(), sp_map_sc.clone())));
            }
        })
    };

    let on_tab_reorder_cb = {
        let to_ref = tab_order_ref.clone();
        let to_state = tab_order_state.clone();
        Callback::from(move |(from_id, to_id): ReorderEvent| {
            let mut order = to_ref.borrow_mut();
            let fi = order.iter().position(|x| *x == from_id);
            let ti = order.iter().position(|x| *x == to_id);
            if let (Some(fi), Some(ti)) = (fi, ti) {
                if fi != ti {
                    let item = order.remove(fi);
                    order.insert(ti, item);
                    to_state.set(order.clone());
                }
            }
        })
    };
    let on_tab_drag_end_cb = {
        // シートの内部順序もtab_orderに合わせる
        let rs = sheets_ref.clone();
        let s_state = sheets.clone();
        let to_ref = tab_order_ref.clone();
        Callback::from(move |_: ()| {
            let order = to_ref.borrow();
            let mut us = (*rs.borrow()).clone();
            us.sort_by_key(|s| order.iter().position(|id| *id == s.id).unwrap_or(usize::MAX));
            *rs.borrow_mut() = us.clone();
            s_state.set(us);
        })
    };

    // tab_orderをsheets/terminalsと同期（新規追加・削除を検知）
    {
        let sheets_ids: Vec<String> = sheets.iter().map(|s| s.id.clone()).collect();
        let term_ids = (*terminal_tab_ids).clone();
        let to_ref = tab_order_ref.clone();
        let to_state = tab_order_state.clone();
        use_effect_with((sheets_ids, term_ids), move |(s_ids, t_ids)| {
            let mut order = to_ref.borrow_mut();
            // 存在しないIDを除去
            order.retain(|id| s_ids.contains(id) || t_ids.contains(id));
            // 新規IDを末尾に追加
            for id in s_ids.iter().chain(t_ids.iter()) {
                if !order.contains(id) {
                    order.push(id.clone());
                }
            }
            to_state.set(order.clone());
            || ()
        });
    }

    // active_terminal_idをRefCellに同期
    {
        let atref = active_terminal_ref.clone();
        let atid = (*active_terminal_id).clone();
        use_effect_with(atid, move |v| { *atref.borrow_mut() = v.clone(); || () });
    }

    // ターミナル表示切替
    {
        let atid = (*active_terminal_id).clone();
        let tfs_open = *terminal_font_size;
        use_effect_with(atid, move |atid| {
            if let Some(ref tid) = atid {
                let tid_clone = tid.clone();
                Timeout::new(50, move || {
                    let container_id = "terminal-area".to_string();
                    if !crate::js_interop::terminal_is_open(&tid_clone) {
                        spawn_local(async move {
                            crate::js_interop::terminal_open(&tid_clone, &container_id, 80, 24).await;
                            crate::js_interop::terminal_set_font_size(tfs_open);
                            crate::js_interop::terminal_focus(&tid_clone);
                        });
                    } else {
                        crate::js_interop::terminal_focus(&tid_clone);
                    }
                }).forget();
            }
            || ()
        });
    }

    // ターミナル終了イベント（シェルがCtrl+Dなどで終了した場合）
    {
        let tids_ref_exit = terminal_ids_ref.clone();
        let ttids_exit = terminal_tab_ids.clone();
        let atid_exit = active_terminal_id.clone();
        let atref_exit = active_terminal_ref.clone(); // RefCellで最新値を確実に取得
        let to_ref_exit = tab_order_ref.clone();
        let aid_exit = active_sheet_id.clone();
        let aid_ref_exit = active_id_ref.clone();
        let terminal_split_ref_exit = terminal_split_ref.clone();
        let terminal_split_exit = terminal_split_enabled.clone();
        let terminal_split_edit_ref_exit = terminal_split_edit_ref.clone();
        let terminal_split_edit_exit = terminal_split_edit_mode.clone();
        let split_pane_sheet_id_exit = split_pane_sheet_id.clone();
        let split_pane_sheet_id_ref_exit = split_pane_sheet_id_ref.clone();
        let sheets_ref_exit = sheets_ref.clone();
        let is_preview_exit = is_preview_visible.clone();
        let ts_map_exit = terminal_split_map.clone();
        use_effect_with((), move |_| {
            let window = web_sys::window().unwrap();
            let tp_map_exit = terminal_project_map.clone();
            let listener = EventListener::new(&window, "terminal-exit", move |e| {
                let ce = e.unchecked_ref::<web_sys::CustomEvent>();
                let detail = ce.detail();
                if let Some(id) = js_sys::Reflect::get(&detail, &JsValue::from_str("id")).ok().and_then(|v| v.as_string()) {
                    // RefCellから最新のactive_terminal_idを取得
                    let was_active = atref_exit.borrow().as_ref() == Some(&id);
                    // 隣接タブを特定（左優先）
                    let next_tab = if was_active {
                        let order = to_ref_exit.borrow();
                        let idx = order.iter().position(|x| x == &id);
                        idx.and_then(|i| {
                            if i > 0 { order.get(i - 1).cloned() } else { order.get(i + 1).cloned() }
                        })
                    } else { None };
                    crate::js_interop::terminal_close(&id);
                    tp_map_exit.borrow_mut().remove(&id);
                    tids_ref_exit.borrow_mut().retain(|x| x != &id);
                    ttids_exit.set(tids_ref_exit.borrow().clone());
                    // 終了したターミナルのスプリット状態エントリを削除
                    ts_map_exit.borrow_mut().remove(&id);
                    if was_active {
                        atid_exit.set(None);
                        *atref_exit.borrow_mut() = None;
                        // 分割ペインと編集モードをリセット
                        *terminal_split_ref_exit.borrow_mut() = false;
                        terminal_split_exit.set(false);
                        *terminal_split_edit_ref_exit.borrow_mut() = false;
                        terminal_split_edit_exit.set(false);
                        split_pane_sheet_id_exit.set(None);
                        *split_pane_sheet_id_ref_exit.borrow_mut() = None;
                        if let Some(ref next) = next_tab {
                            if next.starts_with("__TERM__") {
                                // ターミナルのスプリット状態・編集モード・ペインシートIDを復元
                                let (split, edit, pane_sheet) = ts_map_exit.borrow().get(next.as_str()).cloned().unwrap_or((false, false, None));
                                *terminal_split_ref_exit.borrow_mut() = split;
                                terminal_split_exit.set(split);
                                *terminal_split_edit_ref_exit.borrow_mut() = edit;
                                terminal_split_edit_exit.set(edit);
                                split_pane_sheet_id_exit.set(pane_sheet.clone());
                                *split_pane_sheet_id_ref_exit.borrow_mut() = pane_sheet;
                                atid_exit.set(Some(next.clone()));
                                *atref_exit.borrow_mut() = Some(next.clone());
                            } else {
                                // シートの表示モードを復元
                                let sheets_list = sheets_ref_exit.borrow();
                                if let Some(sheet) = sheets_list.iter().find(|s| s.id == *next) {
                                    is_preview_exit.set(sheet.is_preview);
                                    *terminal_split_ref_exit.borrow_mut() = sheet.is_split;
                                    terminal_split_exit.set(sheet.is_split);
                                }
                                drop(sheets_list);
                                aid_exit.set(Some(next.clone()));
                                *aid_ref_exit.borrow_mut() = Some(next.clone());
                            }
                        }
                        Timeout::new(50, || {
                            crate::js_interop::resize_editor();
                            crate::js_interop::focus_editor();
                        }).forget();
                    }
                }
            });
            move || { drop(listener); }
        });
    }

    // Tauri版: 起動時にウィンドウ透明度/ブラーを適用
    {
        let opacity = *window_opacity;
        let blur = *window_blur;
        use_effect_with((), move |_| {
            if (crate::js_interop::is_macos_tauri() || crate::js_interop::is_windows_tauri()) && opacity < 100 {
                crate::js_interop::set_window_opacity(opacity as f64 / 100.0);
            }
            if crate::js_interop::is_windows_tauri() && blur > 0 {
                crate::js_interop::set_window_blur(blur);
            }
            || ()
        });
    }

    // スプリッタードラッグコールバック
    let on_splitter_mousedown = {
        let is_dragging = is_splitter_dragging.clone();
        Callback::from(move |e: MouseEvent| {
            e.prevent_default();
            *is_dragging.borrow_mut() = true;
        })
    };

    let on_container_mousemove = {
        let is_dragging = is_splitter_dragging.clone();
        let ratio = split_ratio.clone();
        let ratio_ref = split_ratio_ref.clone();
        Callback::from(move |e: MouseEvent| {
            if !*is_dragging.borrow() { return; }
            let target = e.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok());
            if let Some(el) = target {
                let rect = el.get_bounding_client_rect();
                let x = e.client_x() as f64;
                let new_ratio = ((x - rect.left()) / rect.width()).clamp(0.25, 0.75);
                if (*ratio_ref.borrow() - new_ratio).abs() > 0.002 {
                    *ratio_ref.borrow_mut() = new_ratio;
                    ratio.set(new_ratio);
                }
            }
        })
    };

    let on_container_mouseup = {
        let is_dragging = is_splitter_dragging.clone();
        Callback::from(move |_: MouseEvent| {
            *is_dragging.borrow_mut() = false;
        })
    };

    // 分割が解除された時に編集モードをリセット
    {
        let edit_mode = terminal_split_edit_mode.clone();
        let edit_ref = terminal_split_edit_ref.clone();
        let split_open_i = *terminal_split_enabled;
        use_effect_with(split_open_i, move |&active| {
            if !active {
                *edit_ref.borrow_mut() = false;
                edit_mode.set(false);
            }
            || ()
        });
    }

    // 分割比率・分割状態切り替え時にエディタをリサイズ
    {
        let ratio_i = (*split_ratio * 1000.0) as i32;
        let split_open_i = *terminal_split_enabled;
        use_effect_with((ratio_i, split_open_i), move |_| {
            crate::js_interop::resize_editor();
            || ()
        });
    }

    // 分割プレビュー有効時にカーソル同期を設定（ターミナルアクティブ時は解除）
    {
        let is_split_i = *terminal_split_enabled && (*active_terminal_id).is_none();
        use_effect_with(is_split_i, move |&is_split| {
            if is_split {
                crate::js_interop::setup_cursor_sync();
            } else {
                crate::js_interop::teardown_cursor_sync();
            }
            move || {
                crate::js_interop::teardown_cursor_sync();
            }
        });
    }

    // terminal_split_enabled が true で:
    //   - ターミナルアクティブ → ターミナル左・シート右（terminal split）
    //   - シートのみアクティブ → エディタ左・シートプレビュー右（sheet split）
    let is_split_view = *terminal_split_enabled && (*active_terminal_id).is_none() && (*active_sheet_id).is_some();
    let is_terminal_split = *terminal_split_enabled && (*active_terminal_id).is_some() && (*active_sheet_id).is_some();
    let active_content_id = if (*active_terminal_id).is_some() { (*active_terminal_id).clone() } else { (*active_sheet_id).clone() };
    let is_content_closing = (*tab_closing_id).is_some() && *tab_closing_id == active_content_id;
    let is_terminal_closing = is_content_closing && (*active_terminal_id).is_some();

    // 右ペインのフェードイン／アウト制御
    {
        let mounted = split_pane_mounted.clone();
        let opacity = split_pane_opacity.clone();
        let is_terminal = split_pane_is_terminal.clone();
        let showing = is_split_view || is_terminal_split;
        let is_term = is_terminal_split;
        let skip_fade = skip_split_fade.clone();
        use_effect_with(showing, move |&showing| {
            let no_fade = *skip_fade.borrow();
            *skip_fade.borrow_mut() = false;
            if no_fade {
                // タブ切り替え時: フェードなしで即座に表示/非表示
                is_terminal.set(is_term);
                mounted.set(showing);
                opacity.set(showing);
            } else if showing {
                is_terminal.set(is_term);
                mounted.set(true);
                let opacity2 = opacity.clone();
                gloo::timers::callback::Timeout::new(10, move || {
                    opacity2.set(true);
                }).forget();
            } else {
                // ブラウザが opacity-100 を描画した後に opacity-0 へ変更するため
                // 1フレーム待ってから opacity を下げ、その後 100ms でアンマウント
                let opacity2 = opacity.clone();
                let mounted2 = mounted.clone();
                gloo::timers::callback::Timeout::new(8, move || {
                    opacity2.set(false);
                    gloo::timers::callback::Timeout::new(300, move || {
                        mounted2.set(false);
                    }).forget();
                }).forget();
            }
            || ()
        });
    }

    // 編集モード: Aceエディタの初期化/破棄 + 変更イベントリスナー
    {
        let sheets_r = sheets_ref.clone();
        let sheets_s = sheets.clone();
        let aid_r = active_id_ref.clone();
        let split_pane_sid_r = split_pane_sheet_id.clone();
        let os = on_save_cb.clone();
        let debounce = split_edit_debounce.clone();
        let is_saving_split = saving_sheet_id.clone();
        // NOTE: saving_id_ref は on_save_cb の並行保存 lock 専用。split-editor-changed は触らない。
        let edit_mode = *terminal_split_edit_mode;
        use_effect_with(edit_mode, move |&editing| {
            if editing {
                // ターミナルスプリット時は split_pane_sheet_id を優先、なければ active_sheet_id
                let split_pane_id = (*split_pane_sid_r).clone();
                let is_terminal_split = split_pane_id.is_some();
                let (content, filename) = {
                    let id = split_pane_id.clone().or_else(|| aid_r.borrow().clone());
                    if let Some(id) = id {
                        let c = if is_terminal_split {
                            // ターミナルスプリット: メインエディタではなくsheets_rから取得
                            sheets_r.borrow().iter().find(|s| s.id == id)
                                .map(|s| s.content.clone()).unwrap_or_default()
                        } else {
                            get_editor_content().as_string().unwrap_or_else(|| {
                                sheets_r.borrow().iter().find(|s| s.id == id)
                                    .map(|s| s.content.clone()).unwrap_or_default()
                            })
                        };
                        let f = sheets_r.borrow().iter().find(|s| s.id == id)
                            .map(|s| s.title.clone()).unwrap_or_default();
                        (c, f)
                    } else { ("".to_string(), "".to_string()) }
                };
                // DOMが描画された後にAceエディタを初期化
                let content_c = content.clone();
                let filename_c = filename.clone();
                let sheet_id_c = split_pane_id.clone().or_else(|| aid_r.borrow().clone()).unwrap_or_default();
                gloo::timers::callback::Timeout::new(20, move || {
                    crate::js_interop::init_split_editor("split-edit-editor", &content_c, &filename_c, &sheet_id_c);
                }).forget();
                // "split-editor-changed" イベントで自動保存
                // detail.final=true の場合のみ Drive 保存 + メインエディタ再ロード
                let split_pane_id_for_listener = split_pane_id.clone();
                let window = web_sys::window().unwrap();
                let listener = gloo::events::EventListener::new(&window, "split-editor-changed", move |e: &web_sys::Event| {
                    let is_final = e
                        .dyn_ref::<web_sys::CustomEvent>()
                        .and_then(|ce| {
                            js_sys::Reflect::get(&ce.detail(), &JsValue::from_str("final")).ok()
                        })
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);

                    let content = crate::js_interop::get_split_editor_content();
                    let aid = split_pane_id_for_listener.clone().or_else(|| (*aid_r.borrow()).clone());
                    if let Some(id) = aid {
                        // 保存中インジケータを表示（UI用のみ）
                        is_saving_split.set(Some(id.clone()));
                        let mut cur = (*sheets_r.borrow()).clone();
                        let mut content_changed = false;
                        if let Some(sheet) = cur.iter_mut().find(|s| s.id == id) {
                            if sheet.content != content {
                                let now = js_sys::Date::now() as u64;
                                sheet.content = content.clone();
                                sheet.is_modified = true;
                                sheet.temp_content = Some(content.clone());
                                sheet.temp_timestamp = Some(now);
                                content_changed = true;
                                let js = JSSheet { id: sheet.id.clone(), guid: sheet.guid.clone(), category: sheet.category.clone(), title: sheet.title.clone(), content: content.clone(), is_modified: true, drive_id: sheet.drive_id.clone(), temp_content: Some(content.clone()), temp_timestamp: Some(now), last_sync_timestamp: sheet.last_sync_timestamp, tab_color: sheet.tab_color.clone(), total_size: sheet.total_size, loaded_bytes: sheet.loaded_bytes, needs_bom: sheet.needs_bom, is_preview: sheet.is_preview, created_at: sheet.created_at };
                                let is_saving_inner = is_saving_split.clone();
                                spawn_local(async move {
                                    let ser = serde_wasm_bindgen::Serializer::json_compatible();
                                    if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; }
                                    // IndexedDB保存完了後にインジケータを解除
                                    is_saving_inner.set(None);
                                });
                            } else {
                                is_saving_split.set(None);
                            }
                        }
                        if content_changed {
                            *sheets_r.borrow_mut() = cur.clone();
                            sheets_s.set(cur);
                        }

                        // Drive 保存のスケジュール:
                        //  - 通常の入力（final=false）: 3 秒無入力で発火（バックグラウンド保存）
                        //  - スプリット解除（final=true）: メインエディタへ再ロード + 即座に Drive 保存
                        if content_changed || is_final {
                            let os_c = os.clone();
                            let delay_ms = if is_final { 200 } else { 3000 };
                            let id_for_debounce = id.clone();
                            *debounce.borrow_mut() = Some(gloo::timers::callback::Timeout::new(delay_ms, move || { os_c.emit((false, Some(id_for_debounce))); }));
                        }
                        if is_final {
                            // メインエディタが「保存対象シート」のセッションを表示している場合のみ
                            // load_editor_content で同期する。タブ切替直後は既に新シートの
                            // EditSession に切り替わっているため、ここで setValue すると
                            // 新タブの内容が古いスプリット内容で上書きされる事故になる。
                            let current_aid = (*aid_r.borrow()).clone();
                            if current_aid.as_ref() == Some(&id) {
                                load_editor_content(&content);
                            } else {
                                crate::js_interop::update_sheet_content_external(&id, &content);
                            }
                        }
                    }
                });
                Box::new(move || {
                    // destroy_split_editor は dirty な場合に split-editor-changed を dispatch するため、
                    // listener を drop する前に呼ぶ必要がある。
                    crate::js_interop::destroy_split_editor();
                    drop(listener);
                }) as Box<dyn FnOnce()>
            } else {
                Box::new(|| ()) as Box<dyn FnOnce()>
            }
        });
    }

    let left_width_style = if *split_pane_mounted {
        format!("width: {}%", (*split_ratio * 100.0) as i32)
    } else {
        "width: 100%".to_string()
    };
    // 分割ペインのコンテンツ: タブ選択がある場合はそのシート、なければアクティブシート
    let split_pane_content = if is_split_view || is_terminal_split {
        if let Some(ref sid) = *split_pane_sheet_id {
            // 特定のシートを表示
            sheets_ref.borrow().iter().find(|s| s.id == *sid).map(|s| s.content.clone()).unwrap_or_default()
        } else {
            // アクティブシートを表示
            let aid = (*active_sheet_id).clone();
            if let Some(id) = aid {
                get_editor_content().as_string().unwrap_or_else(|| {
                    sheets.iter().find(|s| s.id == id).map(|s| s.content.clone()).unwrap_or_default()
                })
            } else { "".to_string() }
        }
    } else { "".to_string() };
    // 分割ペインで表示するシートの拡張子
    let split_pane_ext = {
        let supported_exts = vec!["txt","md","js","ts","rs","c","cpp","h","m","cs","java","php","rb","pl","py","sh","coffee","toml","json","xml","html","css","sql","yaml"];
        let raw = if let Some(ref sid) = *split_pane_sheet_id {
            sheets_ref.borrow().iter().find(|s| s.id == *sid).map(|s| s.title.split('.').last().unwrap_or("txt").to_lowercase()).unwrap_or_else(|| "txt".to_string())
        } else {
            current_file_ext.clone()
        };
        if supported_exts.contains(&raw.as_str()) { raw } else { "txt".to_string() }
    };
    let preview_scroll = active_sheet_id.as_ref().and_then(|id| sheets_ref.borrow().iter().find(|s| s.id == *id).map(|s| s.preview_scroll_top)).unwrap_or(0.0);

    let inline_preview_content = if *is_preview_visible {
        let aid = (*active_sheet_id).clone();
        if let Some(id) = aid {
            get_editor_content().as_string().unwrap_or_else(|| {
                sheets.iter().find(|s| s.id == id).map(|s| s.content.clone()).unwrap_or_default()
            })
        } else { "".to_string() }
    } else { "".to_string() };

    // 右ペインに表示するコンテンツ
    // 表示中は最新コンテンツを取得してキャッシュし、フェードアウト中はキャッシュを使用
    let showing_now = is_split_view || is_terminal_split;
    let split_right_content = if showing_now {
        // terminal/non-terminal 共に split_pane_content を使用
        let content = split_pane_content.clone();
        *split_pane_cached_content.borrow_mut() = content.clone();
        content
    } else {
        // フェードアウト中: キャッシュされたコンテンツを使用（DOM更新なし）
        split_pane_cached_content.borrow().clone()
    };

    let help_html: Html = if *is_help_visible {
        let ih = is_help_visible.clone();
        let atid_help = active_terminal_id.clone();
        let on_install: Option<Callback<()>> = if !crate::js_interop::is_tauri() {
            let is_conf = is_install_confirm_visible.clone();
            let is_man = is_install_manual_visible.clone();
            let ih_for_install = ih.clone();
            Some(Callback::from(move |_: ()| { ih_for_install.set(false); if crate::js_interop::can_install_pwa() { is_conf.set(true); } else { is_man.set(true); } }))
        } else { None };
        html! {
            <div class="pointer-events-auto">
                <ShortcutHelp
                    on_close={Callback::from(move |_| {
                        ih.set(false);
                        if let Some(ref tid) = *atid_help {
                            crate::js_interop::terminal_focus(tid);
                        } else {
                            focus_editor();
                        }
                    })}
                    on_install={on_install}
                    is_guest_mode={*is_guest_mode}
                />
            </div>
        }
    } else { html! {} };

    let char_code_html: Html = if *is_char_code_visible {
        let icc = is_char_code_visible.clone();
        let ch = (*char_code_char).clone();
        html! {
            <div class="pointer-events-auto">
                <CharCodeDialog
                    char_str={ch}
                    on_close={Callback::from(move |_| { icc.set(false); focus_editor(); })}
                />
            </div>
        }
    } else { html! {} };

    let sheet_info_html: Html = if *is_sheet_info_visible {
        let isiv = is_sheet_info_visible.clone();
        let (info_title, info_char_count, info_created_at, info_updated_at, info_needs_bom, info_category_name) = {
            let rs = sheets_ref.borrow();
            let info_sheet_id = (*split_pane_sheet_id).clone().or_else(|| (*active_sheet_id).clone());
            if let Some(aid) = info_sheet_id.as_ref() {
                if let Some(sheet) = rs.iter().find(|s| s.id == *aid) {
                    let cat_name = if sheet.category == "__LOCAL__" {
                        i18n::t("local_file", lang)
                    } else if sheet.category.is_empty() {
                        i18n::t("OTHERS", lang)
                    } else {
                        categories.iter().find(|c| c.id == sheet.category)
                            .map(|c| if c.name == "OTHERS" { i18n::t("OTHERS", lang) } else { c.name.clone() })
                            .unwrap_or_else(|| i18n::t("OTHERS", lang))
                    };
                    let updated = sheet.temp_timestamp.or(sheet.last_sync_timestamp).filter(|&t| t > 0);
                    (sheet.title.clone(), sheet.content.chars().count(), sheet.created_at, updated, sheet.needs_bom, cat_name)
                } else {
                    ("".to_string(), 0, None, None, false, "".to_string())
                }
            } else {
                ("".to_string(), 0, None, None, true, "".to_string())
            }
        };
        let on_toggle_bom = {
            let rs = sheets_ref.clone();
            let ss = sheets.clone();
            let aid = active_sheet_id.clone();
            let spid = split_pane_sheet_id.clone();
            Callback::from(move |new_bom: bool| {
                let target_id = (*spid).clone().or_else(|| (*aid).clone());
                if let Some(tid) = target_id {
                    let mut us = (*rs.borrow()).clone();
                    let mut updated: Option<Sheet> = None;
                    for s in us.iter_mut() {
                        if s.id == tid { s.needs_bom = new_bom; updated = Some(s.clone()); }
                    }
                    *rs.borrow_mut() = us.clone();
                    ss.set(us.clone());
                    if let Some(s) = updated {
                        spawn_local(async move {
                            let js = s.to_js();
                            let ser = serde_wasm_bindgen::Serializer::json_compatible();
                            if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; }
                        });
                    }
                }
            })
        };
        html! {
            <div class="pointer-events-auto">
                <SheetInfoDialog
                    title={info_title}
                    char_count={info_char_count}
                    created_at={info_created_at}
                    updated_at={info_updated_at}
                    needs_bom={info_needs_bom}
                    on_toggle_bom={on_toggle_bom}
                    category_name={info_category_name}
                    on_close={Callback::from(move |_| { isiv.set(false); focus_editor(); })}
                />
            </div>
        }
    } else { html! {} };

    html! {
        <div id="app-root" class="relative h-screen w-screen overflow-hidden bg-gray-950" key="app-root">
            <main key="main-editor-surface" class={classes!("absolute", "inset-0", "flex", "flex-col", "text-white", "transition-opacity", "duration-300", if !*is_authenticated && *network_connected { "opacity-0" } else { "opacity-100" } )}>
                                <ButtonBar 
                                    key="top-button-bar"
                                    on_new_sheet={on_new_sheet_cb.clone()} 
                                    on_open={on_open_dialog} 
                                    on_import={on_import_cb} 
                                    on_change_font_size={on_change_font_size.clone()} 
                                    on_change_category={on_change_category_cb} 
                                    on_preview={on_preview_cb} on_help={on_help_cb} on_logout={on_logout} current_category={current_cat.clone()} categories={(*categories).clone()} is_new_sheet={is_current_new_sheet} is_dropdown_open={*is_category_dropdown_open} on_toggle_dropdown={let id = is_category_dropdown_open.clone(); Callback::from(move |v| id.set(v))} vim_mode={*vim_mode} on_open_settings={let sv = is_settings_visible.clone(); Callback::from(move |_| sv.set(true))} file_extension={current_file_ext.clone()} on_change_extension={on_change_extension_cb.clone()} sheet_count={tab_infos.len()} on_open_sheet_list={let sl = is_sheet_list_visible.clone(); Callback::from(move |_| sl.set(true))} is_guest_mode={*is_guest_mode} on_sheet_info={Some(on_sheet_info_cb)} is_terminal_active={(*active_terminal_id).is_some()} on_terminal_split={if crate::js_interop::is_tauri() { Some(on_terminal_split_cb) } else { None }} project_choices={crate::workspace::project_choices(&project_store)} active_project_id={workspace.active().to_string()} on_select_project={if *is_guest_mode || (*leaf_data_folder_id).is_none() { None } else { Some(on_open_project_cb.clone()) }} is_sticky_board_visible={*is_sticky_board_visible} on_toggle_sticky_board={{
                                        // 付箋エリアの表示／非表示（Alt+Shift+K と同じ。docs/STICKY_NOTES_SPEC.md §3.11）
                                        let board = is_sticky_board_visible.clone();
                                        Some(Callback::from(move |_: ()| {
                                            let visible = !*board;
                                            set_account_storage(STICKY_BOARD_KEY, crate::components::sticky_notes::sticky_board_storage_value(visible));
                                            board.set(visible);
                                        }))
                                    }} />
                <TabBar
                    sheets={normal_tabs.clone()}
                    terminals={terminal_tabs.clone()}
                    open_projects={open_project_infos.clone()}
                    active_project_id={workspace.active().to_string()}
                    on_switch_project={on_switch_project_cb.clone()}
                    on_close_project={on_close_project_cb.clone()}
                    close_menu_trigger={*tab_menu_close_trigger}
                    on_menu_open_change={let h = is_tab_menu_open.clone(); Callback::from(move |v: bool| h.set(v))}
                    on_new_terminal={if crate::js_interop::is_tauri() { Some({ let cb = on_new_terminal_cb.clone(); Callback::from(move |_| cb.emit(())) }) } else { None }}
                    active_sheet_id={if (*active_terminal_id).is_some() { (*active_terminal_id).clone() } else { (*active_sheet_id).clone() }}
                    on_select_tab={on_tab_select_cb.clone()}
                    on_close_tab={on_tab_close_cb.clone()}
                    on_reorder={on_tab_reorder_cb}
                    on_drag_end={on_tab_drag_end_cb}
                    on_new_tab={Some({ let cb = on_new_sheet_cb.clone(); Callback::from(move |_| cb.emit(())) })}
                />
                // 分割プレビューモード
                {html! {
                    // コンテンツエリア（エディタ・プレビュー・ターミナル）と、右端の付箋専用の列を横に並べる
                    <div class="flex-1 flex min-h-0 overflow-hidden bg-gray-900">
                        <div class={classes!("flex-1", "min-w-0", "flex", "overflow-hidden", "bg-gray-900", "transition-opacity", "duration-300", if is_content_closing { "opacity-0" } else { "opacity-100" })}
                             onmousemove={on_container_mousemove.clone()}
                             onmouseup={on_container_mouseup.clone()}>

                            // 左ペイン: エディタ（常に表示）
                            <div class="relative overflow-hidden" style={left_width_style.clone()}>
                                // エディタ本体
                                <div id="editor" key="ace-editor-fixed-node" class="absolute inset-0 z-10 bg-transparent" style="width: 100%; height: 100%;"></div>

                                // オーバーレイプレビュー（非分割モード時のみ）
                                if !is_split_view && *is_preview_visible {
                                    <div class={classes!("absolute", "inset-0", "z-20", "transition-opacity", "duration-300",
                                                         if *preview_overlay_opacity { "opacity-100" } else { "opacity-0" })}>
                                        <InlinePreview content={inline_preview_content.clone()} file_ext={current_file_ext.clone()} font_size={*preview_font_size} initial_scroll_top={preview_scroll} is_split=false />
                                        // プレビュー内検索バー（Alt+F）
                                        if *is_preview_search_visible {
                                            <SearchBar
                                                target={SearchTarget::Preview}
                                                on_close={let ips = is_preview_search_visible.clone(); Callback::from(move |_| { ips.set(false); })}
                                                match_case={*search_match_case}
                                                on_toggle_match_case={let mc = search_match_case.clone(); Callback::from(move |v: bool| {
                                                    mc.set(v);
                                                    set_account_storage(SEARCH_CASE_KEY, if v { "1" } else { "0" });
                                                })}
                                            />
                                        }
                                    </div>
                                }

                                // ターミナル（Tauri版のみ）
                                if crate::js_interop::is_tauri() {
                                    <div id="terminal-area" key="terminal-area-fixed" class={classes!("absolute", "inset-0", "z-30", "bg-[#1d2021]", "transition-opacity", "duration-300", if (*active_terminal_id).is_none() { "hidden" } else { "" }, if is_terminal_closing { "opacity-0" } else { "opacity-100" })}></div>
                                }

                                // エディタ内検索バー（Alt+F・メインエディタ）
                                if *is_editor_search_visible && *editor_search_pane == "main" {
                                    <SearchBar
                                        target={SearchTarget::Editor}
                                        on_close={let ies = is_editor_search_visible.clone(); Callback::from(move |_| { ies.set(false); })}
                                        match_case={*search_match_case}
                                        on_toggle_match_case={let mc = search_match_case.clone(); Callback::from(move |v: bool| {
                                            mc.set(v);
                                            set_account_storage(SEARCH_CASE_KEY, if v { "1" } else { "0" });
                                        })}
                                    />
                                }

                                // フォールバック表示
                                <div class="absolute inset-0 flex flex-col items-center justify-center text-gray-600 bg-gray-900 z-0">
                                    <svg xmlns="http://www.w3.org/2000/svg" class="h-16 w-12 mb-4 opacity-20" fill="none" viewBox="0 0 24 24" stroke="currentColor">
                                        <path stroke-linecap="round" stroke-linejoin="round" stroke-width="1" d="M12 9v2m0 4h.01m-6.938 4h13.856c1.54 0 2.502-1.667 1.732-3L13.732 4c-.77-1.333-2.694-1.333-3.464 0L3.34 16c-.77 1.333.192 3 1.732 3z" />
                                    </svg>
                                    <p class="text-sm font-bold uppercase tracking-widest opacity-40">{ "Editor not loaded (Offline)" }</p>
                                    <p class="text-[10px] mt-2 opacity-30">{ "Please reconnect to the internet to initialize the editor." }</p>
                                </div>
                            </div>

                            // 分割バーと右ペイン（通常スプリット or ターミナルスプリット、フェードイン/アウト付き）
                            if *split_pane_mounted {
                                // 分割バー
                                <div class="w-1 flex-shrink-0 cursor-col-resize bg-[#504945] hover:bg-[#689d6a] transition-colors z-40 select-none"
                                     onmousedown={on_splitter_mousedown.clone()} />
                                // 右ペイン: opacity トランジションでフェードイン/アウト
                                <div class={classes!("flex-1", "overflow-hidden", "relative", "transition-opacity", "duration-300",
                                                     if *split_pane_opacity { "opacity-100" } else { "opacity-0" })}>
                                    <div class={classes!("w-full", "h-full", "transition-opacity", "duration-300",
                                                         if *split_content_opacity { "opacity-100" } else { "opacity-0" })}>
                                        if *terminal_split_edit_mode && (is_terminal_split || is_split_view) {
                                            <div id="split-edit-editor" class="w-full h-full" />
                                        } else {
                                            <InlinePreview content={split_right_content.clone()} file_ext={split_pane_ext.clone()} font_size={*font_size} initial_scroll_top={preview_scroll} is_split=true />
                                        }
                                    </div>
                                    // エディタ内検索バー（Alt+F・スプリットエディタ）
                                    if *is_editor_search_visible && *editor_search_pane == "split" {
                                        <SearchBar
                                            target={SearchTarget::Editor}
                                            on_close={let ies = is_editor_search_visible.clone(); Callback::from(move |_| { ies.set(false); })}
                                            match_case={*search_match_case}
                                            on_toggle_match_case={let mc = search_match_case.clone(); Callback::from(move |v: bool| {
                                                mc.set(v);
                                                set_account_storage(SEARCH_CASE_KEY, if v { "1" } else { "0" });
                                            })}
                                        />
                                    }
                                </div>
                            }
                        </div>
                                // コンテンツエリアの右端の付箋専用の列（現在のプロジェクトの分）。
                        // メモが無い時も枠は出す。Alt+Shift+K で隠した時は左端の 8px だけになる
                        {html! {
                            <StickyNoteBoard
                                notes={sticky_notes.clone()}
                                visible={*is_sticky_board_visible}
                                hold_open={(*editing_sticky_note).is_some() || (*coloring_sticky_note).is_some()}
                                mobile={*is_mobile_layout}
                                on_color={{
                                    let ws = workspace.clone();
                                    let coloring = coloring_sticky_note.clone();
                                    Callback::from(move |note_id: String| {
                                        coloring.set(Some((ws.active().to_string(), note_id, None)));
                                    })
                                }}
                                on_color_menu={{
                                    let ws = workspace.clone();
                                    let coloring = coloring_sticky_note.clone();
                                    Callback::from(move |(note_id, x, y): (String, f64, f64)| {
                                        coloring.set(Some((ws.active().to_string(), note_id, Some((x, y)))));
                                    })
                                }}
                                on_delete={{
                                    let ps = project_store.clone();
                                    let ws = workspace.clone();
                                    let folder = (*leaf_data_folder_id).clone();
                                    let deleted = deleted_sticky_note.clone();
                                    Callback::from(move |note_id: String| {
                                        let mut store = (*ps).clone();
                                        let project_id = ws.active().to_string();
                                        if let Some((index, note)) = store.remove_sticky_note(&project_id, &note_id) {
                                            match folder.clone() {
                                                Some(app_folder) => persist_project_store(&ps, store, app_folder),
                                                None => ps.set(store),
                                            }
                                            deleted.set(Some((project_id, index, note)));
                                        }
                                    })
                                }}
                                on_new={{
                                    let composer = is_sticky_composer_visible.clone();
                                    let editing = editing_sticky_note.clone();
                                    Callback::from(move |_| {
                                        if (*editing).is_none() {
                                            composer.set(true);
                                        }
                                    })
                                }}
                                on_open={{
                                    let editing = editing_sticky_note.clone();
                                    Callback::from(move |opened: (crate::project::StickyNote, NoteRect)| editing.set(Some(opened)))
                                }}
                                on_move={{
                                    let ps = project_store.clone();
                                    let ws = workspace.clone();
                                    let folder = (*leaf_data_folder_id).clone();
                                    Callback::from(move |(note_id, to): (String, usize)| {
                                        let mut store = (*ps).clone();
                                        if store.move_sticky_note(ws.active(), &note_id, to) == Some(true) {
                                            match folder.clone() {
                                                Some(app_folder) => persist_project_store(&ps, store, app_folder),
                                                None => ps.set(store),
                                            }
                                        }
                                    })
                                }}
                            />
                        }}
                    </div>
                    }
                }
                                <StatusBar 
                                    key="bottom-status-bar" 
                                    network_status={*network_connected} 
                                    is_saving={(*saving_sheet_id).as_ref() == active_sheet_id.as_ref() && active_sheet_id.is_some()}
                                    on_open_settings={let sv = is_settings_visible.clone(); Callback::from(move |_| sv.set(true))}
                                    on_toggle_terminal={if crate::js_interop::is_tauri() { Some({
                                        let cb = on_new_terminal_cb.clone();
                                        Callback::from(move |_| cb.emit(()))
                                    }) } else { None }}
                                    is_terminal_open={(*active_terminal_id).is_some()}
                                    is_terminal_active={(*active_terminal_id).is_some()}
                                    category_name={current_cat_name}
                                    file_name={current_file_name}
                                />
            </main>
            <div id="overlays-layer" class="pointer-events-none fixed inset-0 z-[100]">
                if *auth_error_visible {
                    <div class="pointer-events-auto fixed inset-0 flex items-center justify-center bg-gray-900/95 p-4 z-[200]">
                        <div class="bg-gray-800 rounded-lg shadow-2xl p-8 max-w-md w-full border border-white/10">
                            <h2 class="text-xl font-bold text-white mb-4">{ i18n::t("auth_error_title", lang) }</h2>
                            <p class="text-gray-300 text-sm mb-6 leading-relaxed">{ i18n::t("auth_error_message", lang) }</p>
                            <div class="flex flex-col sm:flex-row items-center justify-end gap-3">
                                <button onclick={on_auth_relogin.clone()} class="bg-gray-700 hover:bg-gray-600 text-gray-200 font-bold py-2 px-6 rounded-md transition-colors w-full sm:w-auto">
                                    { i18n::t("relogin", lang) }
                                </button>
                                <button onclick={on_auth_retry.clone()} class="bg-emerald-600 hover:bg-emerald-700 text-white font-bold py-2 px-6 rounded-md transition-colors w-full sm:w-auto">
                                    { i18n::t("retry", lang) }
                                </button>
                            </div>
                        </div>
                    </div>
                }
                if !*is_authenticated && *network_connected && !crate::auth_interop::is_signed_in() {
                    <div class="pointer-events-auto fixed inset-0 flex items-center justify-center bg-gray-900 overflow-y-auto p-4">
                        <div class="text-center max-w-2xl">
                            <img src="assets/image/icon.svg" class="mx-auto mb-8 shadow-2xl" style="width: 15vmin; height: 15vmin;" alt="Leaf Icon" />
                            <h1 class="text-4xl font-extrabold text-white mb-6 tracking-tight">{ i18n::t("welcome_headline", lang) }</h1>
                            <div class="mb-10 text-gray-300 text-sm leading-relaxed whitespace-pre-wrap opacity-80 bg-gray-800/30 p-6 rounded-lg border border-white/5 shadow-inner text-left">{ Html::from_html_unchecked(i18n::t("app_policy_description", lang).into()) }</div>
                                                                                                                <div class="flex flex-col sm:flex-row items-center justify-center gap-3">
                                                                                                                    <button onclick={on_login} class="bg-emerald-600 hover:bg-emerald-700 text-white font-bold py-3 px-8 rounded-md transition-colors shadow-lg text-lg">
                                                                                                                        { i18n::t("signin_with_google", lang) }
                                                                                                                    </button>
                                                                                                                    <button onclick={on_guest_login_cb} class="bg-gray-700 hover:bg-gray-600 text-gray-200 font-bold py-3 px-8 rounded-md transition-colors shadow-lg text-lg">
                                                                                                                        { i18n::t("use_without_login", lang) }
                                                                                                                    </button>
                                                                                                                </div>
                                                                                                                <div class="mt-6 flex flex-row items-center justify-center space-x-4">
                                                                                                                    <a href={if lang == Language::Ja { "/about_ja" } else { "/about" }} target="_blank" class="text-gray-500 hover:text-emerald-400 text-xs underline transition-colors">
                                                                                                                        { i18n::t("about", lang) }
                                                                                                                    </a>
                                                                                                                    <a href="/guide" target="_blank" class="text-gray-500 hover:text-emerald-400 text-xs underline transition-colors">
                                                                                                                        { i18n::t("tutorial", lang) }
                                                                                                                    </a>
                                                                                                                    <a href="/terms" target="_blank" class="text-gray-500 hover:text-emerald-400 text-xs underline transition-colors">
                                                                                                                        { "Terms / 利用規約" }
                                                                                                                    </a>
                                                                                                                    <a href="/privacy" target="_blank" class="text-gray-500 hover:text-emerald-400 text-xs underline transition-colors">
                                                                                                                        { "Privacy / ポリシー" }
                                                                                                                    </a>
                                                                                                                    <a href="/licenses" target="_blank" class="text-gray-500 hover:text-emerald-400 text-xs underline transition-colors">
                                                                                                                        { i18n::t("oss_licenses", lang) }
                                                                                                                    </a>
                                                                                                                </div>
                                                                                                                                                                                                                                                                                                                                                                                                        <div class="mt-4 text-gray-500 text-[10px]">{ i18n::t("login_required", lang) }</div>
                                                    </div>
                                                </div>
                }
                if *is_file_open_dialog_visible && *is_authenticated {
                    if let Some(ldid) = (*leaf_data_folder_id).clone() {
                        <div class="pointer-events-auto">
                            <FileOpenDialog 
                                on_close={let iv = is_file_open_dialog_visible.clone(); let sp = is_suppressing_changes.clone(); let aid = active_id_ref.clone(); let rs = sheets_ref.clone(); let s_state = sheets.clone(); let atref_fo = active_terminal_ref.clone(); move |_| { iv.set(false); sp.set(false); if let Some(ref tid) = *atref_fo.borrow() { crate::js_interop::terminal_focus(tid); } else { focus_editor(); } let aid_val = (*aid.borrow()).clone(); let rs_c = rs.clone(); let s_state_c = s_state.clone(); if let Some(id) = aid_val { let sheets_list = (*rs_c.borrow()).clone(); if let Some(sheet) = sheets_list.iter().find(|s| s.id == id) { if !sheet.category.is_empty() && sheet.category != "__LOCAL__" { if let Some(did) = sheet.drive_id.clone() { let sheet_id = id.clone(); spawn_local(async move { if let Err(_) = crate::drive_interop::get_file_metadata(&did).await { let mut us = (*rs_c.borrow()).clone(); if let Some(s) = us.iter_mut().find(|x| x.id == sheet_id) { s.drive_id = None; s.category = "OTHERS".to_string(); s.is_modified = true; set_gutter_status("unsaved"); let js = s.to_js(); let ser = serde_wasm_bindgen::Serializer::json_compatible(); if let Ok(v) = js.serialize(&ser) { let _ = save_sheet(v).await; } } *rs_c.borrow_mut() = us.clone(); s_state_c.set(us); } }); } } } } } } 
                                on_select={on_file_sel_cb} leaf_data_id={ldid} categories={(*categories).clone()} on_refresh={on_refresh_cats_cb} on_delete_category={on_delete_category_cb} on_rename_category={on_rename_category_cb} on_delete_file={on_delete_file_cb} on_move_file={on_move_file_cb} on_rename_file={on_rename_file_cb} on_start_processing={let lmk = loading_message_key.clone(); move |_| { lmk.set("synchronizing"); }} on_preview_toggle={let ifds = is_file_dialog_sub_active.clone(); Callback::from(move |v| ifds.set(v))} 
                                on_sub_active_change={let ifds = is_file_dialog_sub_active.clone(); Callback::from(move |v| ifds.set(v))}
                                is_sub_dialog_open={is_sub_overlay_active} is_creating_category={*is_creating_category} on_create_category_toggle={let ic = is_creating_category.clone(); Callback::from(move |v| ic.set(v))} 
                                refresh_files_trigger={*file_refresh_trigger} is_loading={*is_file_list_loading} on_loading_change={let l = is_file_list_loading.clone(); Callback::from(move |v| l.set(v))} 
                                on_network_status_change={let nc = network_connected.clone(); Callback::from(move |v| nc.set(v))}
                                font_size={*preview_font_size} on_change_font_size={on_change_preview_font_size.clone()}
                                is_processing={*is_processing_dialog}
                                close_trigger={*file_close_trigger}
                                active_category_id={current_cat.clone()}
                                active_drive_id={active_sheet_id.as_ref().and_then(|id| sheets.iter().find(|s| s.id == *id).and_then(|s| s.drive_id.clone()))}
                                project_store={(*project_store).clone()}
                                on_toggle_project={{
                                    let ps = project_store.clone();
                                    let folder = (*leaf_data_folder_id).clone();
                                    folder.map(|app_folder| {
                                        Callback::from(move |(pid, guid, content, name): (String, String, String, String)| {
                                            let mut store = (*ps).clone();
                                            let now = js_sys::Date::now() as u64;
                                            match store.toggle_sheet(&pid, &guid, now) {
                                                // 追加時のみ一覧表示用のプレビューを控える
                                                Some(true) => {
                                                    store.set_sheet_preview(&guid, &content);
                                                    store.set_sheet_extension(&guid, &name);
                                                }
                                                Some(false) => {}
                                                None => return,
                                            }
                                            persist_project_store(&ps, store, app_folder.clone());
                                        })
                                    })
                                }}
                            />
                        </div>
                    }
                }
                { help_html }
                { char_code_html }
                { sheet_info_html }
                if *is_install_confirm_visible { <div class="pointer-events-auto"><ConfirmDialog title={i18n::t("install_title", lang)} message={i18n::t("install_confirm", lang)} on_confirm={let ic = is_install_confirm_visible.clone(); move |_| { ic.set(false); spawn_local(async move { crate::js_interop::trigger_pwa_install().await; }); }} on_cancel={let ic = is_install_confirm_visible.clone(); move |_| ic.set(false)} /></div> }
                if *is_install_manual_visible { <div class="pointer-events-auto"><ConfirmDialog title={i18n::t("install_manual_title", lang)} message={i18n::t("install_manual_message", lang)} ok_label={i18n::t("ok", lang)} on_confirm={let im = is_install_manual_visible.clone(); move |_| im.set(false)} on_cancel={let im = is_install_manual_visible.clone(); move |_| im.set(false)} /></div> }
                if let Some(del_diag) = if let Some(_) = *pending_delete_category { let title = i18n::t("delete", lang); let message = i18n::t("confirm_delete_category", lang); let pending = pending_delete_category.clone(); let on_cfm = on_delete_category_cfm.clone(); Some(html! { <ConfirmDialog title={title} message={message} on_confirm={move |_| { on_cfm.emit(1); }} on_cancel={move |_| { pending.set(None); }} /> }) } else { None } { <div class="pointer-events-auto">{ del_diag }</div> }
                if let Some((sid, title, content)) = (*pending_local_reload).clone() {
                    <div class="pointer-events-auto">
                        <CustomDialog
                            title={i18n::t("reload_local_title", lang)}
                            message={i18n::t("reload_local_message", lang).replace("{}", &title)}
                            options={vec![
                                DialogOption { id: 0, label: i18n::t("opt_reload_from_file", lang) },
                                DialogOption { id: 1, label: i18n::t("cancel", lang) },
                            ]}
                            on_confirm={{
                                let plr = pending_local_reload.clone();
                                let rs = sheets_ref.clone();
                                let ss = sheets.clone();
                                Callback::from(move |opt: usize| {
                                    plr.set(None);
                                    if opt == 0 {
                                        apply_reloaded_local(&rs, &ss, &sid, content.clone());
                                    }
                                })
                            }}
                            on_cancel={Some({ let plr = pending_local_reload.clone(); Callback::from(move |_: ()| plr.set(None)) })}
                        />
                    </div>
                }
                if let Some((title, message)) = (*notice_dialog).clone() {
                    <div class="pointer-events-auto">
                        <CustomDialog
                            title={title}
                            message={message}
                            options={vec![DialogOption { id: 0, label: i18n::t("ok", lang) }]}
                            on_confirm={let nd = notice_dialog.clone(); Callback::from(move |_: usize| nd.set(None))}
                        />
                    </div>
                }
                if let Some(conf_diag) = if !conflict_queue.is_empty() { let conflict = conflict_queue.first().unwrap(); let title = if conflict.is_missing_on_drive { i18n::t("file_not_found", lang) } else { i18n::t("conflict_detected", lang) }; let message = if conflict.is_missing_on_drive { i18n::t("missing_file_message", lang).replace("{}", &conflict.title) } else { i18n::t("conflict_message", lang).replace("{}", &conflict.title) }; let options = if conflict.is_missing_on_drive { vec![DialogOption { id: 1, label: i18n::t("opt_reupload", lang) }, DialogOption { id: 3, label: i18n::t("opt_delete_local", lang) }] } else { vec![DialogOption { id: 0, label: i18n::t("opt_load_drive", lang) }, DialogOption { id: 1, label: i18n::t("opt_overwrite_drive", lang) }, DialogOption { id: 2, label: i18n::t("opt_save_new", lang) }] }; let on_cfm = on_conf_cfm.clone(); Some(html! { <CustomDialog title={title} message={message} options={options} on_confirm={on_cfm} /> }) } else { None } { <div class="pointer-events-auto">{ conf_diag }</div> }
                if let Some(fb_alert) = if let Some(_) = fallback_queue.first() { let on_cfm = on_fallback_cfm.clone(); Some(html! { <CustomDialog title={i18n::t("category_not_found_title", lang)} message={i18n::t("category_not_found_fallback", lang)} options={vec![DialogOption { id: 0, label: i18n::t("ok", lang) }]} on_confirm={on_cfm} on_cancel={let fq = fallback_queue.clone(); Some(Callback::from(move |_| { fq.set(Vec::new()); }))} /> }) } else { None } { <div class="pointer-events-auto">{ fb_alert }</div> }
                if let Some(nc_diag) = if !name_conflict_queue.is_empty() { let conflict = name_conflict_queue.first().unwrap(); let title = i18n::t("filename_conflict", lang); let message = i18n::t("filename_conflict_message", lang).replace("{}", &conflict.filename); let on_cfm = on_name_conflict_cfm.clone(); let ncq = name_conflict_queue.clone(); let labels = vec![i18n::t("opt_nc_overwrite", lang), i18n::t("opt_nc_new_guid", lang), i18n::t("opt_nc_rename", lang)]; Some(html! { <NameConflictDialog title={title} message={message} current_name={conflict.filename.clone()} labels={labels} on_confirm={on_cfm} on_cancel={move |_| { ncq.set(Vec::new()); }} /> }) } else { None } { <div class="pointer-events-auto">{ nc_diag }</div> }
                <LoadingOverlay is_visible={*is_import_lock} message={i18n::t("synchronizing", lang)} is_fading_out={*is_import_fading_out} z_index="z-[90]" />
                if *is_loading { <div class={classes!("fixed", "inset-0", "z-[200]", "flex", "items-center", "justify-center", "bg-gray-900", "transition-opacity", "duration-300", "pointer-events-auto", if *is_fading_out { "opacity-0" } else { "opacity-100" } )}><div class="flex flex-col items-center">if *is_initial_load { <img src="assets/image/icon.svg" class="mb-8 shadow-2xl animate-in fade-in zoom-in duration-500" style="width: 20vmin; height: 20vmin;" alt="Leaf Icon" /> }<div class="w-12 h-12 border-4 border-emerald-500 border-t-transparent rounded-full animate-spin"></div>if *is_authenticated { <p class="mt-4 text-white font-bold text-lg animate-pulse">{ i18n::t(*loading_message_key, lang) }</p> }</div></div> }
                if let Some(path) = (*local_file_missing).clone() {
                    <div class="pointer-events-auto">
                        <ConfirmDialog
                            title={i18n::t("local_file_not_found", lang)}
                            message={path}
                            ok_label={i18n::t("ok", lang)}
                            on_confirm={let m = local_file_missing.clone(); move |_| { m.set(None); focus_editor(); }}
                            on_cancel={let m = local_file_missing.clone(); move |_| { m.set(None); focus_editor(); }}
                        />
                    </div>
                }
                if *is_logout_confirm_visible { <div class="pointer-events-auto"><ConfirmDialog title={i18n::t("logout", lang)} message={i18n::t("confirm_logout", lang)} on_confirm={let ic = is_logout_confirm_visible.clone(); let il = is_loading.clone(); let lmk = loading_message_key.clone(); let ifo = is_fading_out.clone(); move |_| { ic.set(false); lmk.set("logging_out"); il.set(true); ifo.set(false); if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) { let _ = storage.remove_item(GUEST_MODE_KEY); } spawn_local(async move { crate::auth_interop::sign_out().await; Timeout::new(800, move || { web_sys::window().unwrap().location().set_href("/login").unwrap(); }).forget(); }); } } on_cancel={let ic = is_logout_confirm_visible.clone(); move |_| ic.set(false)} /></div> }
                if (*pending_close_tab).is_some() { <div class="pointer-events-auto"><ConfirmDialog title={i18n::t("close_tab", lang)} message={i18n::t("confirm_close_unsaved_tab", lang)} on_confirm={on_close_tab_confirm} on_cancel={let pc = pending_close_tab.clone(); move |_| pc.set(None)} /></div> }
                if (*pending_close_unsynced_tab).is_some() { <div class="pointer-events-auto"><ConfirmDialog title={i18n::t("close_tab", lang)} message={i18n::t("confirm_close_unsynced_tab", lang)} ok_label={i18n::t("close_anyway", lang)} cancel_label={i18n::t("cancel", lang)} on_confirm={on_close_unsynced_tab_confirm} on_cancel={let pc = pending_close_unsynced_tab.clone(); move |_| pc.set(None)} /></div> }
                if (*pending_save_close_tab).is_some() {
                    <div class="pointer-events-auto fixed inset-0 z-[250] flex items-center justify-center bg-black/60">
                        <div class="flex flex-col items-center">
                            <div class="w-10 h-10 border-4 border-red-500 border-t-transparent rounded-full animate-spin mb-4"></div>
                            <p class="text-red-400 font-bold text-2xl animate-pulse">{ i18n::t("saving_please_wait", lang) }</p>
                        </div>
                    </div>
                }
                if (*pending_empty_delete).is_some() {
                    <div class="pointer-events-auto"><EmptySheetDialog
                        lang={lang}
                        on_cancel={let ped = pending_empty_delete.clone(); Callback::from(move |_| ped.set(None))}
                        on_save={{
                            let ped = pending_empty_delete.clone();
                            let rs = sheets_ref.clone();
                            let s_state = sheets.clone();
                            Callback::from(move |_| {
                                if let Some(ref sheet_id) = (*ped).clone() {
                                    ped.set(None);
                                    // 空ファイルとして直接保存
                                    let mut cur_s = (*rs.borrow()).clone();
                                    if let Some(sheet) = cur_s.iter_mut().find(|s| s.id == *sheet_id) {
                                        sheet.content = "".to_string();
                                        sheet.is_modified = false;
                                        sheet.temp_content = Some("".to_string());
                                        sheet.temp_timestamp = Some(js_sys::Date::now() as u64);
                                        let js = sheet.to_js();
                                        let ser = serde_wasm_bindgen::Serializer::json_compatible();
                                        if let Ok(v) = js.serialize(&ser) {
                                            wasm_bindgen_futures::spawn_local(async move { let _ = save_sheet(v).await; });
                                        }
                                    }
                                    *rs.borrow_mut() = cur_s.clone();
                                    s_state.set(cur_s);
                                    set_gutter_status("none");
                                }
                            })
                        }}
                        on_delete={let ped = pending_empty_delete.clone(); let rs = sheets_ref.clone(); let s_state = sheets.clone(); let aid = active_sheet_id.clone(); let aid_ref = active_id_ref.clone(); let sp = is_suppressing_changes.clone(); let ncid = no_category_folder_id.clone(); let to = tab_order_ref.clone(); let atid = active_terminal_id.clone(); let atref = active_terminal_ref.clone(); let ws_sc = workspace.clone(); let ps_sc = project_store.clone(); let sp_map_sc = sheet_project_map.clone(); let tp_map_sc = tp_map_for_del.clone(); let tsh_del = TerminalSplitHandles { ts_state: terminal_split_enabled.clone(), ts_ref: terminal_split_ref.clone(), tse_state: terminal_split_edit_mode.clone(), tse_ref: terminal_split_edit_ref.clone(), sps_state: split_pane_sheet_id.clone(), sps_ref: split_pane_sheet_id_ref.clone(), skip_fade: skip_split_fade.clone(), map: terminal_split_map.clone() }; Callback::from(move |_| {
                            if let Some(sheet_id) = (*ped).clone() {
                                ped.set(None);
                                // Driveにファイルが存在する場合はDriveからも削除する
                                let drive_id = rs.borrow().iter().find(|s| s.id == sheet_id).and_then(|s| s.drive_id.clone());
                                if let Some(did) = drive_id {
                                    spawn_local(async move { let _ = delete_file(&did).await; });
                                }
                                let scoped_order = project_scoped_order(&to.borrow(), &rs.borrow(), ws_sc.active(), &sp_map_sc.borrow(), &tp_map_sc.borrow(), &ps_sc);
                                close_tab_direct(sheet_id, rs.clone(), s_state.clone(), aid.clone(), sp.clone(), ncid.clone(), Some(aid_ref.clone()), scoped_order, Some(atid.clone()), Some(atref.clone()), Some(tsh_del.clone()), Some((ws_sc.active().to_string(), sp_map_sc.clone())));
                            }
                        })}
                    /></div>
                }
                if *is_project_dialog_visible && *is_authenticated {
                    if let Some(app_folder) = (*leaf_data_folder_id).clone() {
                        <div class="pointer-events-auto">
                            <crate::components::project_dialog::ProjectDialog
                                store={(*project_store).clone()}
                                sheet_previews={project_sheet_previews.clone()}
                                open_project_ids={workspace.open_ids().to_vec()}
                                close_trigger={*project_dialog_close_trigger}
                                on_create={{
                                    let ps = project_store.clone(); let folder = app_folder.clone();
                                    Callback::from(move |(name, memo): (String, String)| {
                                        let mut store = (*ps).clone();
                                        if store.add(&name, &memo, &crate::js_interop::generate_uuid(), js_sys::Date::now() as u64).is_ok() {
                                            persist_project_store(&ps, store, folder.clone());
                                        }
                                    })
                                }}
                                on_update={{
                                    let ps = project_store.clone(); let folder = app_folder.clone();
                                    Callback::from(move |(id, name, memo): (String, String, String)| {
                                        let mut store = (*ps).clone();
                                        if store.update(&id, &name, &memo, js_sys::Date::now() as u64).is_ok() {
                                            persist_project_store(&ps, store, folder.clone());
                                        }
                                    })
                                }}
                                on_delete={{
                                    let ps = project_store.clone(); let folder = app_folder.clone();
                                    Callback::from(move |id: String| {
                                        let mut store = (*ps).clone();
                                        if store.remove(&id) {
                                            persist_project_store(&ps, store, folder.clone());
                                        }
                                    })
                                }}
                                on_remove_sheet={{
                                    let ps = project_store.clone(); let folder = app_folder.clone();
                                    let rs_rm = sheets_ref.clone();
                                    let sp_map_rm = sheet_project_map.clone();
                                    let close_rm = on_tab_close_cb.clone();
                                    let apref_rm = active_project_ref.clone();
                                    Callback::from(move |(pid, guid): (String, String)| {
                                        let mut store = (*ps).clone();
                                        if store.remove_sheet(&pid, &guid, js_sys::Date::now() as u64) {
                                            persist_project_store(&ps, store.clone(), folder.clone());
                                            // 開いていたタブも閉じる（docs/CLOSE_TABS_ON_PROJECT_REMOVE_SPEC.md）
                                            let sheets_now = (*rs_rm.borrow()).clone();
                                            let active = apref_rm.borrow().clone();
                                            close_tabs_removed_from_project(
                                                &store, &pid, &active, crate::tabs::RemoveTarget::Sheet(guid.clone()),
                                                &sheets_now, &sp_map_rm, &close_rm,
                                            );
                                        }
                                    })
                                }}
                                machine_id={machine_id()}
                                on_remove_local_file={{
                                    // 外したファイルが、そのプロジェクトのタブで開いていれば閉じる
                                    // （docs/CLOSE_TABS_ON_PROJECT_REMOVE_SPEC.md。閉じ方はタブの「×」と同じ）
                                    let local_op = queue_local_file_op.clone();
                                    let rs_rm = sheets_ref.clone();
                                    let sp_map_rm = sheet_project_map.clone();
                                    let close_rm = on_tab_close_cb.clone();
                                    let ps_rm = project_store.clone();
                                    let apref_rm = active_project_ref.clone();
                                    Callback::from(move |(project_id, path): (String, String)| {
                                        // 設定から外す（閉じる処理の「閉じた」より先に積む）
                                        local_op(LocalFileOp::Remove { project_id: project_id.clone(), path: path.clone() });
                                        let sheets_now = (*rs_rm.borrow()).clone();
                                        let active = apref_rm.borrow().clone();
                                        close_tabs_removed_from_project(
                                            &ps_rm, &project_id, &active, crate::tabs::RemoveTarget::LocalFile(path),
                                            &sheets_now, &sp_map_rm, &close_rm,
                                        );
                                    })
                                }}
                                on_open={on_open_project_cb.clone()}
                                on_close={{
                                    let pv = is_project_dialog_visible.clone();
                                    let atref_pd = active_terminal_ref.clone();
                                    Callback::from(move |_| {
                                        pv.set(false);
                                        if let Some(ref tid) = *atref_pd.borrow() {
                                            crate::js_interop::terminal_focus(tid);
                                        } else {
                                            focus_editor();
                                        }
                                    })
                                }}
                            />
                        </div>
                    }
                }
                // 付箋を左スワイプで削除した時の「削除しました。[戻す]」（画面最下段）
                if let Some((project_id, index, note)) = (*deleted_sticky_note).clone() {
                    // overlays-layer は pointer-events-none なので、ここで押せるようにする
                    <div data-leaf-sticky-keep-open="true" class="pointer-events-auto fixed left-1/2 -translate-x-1/2 bottom-10 z-[170] flex items-center gap-4 px-4 py-2 rounded-lg bg-[#3c3836] text-[#ebdbb2] text-sm shadow-2xl border border-[#504945]">
                        <span>{ i18n::t("sticky_note_deleted", Language::detect()) }</span>
                        <button
                            type="button"
                            class="font-bold text-emerald-400 hover:text-emerald-300 active:text-emerald-200"
                            onclick={{
                                let ps = project_store.clone();
                                let folder = (*leaf_data_folder_id).clone();
                                let deleted = deleted_sticky_note.clone();
                                Callback::from(move |_: MouseEvent| {
                                    let mut store = (*ps).clone();
                                    if store.restore_sticky_note(&project_id, index, note.clone()) {
                                        match folder.clone() {
                                            Some(app_folder) => persist_project_store(&ps, store, app_folder),
                                            None => ps.set(store),
                                        }
                                    }
                                    deleted.set(None);
                                })
                            }}
                        >
                            { i18n::t("sticky_note_undo", Language::detect()) }
                        </button>
                    </div>
                }
                // 付箋の色選択（パステルカラー 6 色）。右スワイプではダイアログ、右クリックではその位置のメニュー。
                // 外をタップ（クリック）したら何も変えずに閉じる
                if let Some((project_id, note_id, menu_at)) = (*coloring_sticky_note).clone() {
                    {{
                        use crate::components::sticky_notes::{context_menu_position, STICKY_COLORS};
                        let lang = Language::detect();
                        let current = project_store
                            .find(&project_id)
                            .and_then(|p| p.sticky_notes.iter().find(|n| n.id == note_id))
                            .map(|n| crate::components::sticky_notes::sticky_color_hex(n.color.as_deref()));
                        let close = {
                            let coloring = coloring_sticky_note.clone();
                            Callback::from(move |_: MouseEvent| coloring.set(None))
                        };
                        // メニューの外での右クリックも、ブラウザのメニューを出さずに閉じる
                        let close_on_contextmenu = {
                            let coloring = coloring_sticky_note.clone();
                            Callback::from(move |e: MouseEvent| {
                                e.prevent_default();
                                coloring.set(None);
                            })
                        };
                        let choose = |key: &'static str| {
                            let ps = project_store.clone();
                            let folder = (*leaf_data_folder_id).clone();
                            let coloring = coloring_sticky_note.clone();
                            let project_id = project_id.clone();
                            let note_id = note_id.clone();
                            // 既定の黄色は色を持たない（None）
                            let color = (key != STICKY_COLORS[0].0).then(|| key.to_string());
                            Callback::from(move |e: MouseEvent| {
                                e.stop_propagation();
                                let mut store = (*ps).clone();
                                let now = js_sys::Date::now() as u64;
                                if store.set_sticky_note_color(&project_id, &note_id, color.as_deref(), now) == Some(true) {
                                    match folder.clone() {
                                        Some(app_folder) => persist_project_store(&ps, store, app_folder),
                                        None => ps.set(store),
                                    }
                                }
                                coloring.set(None);
                            })
                        };
                        match menu_at {
                            // 右クリック: クリックした位置のコンテキストメニュー（はみ出す時は内側へ寄せる）
                            Some((x, y)) => {
                                const MENU_W: f64 = 176.0; // w-44
                                const MENU_ROW_H: f64 = 32.0; // h-8
                                const MENU_PAD_Y: f64 = 8.0; // py-1 の上下
                                let menu_h = MENU_ROW_H * STICKY_COLORS.len() as f64 + MENU_PAD_Y;
                                let (view_w, view_h) = web_sys::window()
                                    .map(|w| (
                                        w.inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(0.0),
                                        w.inner_height().ok().and_then(|v| v.as_f64()).unwrap_or(0.0),
                                    ))
                                    .unwrap_or((0.0, 0.0));
                                let (left, top) = context_menu_position(x, y, MENU_W, menu_h, view_w, view_h);
                                html! {
                                    <div data-leaf-sticky-keep-open="true"
                                         class="pointer-events-auto fixed inset-0 z-[180]"
                                         onclick={close}
                                         oncontextmenu={close_on_contextmenu}>
                                        <div role="menu" aria-label={i18n::t("sticky_note_color", lang)}
                                             class="fixed w-44 py-1 rounded-md bg-[#3c3836] border border-[#504945] shadow-2xl text-[#ebdbb2]"
                                             style={format!("left: {:.0}px; top: {:.0}px;", left, top)}
                                             onclick={Callback::from(|e: MouseEvent| e.stop_propagation())}
                                             oncontextmenu={Callback::from(|e: MouseEvent| { e.prevent_default(); e.stop_propagation(); })}>
                                            { for STICKY_COLORS.iter().map(|(key, hex)| {
                                                let label = i18n::t(&format!("sticky_color_{}", key), lang);
                                                let selected = current == Some(*hex);
                                                html! {
                                                    <button type="button" role="menuitemradio" aria-checked={selected.to_string()}
                                                        class="w-full h-8 px-3 flex items-center gap-2 text-sm text-left hover:bg-[#504945]"
                                                        onclick={choose(key)}>
                                                        <span class="w-4 h-4 shrink-0 border border-black" style={format!("background-color: {};", hex)}></span>
                                                        <span class="flex-1">{ label }</span>
                                                        <span class="w-4 shrink-0 text-center">{ if selected { "✓" } else { "" } }</span>
                                                    </button>
                                                }
                                            }) }
                                        </div>
                                    </div>
                                }
                            }
                            // 右スワイプ: 画面中央のダイアログ
                            None => html! {
                                <div data-leaf-sticky-keep-open="true"
                                     class="pointer-events-auto fixed inset-0 z-[180] flex items-center justify-center bg-black/40"
                                     onclick={close}>
                                    <div class="rounded-xl bg-[#3c3836] border border-[#504945] shadow-2xl px-5 py-4 text-[#ebdbb2]"
                                         onclick={Callback::from(|e: MouseEvent| e.stop_propagation())}>
                                        <div class="text-sm font-bold mb-3">{ i18n::t("sticky_note_color", lang) }</div>
                                        <div class="grid grid-cols-3 gap-3">
                                            { for STICKY_COLORS.iter().map(|(key, hex)| {
                                                let label = i18n::t(&format!("sticky_color_{}", key), lang);
                                                let selected = current == Some(*hex);
                                                html! {
                                                    <button type="button" title={label.clone()} aria-label={label}
                                                        class={classes!("w-12", "h-12", "rounded-md", "border", "border-black", "shadow",
                                                                        selected.then_some("ring-2 ring-white ring-offset-2 ring-offset-[#3c3836]"))}
                                                        style={format!("background-color: {};", hex)}
                                                        onclick={choose(key)}></button>
                                                }
                                            }) }
                                        </div>
                                    </div>
                                </div>
                            },
                        }
                    }}
                }
                // 付箋メモの作成（Alt+K）
                if *is_sticky_composer_visible {
                    <StickyNoteEditor
                        on_commit={{
                            let ps = project_store.clone();
                            let ws = workspace.clone();
                            let folder = (*leaf_data_folder_id).clone();
                            let visible = is_sticky_composer_visible.clone();
                            let board_visible = is_sticky_board_visible.clone();
                            let is_mobile = *is_mobile_layout;
                            Callback::from(move |text: String| {
                                let mut store = (*ps).clone();
                                let now = js_sys::Date::now() as u64;
                                if store.add_sticky_note(ws.active(), &generate_uuid(), &text, now) == Some(true) {
                                    match folder.clone() {
                                        Some(app_folder) => persist_project_store(&ps, store, app_folder),
                                        None => ps.set(store),
                                    }
                                    // 列を隠していても、貼り付けたメモが見えるように表示へ戻す
                                    // （スマートフォンモードは設定を使わないので変えない）
                                    if !*board_visible && !is_mobile {
                                        set_account_storage(STICKY_BOARD_KEY, crate::components::sticky_notes::sticky_board_storage_value(true));
                                        board_visible.set(true);
                                    }
                                }
                                visible.set(false);
                                focus_editor();
                            })
                        }}
                        on_cancel={{
                            let visible = is_sticky_composer_visible.clone();
                            Callback::from(move |_| {
                                visible.set(false);
                                focus_editor();
                            })
                        }}
                    />
                }
                // 貼り付けたメモの編集（作成時と同じ 10 行 × 40 文字の付箋を、クリックしたメモがその場から拡大する形で出す）
                if let Some((note, note_edges)) = (*editing_sticky_note).clone() {
                    <StickyNoteEditor
                        initial_text={note.text.clone()}
                        color={note.color.clone()}
                        save_on_close=true
                        anchor={Some(note_edges)}
                        on_commit={{
                            let ps = project_store.clone();
                            let ws = workspace.clone();
                            let folder = (*leaf_data_folder_id).clone();
                            let editing = editing_sticky_note.clone();
                            let note_id = note.id.clone();
                            Callback::from(move |text: String| {
                                let mut store = (*ps).clone();
                                let now = js_sys::Date::now() as u64;
                                match store.update_sticky_note(ws.active(), &note_id, &text, now) {
                                    Some(NoteUpdate::Updated) | Some(NoteUpdate::Deleted) => match folder.clone() {
                                        Some(app_folder) => persist_project_store(&ps, store, app_folder),
                                        None => ps.set(store),
                                    },
                                    Some(NoteUpdate::Unchanged) | None => {}
                                }
                                editing.set(None);
                                focus_editor();
                            })
                        }}
                        on_cancel={{
                            let editing = editing_sticky_note.clone();
                            Callback::from(move |_| {
                                editing.set(None);
                                focus_editor();
                            })
                        }}
                    />
                }
                if *is_project_switcher_visible {
                    <div class="pointer-events-auto">
                        <crate::components::project_sheet_switcher::ProjectSheetSwitcher
                            // 左上にターミナル、続けて現在のプロジェクトのシートを並べる
                            sheets={{
                                // ターミナル → オープン済み → 未オープン → 非所属（未保存の新規・ローカル）
                                let terminals: Vec<(String, String)> =
                                    terminal_tabs.iter().map(|t| (t.id.clone(), t.title.clone())).collect();
                                let project_guids: Vec<String> =
                                    active_project.as_ref().map(|p| p.sheets.clone()).unwrap_or_default();
                                let open: Vec<OpenSheetInput> = sheets
                                    .iter()
                                    // タブに出ているもの（プロジェクトのシート＋ローカルシート）
                                    .filter(|s| project_tab_ids.contains(&s.id))
                                    .map(|s| OpenSheetInput {
                                        id: s.id.clone(),
                                        guid: s.guid.clone(),
                                        title: s.title.clone(),
                                        content: s.content.clone(),
                                        tab_color: s.tab_color.clone(),
                                        is_local: is_local_sheet(s),
                                    })
                                    .collect();
                                let items = build_switcher_items(&terminals, &project_guids, &project_store.previews, &project_store.extensions, &open);
                                // このマシンで追加した、閉じているローカルファイルを下段の最後に並べる
                                // （docs/PROJECT_LOCAL_FILES_SPEC.md §4.3）
                                let local_paths: Vec<String> = machine_id()
                                    .map(|m| project_store.local_files_for(workspace.active(), &m))
                                    .unwrap_or_default();
                                let closed = crate::tabs::closed_local_paths(&local_paths, &local_tabs_of(&sheets));
                                crate::components::project_sheet_switcher::with_closed_local_files(items, &closed)
                            }}
                            active_sheet_id={(*active_sheet_id).clone()}
                            close_trigger={*project_switcher_close_trigger}
                            on_select={{
                                let sv = is_project_switcher_visible.clone();
                                let ots = on_tab_select_cb.clone();
                                let open_closed = on_open_project_sheet_cb.clone();
                                let atref_sel = active_terminal_ref.clone();
                                let rs_sel = sheets_ref.clone();
                                let s_sel = sheets.clone();
                                let sp_map_sel = sheet_project_map.clone();
                                let apref_sel = active_project_ref.clone();
                                let local_op_sel = queue_local_file_op.clone();
                                let missing_sel = local_file_missing.clone();
                                Callback::from(move |selection: SwitcherSelection| {
                                    sv.set(false);
                                    let id = match selection {
                                        // 未オープンの所属シート: Drive から読み込んで開く（フォーカスもそちらで行う）
                                        SwitcherSelection::Load { guid } => {
                                            open_closed.emit(guid);
                                            return;
                                        }
                                        SwitcherSelection::Tab(id) => id,
                                        // 閉じているローカルファイル: パスから読み込んで開く。無ければ知らせる
                                        // （docs/PROJECT_LOCAL_FILES_SPEC.md §4.3）
                                        SwitcherSelection::LoadLocal { path } => {
                                            let (rs, s_state, sp_map) = (rs_sel.clone(), s_sel.clone(), sp_map_sel.clone());
                                            let project_id = apref_sel.borrow().clone();
                                            let (local_op, missing, ots) = (local_op_sel.clone(), missing_sel.clone(), ots.clone());
                                            spawn_local(async move {
                                                match open_local_file_tab(&path, &project_id, &rs, &s_state, &sp_map).await {
                                                    Some(id) => {
                                                        local_op(LocalFileOp::Open { project_id, path });
                                                        ots.emit(id);
                                                    }
                                                    None => missing.set(Some(path)),
                                                }
                                            });
                                            return;
                                        }
                                    };
                                    // 表示状態の復元は既存のタブ切り替え処理に任せる
                                    ots.emit(id);
                                    // 選択したシート／ターミナルへ必ずフォーカスを移す。
                                    // 既にアクティブなものを選んだ場合、タブ切り替え処理は
                                    // 早期 return してフォーカス処理まで到達しないため、
                                    // ダイアログを閉じた後にフォーカスが浮いてしまう。
                                    // 対象は要求した id ではなく切り替え後の実際の状態から決める
                                    // （ターミナルにロックされたシートなど選択が無効な場合に備える）。
                                    // タブ切り替え側のフォーカス(100ms)より後に実行する。
                                    let atref_inner = atref_sel.clone();
                                    Timeout::new(150, move || {
                                        if let Some(ref tid) = *atref_inner.borrow() {
                                            crate::js_interop::terminal_focus(tid);
                                        } else {
                                            focus_editor();
                                        }
                                    }).forget();
                                })
                            }}
                            on_close={{
                                let sv = is_project_switcher_visible.clone();
                                let atref_sw = active_terminal_ref.clone();
                                Callback::from(move |_| {
                                    sv.set(false);
                                    if let Some(ref tid) = *atref_sw.borrow() {
                                        crate::js_interop::terminal_focus(tid);
                                    } else {
                                        focus_editor();
                                    }
                                })
                            }}
                        />
                    </div>
                }
                if *is_sheet_list_visible {
                    <div class="pointer-events-auto">
                        <SheetListPanel
                            sheets={tab_infos.clone()}
                            active_sheet_id={(*active_sheet_id).clone()}
                            on_select_tab={on_tab_select_cb.clone()}
                            on_close_tab={on_tab_close_cb.clone()}
                            on_close_panel={let sl = is_sheet_list_visible.clone(); Callback::from(move |_| sl.set(false))}
                        />
                    </div>
                }
                if *is_settings_visible {
                    <div class="pointer-events-auto">
                        <SettingsDialog
                            vim_mode={*vim_mode}
                            on_toggle_vim={on_toggle_vim}
                            current_theme={(*editor_theme).clone()}
                            on_change_theme={let et = editor_theme.clone(); Callback::from(move |theme: String| {
                                crate::js_interop::set_editor_theme(&theme);
                                set_account_storage(EDITOR_THEME_KEY, &theme);
                                et.set(theme);
                            })}
                            empty_save_behavior={*empty_save_behavior}
                            on_change_empty_save={let esb = empty_save_behavior.clone(); Callback::from(move |v: EmptySaveBehavior| {
                                set_account_storage(EMPTY_SAVE_KEY, v.to_str());
                                esb.set(v);
                            })}
                            window_opacity={*window_opacity}
                            on_change_opacity={if crate::js_interop::is_macos_tauri() || crate::js_interop::is_windows_tauri() { Some({
                                let wo = window_opacity.clone();
                                Callback::from(move |v: i32| {
                                    let opacity = v.clamp(50, 100);
                                    crate::js_interop::set_window_opacity(opacity as f64 / 100.0);
                                    set_account_storage(WINDOW_OPACITY_KEY, &opacity.to_string());
                                    wo.set(opacity);
                                })
                            }) } else { None }}
                            window_blur={*window_blur}
                            on_change_blur={if crate::js_interop::is_windows_tauri() { Some({
                                let wb = window_blur.clone();
                                Callback::from(move |v: i32| {
                                    let blur = v.clamp(0, 100);
                                    crate::js_interop::set_window_blur(blur);
                                    set_account_storage(WINDOW_BLUR_KEY, &blur.to_string());
                                    wb.set(blur);
                                })
                            }) } else { None }}
                            terminal_font_size={*terminal_font_size}
                            on_change_terminal_font_size={if crate::js_interop::is_tauri() { Some({
                                let tfs = terminal_font_size.clone();
                                let tfs_ref = terminal_font_size_ref.clone();
                                Callback::from(move |v: i32| {
                                    let new_size = crate::js_interop::terminal_set_font_size(v);
                                    set_account_storage(TERMINAL_FONT_SIZE_KEY, &new_size.to_string());
                                    *tfs_ref.borrow_mut() = new_size;
                                    tfs.set(new_size);
                                })
                            }) } else { None }}
                            language={crate::i18n::stored_language()}
                            on_change_language={{
                                let os_lang = on_save_cb.clone();
                                Callback::from(move |code: Option<String>| {
                                    if crate::i18n::stored_language() == code { return; }
                                    crate::i18n::set_stored_language(code.as_deref());
                                    // Language::detect() は各コンポーネントがレンダリング時に呼ぶため、
                                    // 全画面へ反映するにはページの再読み込みが必要。
                                    // 破壊的操作の前に現在のシートを保存する既存パターンに合わせる。
                                    os_lang.emit((false, None));
                                    Timeout::new(300, move || {
                                        if let Some(w) = web_sys::window() {
                                            let _ = w.location().reload();
                                        }
                                    }).forget();
                                })
                            }}
                            is_guest_mode={*is_guest_mode}
                            local_auto_save={*local_auto_save}
                            on_toggle_local_auto_save={Some({
                                let las = local_auto_save.clone();
                                let las_ref = local_auto_save_ref.clone();
                                Callback::from(move |_| {
                                    let next = !*las;
                                    *las_ref.borrow_mut() = next;
                                    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
                                        let _ = storage.set_item(LOCAL_AUTO_SAVE_KEY, if next { "true" } else { "false" });
                                    }
                                    las.set(next);
                                })
                            })}
                            on_google_login={Some({
                                let sv = is_settings_visible.clone();
                                Callback::from(move |_| {
                                    sv.set(false);
                                    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
                                        let _ = storage.remove_item(GUEST_MODE_KEY);
                                    }
                                    if let Some(win) = web_sys::window() {
                                        let _ = win.location().set_href("/login");
                                    }
                                })
                            })}
                            on_close={{
                                let sv = is_settings_visible.clone();
                                let atid_settings = active_terminal_id.clone();
                                Callback::from(move |_| {
                                    sv.set(false);
                                    if let Some(ref tid) = *atid_settings {
                                        crate::js_interop::terminal_focus(tid);
                                    } else {
                                        focus_editor();
                                    }
                                })
                            }}
                        />
                    </div>
                }
                // スプリットクローズ選択ダイアログ
                if *is_split_close_dialog_visible {
                    <div class="pointer-events-auto fixed inset-0 z-[250] flex items-center justify-center">
                        // Backdrop
                        <div
                            class="absolute inset-0 bg-black/60"
                            onclick={{let d = is_split_close_dialog_visible.clone(); let atref = active_terminal_ref.clone(); move |_| {
                                d.set(false);
                                if let Some(tid) = atref.borrow().as_ref().cloned() {
                                    gloo::timers::callback::Timeout::new(50, move || { crate::js_interop::terminal_focus(&tid); }).forget();
                                }
                            }}}
                        ></div>
                        // Dialog
                        <div class="relative z-10 bg-[#1d2021] rounded-xl border border-[#3c3836] shadow-2xl w-full max-w-sm mx-4 p-6">
                            <p class="text-[#ebdbb2] text-base font-bold mb-5 text-center">{ i18n::t("split_close_which", lang) }</p>
                            <div class="flex gap-3 mb-4">
                                // ターミナルを閉じる
                                <button
                                    onclick={{
                                        let d = is_split_close_dialog_visible.clone();
                                        let atref = active_terminal_ref.clone();
                                        let tab_close = on_tab_close_cb.clone();
                                        let ts_enabled = terminal_split_enabled.clone();
                                        let ts_ref = terminal_split_ref.clone();
                                        let sp_sheet = split_pane_sheet_id.clone();
                                        let sp_sheet_ref = split_pane_sheet_id_ref.clone();
                                        let ts_map_btn = terminal_split_map.clone();
                                        move |_| {
                                            d.set(false);
                                            if let Some(tid) = atref.borrow().as_ref().cloned() {
                                                *ts_ref.borrow_mut() = false;
                                                ts_enabled.set(false);
                                                sp_sheet.set(None);
                                                *sp_sheet_ref.borrow_mut() = None;
                                                ts_map_btn.borrow_mut().insert(tid.clone(), (false, false, None));
                                                tab_close.emit(tid);
                                            }
                                        }
                                    }}
                                    class={classes!(
                                        "flex-1", "py-2", "px-3", "rounded-lg", "text-sm", "font-bold", "text-white", "transition-colors",
                                        "ring-2", "ring-offset-2", "ring-offset-[#1d2021]",
                                        if *split_close_selected == 0 { "bg-red-500 ring-red-400" } else { "bg-red-800 ring-transparent hover:bg-red-700" }
                                    )}
                                >
                                    { i18n::t("split_close_terminal", lang) }
                                </button>
                                // プレビューを閉じる
                                <button
                                    onclick={{
                                        let d = is_split_close_dialog_visible.clone();
                                        let ts_enabled = terminal_split_enabled.clone();
                                        let ts_ref = terminal_split_ref.clone();
                                        let sp_sheet = split_pane_sheet_id.clone();
                                        let sp_sheet_ref = split_pane_sheet_id_ref.clone();
                                        let atref = active_terminal_ref.clone();
                                        let ts_map_btn = terminal_split_map.clone();
                                        move |_| {
                                            d.set(false);
                                            *ts_ref.borrow_mut() = false;
                                            ts_enabled.set(false);
                                            sp_sheet.set(None);
                                            *sp_sheet_ref.borrow_mut() = None;
                                            if let Some(tid) = atref.borrow().as_ref().cloned() {
                                                ts_map_btn.borrow_mut().insert(tid.clone(), (false, false, None));
                                                gloo::timers::callback::Timeout::new(50, move || { crate::js_interop::terminal_focus(&tid); }).forget();
                                            }
                                        }
                                    }}
                                    class={classes!(
                                        "flex-1", "py-2", "px-3", "rounded-lg", "text-sm", "font-bold", "text-[#ebdbb2]", "transition-colors",
                                        "ring-2", "ring-offset-2", "ring-offset-[#1d2021]",
                                        if *split_close_selected == 1 { "bg-[#665c54] ring-[#928374]" } else { "bg-[#504945] ring-transparent hover:bg-[#665c54]" }
                                    )}
                                >
                                    { i18n::t("split_close_preview", lang) }
                                </button>
                            </div>
                            // キャンセルボタン（右下）
                            <div class="flex justify-end">
                                <button
                                    onclick={{
                                        let d = is_split_close_dialog_visible.clone();
                                        let atref = active_terminal_ref.clone();
                                        move |_| {
                                            d.set(false);
                                            if let Some(tid) = atref.borrow().as_ref().cloned() {
                                                gloo::timers::callback::Timeout::new(50, move || { crate::js_interop::terminal_focus(&tid); }).forget();
                                            }
                                        }
                                    }}
                                    class="px-4 py-1.5 rounded text-sm text-gray-400 hover:bg-[#3c3836] hover:text-white transition-colors"
                                >
                                    { i18n::t("cancel", lang) }
                                </button>
                            </div>
                        </div>
                    </div>
                }
                // タブ選択ダイアログ（デスクトップ版）
                if *is_tab_select_dialog_visible {
                    <div class="pointer-events-auto">
                        <TabSelectDialog
                            tabs={sheets.iter().map(|s| TabSelectItem { id: s.id.clone(), title: s.title.clone(), tab_color: s.tab_color.clone(), content: s.content.clone() }).collect::<Vec<_>>()}
                            on_select={{
                                let sp_sheet = split_pane_sheet_id.clone();
                                let sp_sheet_ref = split_pane_sheet_id_ref.clone();
                                let ts_enabled = terminal_split_enabled.clone();
                                let ts_ref = terminal_split_ref.clone();
                                let itsd = is_tab_select_dialog_visible.clone();
                                let atref_sel = active_terminal_ref.clone();
                                let ts_map_sel = terminal_split_map.clone();
                                let atref_sel_save = active_terminal_ref.clone();
                                Callback::from(move |id: String| {
                                    sp_sheet.set(Some(id.clone()));
                                    *sp_sheet_ref.borrow_mut() = Some(id.clone());
                                    *ts_ref.borrow_mut() = true;
                                    ts_enabled.set(true);
                                    // アクティブターミナルの ts_map にも即座に保存
                                    if let Some(tid) = atref_sel_save.borrow().as_ref().cloned() {
                                        ts_map_sel.borrow_mut().insert(tid, (true, false, Some(id)));
                                    }
                                    itsd.set(false);
                                    // スプリット表示後にターミナルへフォーカスを戻す
                                    let atref_sel2 = atref_sel.clone();
                                    gloo::timers::callback::Timeout::new(50, move || {
                                        if let Some(tid) = atref_sel2.borrow().as_ref().cloned() {
                                            crate::js_interop::terminal_focus(&tid);
                                        }
                                    }).forget();
                                })
                            }}
                            on_close={{
                                let itsd = is_tab_select_dialog_visible.clone();
                                let atref_close = active_terminal_ref.clone();
                                Callback::from(move |_| {
                                    itsd.set(false);
                                    if let Some(tid) = atref_close.borrow().as_ref().cloned() {
                                        gloo::timers::callback::Timeout::new(50, move || {
                                            crate::js_interop::terminal_focus(&tid);
                                        }).forget();
                                    }
                                })
                            }}
                        />
                    </div>
                }
            </div>
        </div>
    }
}
