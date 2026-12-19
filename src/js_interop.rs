use wasm_bindgen::prelude::*;
use wasm_bindgen::closure::Closure;

#[wasm_bindgen(module = "/assets/js/editor_interop.js")]
extern "C" {
    pub fn set_window_title(title: &str);
    pub fn init_editor(element_id: &str, callback: &Closure<dyn FnMut(String)>);
    pub fn set_vim_mode(enabled: bool);
    pub fn set_editor_content(content: &str);
    pub fn load_editor_content(content: &str);
    pub fn append_editor_content(content: &str);
    pub fn get_editor_content() -> JsValue;
    pub fn get_char_at_cursor() -> String;
    pub fn get_char_at_split_editor_cursor() -> String;
    pub fn resize_editor();
    pub fn focus_editor();
    pub fn setup_cursor_sync();
    pub fn teardown_cursor_sync();
    pub fn set_gutter_status(mode: &str);
    pub fn generate_uuid() -> String;
    pub fn get_font_size() -> i32;
    pub fn change_font_size(delta: i32) -> i32;
    pub fn render_markdown(text: &str) -> String;
    pub fn highlight_code(code: &str, lang: &str) -> String;
    pub fn init_mermaid(element: &web_sys::Element);
    pub fn set_preview_active(active: bool);
    pub fn set_editor_mode(filename: &str);
    pub fn set_editor_theme(theme_name: &str);
    pub fn get_editor_state() -> String;
    pub fn set_editor_state(state_json: &str);
    pub fn load_editor_content_raw(content: &str);
    pub fn save_undo_state(sheet_id: &str);
    pub fn restore_undo_state(sheet_id: &str);
    pub fn clear_undo_state(sheet_id: &str);
    pub fn activate_sheet_session(sheet_id: &str, content: &str, filename: &str);
    pub fn update_sheet_content_external(sheet_id: &str, content: &str);
    pub fn destroy_sheet_session(sheet_id: &str);
    pub fn preload_markdown_libs();
    pub fn is_marked_loaded() -> bool;
    pub fn exec_editor_command(command: &str);

    pub fn is_tauri() -> bool;
    pub async fn open_url_in_browser(url: &str);
    pub fn is_macos_tauri() -> bool;
    pub fn is_windows_tauri() -> bool;
    pub fn set_window_opacity(opacity: f64);
    pub fn set_window_blur(blur: i32);
    pub fn get_safe_chunk(data: &JsValue) -> JsValue;

    pub async fn terminal_open(id: &str, container_id: &str, cols: u16, rows: u16) -> JsValue;
    pub fn terminal_close(id: &str);
    pub fn terminal_is_open(id: &str) -> bool;
    pub fn terminal_focus(id: &str);
    pub fn terminal_set_font_size(size: i32) -> i32;

    pub fn init_split_editor(element_id: &str, content: &str, filename: &str, sheet_id: &str);
    pub fn destroy_split_editor();
    pub fn get_split_editor_content() -> String;
    pub fn focus_split_editor();
    pub fn sync_split_editor_to_main();

    pub fn can_install_pwa() -> bool;
    pub async fn trigger_pwa_install() -> JsValue;
    pub fn is_webkit_or_safari() -> bool;

    pub async fn open_local_file() -> JsValue;
    pub async fn save_local_file(content: &str, needs_bom: bool) -> JsValue;
    pub fn set_local_file_path(path: &str);
    pub async fn reload_local_file(path: &str) -> JsValue;
    pub async fn read_local_file_at(path: &str) -> JsValue;
    pub fn local_handle_name() -> String;
    pub fn clear_local_handle();
    pub fn scroll_into_view_graceful(container: &web_sys::Element, index: u32, duration_ms: f64);
    pub fn scroll_nth_into_view(selector: &str, index: u32);

    // エディタ内検索（Ace 標準の検索ボックスは使わず、Leaf 独自の検索バーから呼ぶ）
    /// 検索を開始し対象エディタを確定する。"main" / "split" を返す（対象なしは ""）
    pub fn editor_search_begin() -> String;
    /// 検索を実行してヒット件数を返す
    pub fn editor_search(query: &str, match_case: bool) -> i32;
    /// 指定インデックスのヒットへ移動（範囲外は循環）。戻り値は選択されたインデックス
    pub fn editor_search_goto(index: i32) -> i32;
    /// ハイライトを解除する（focus_editor=true でエディタへフォーカスを戻す）
    pub fn editor_search_clear(focus_editor: bool);
}

// プレビュー（レンダリング済みHTML）内の検索。Ace の検索とは独立した実装。
#[wasm_bindgen(module = "/assets/js/preview_search.js")]
extern "C" {
    /// 検索を実行してヒット件数を返す（実行後は先頭ヒットが選択状態）
    pub fn preview_search(query: &str, match_case: bool) -> i32;
    /// 指定インデックスのヒットへ移動（範囲外は循環）。戻り値は選択されたインデックス
    pub fn preview_search_goto(index: i32) -> i32;
    /// ハイライトを解除
    pub fn preview_search_clear();
}
