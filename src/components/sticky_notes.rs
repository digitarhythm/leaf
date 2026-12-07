//! 付箋メモ（docs/STICKY_NOTES_SPEC.md）。
//!
//! * `StickyNoteEditor`: 黒いオーバーレイの上に出す縦 10 行 × 横 40 文字の付箋。
//!   Alt+K の作成（画面中央）と、貼り付けたメモをクリックした時の編集
//!   （クリックしたメモがその場から拡大して出る）の両方で使う
//! * `StickyNoteBoard`: コンテンツエリアの右端の付箋専用の列。
//!   メモは先頭 2 行の左側だけを見せ、クリックされたら呼び出し側へ知らせる
//!
//! データの追加・更新・削除の規則は `ProjectStore::add_sticky_note` /
//! `update_sticky_note`（単体テスト対象）にあり、ここは表示と入力の受け渡しだけを行う。

use crate::i18n::{self, Language};
use crate::project::StickyNote;
use wasm_bindgen::JsCast;
use yew::prelude::*;

/// 付箋の文字色・黒い枠（作成・編集と貼り付け後で揃える）。地の色は付箋ごとに `note_style` で付ける
const NOTE_BASE_STYLE: &str = "color: #3f3a1c; border: 1px solid #000000;";
/// 左スワイプで近づける色（削除）
const SWIPE_DELETE_COLOR: &str = "#ef4444";
/// 右スワイプで近づける色（色を選ぶ）
const SWIPE_COLOR_PICK_COLOR: &str = "#38bdf8";

/// 付箋の地の色（色のキーから）・文字色・黒い枠
fn note_style(color: Option<&str>) -> String {
    format!("background-color: {}; {}", sticky_color_hex(color), NOTE_BASE_STYLE)
}
/// 付箋 1 枚の幅（作成時の 40 文字分 + 左右の余白）。
/// 貼り付けて畳んでいる時も、中身はこの幅のまま並べて左側だけを見せる
/// （右側は折り返さずに隠す）
const NOTE_WIDTH: &str = "width: calc(40ch + 1.5rem);";
/// 右端の付箋専用の列の中身の幅: 付箋の見える幅（作成時の半分）+ 左の余白（0.5rem）。
/// 付箋の右端はコンテンツエリアの右端に揃えるので右の余白は無い。
/// ch は列に指定した文字の大きさ（text-sm の等幅）で決まる
const BOARD_INNER_WIDTH: &str = "calc((40ch + 1.5rem) / 2 + 0.5rem)";
/// 列とシート（エディタ・プレビュー）の間隔。プレビューの地の色と列の枠が接しないようにする
const BOARD_GAP: &str = "0.5rem";
/// 列の表示／非表示（Alt+Shift+K）で幅を開け閉めするアニメーションの長さ（ms）
const BOARD_TOGGLE_MS: u32 = 100;
/// 列を逆コの字（上・左・下）の白い線で囲み、左側の角を丸める
const BOARD_BORDER: &str = "border-style: solid; border-color: #ffffff; border-radius: 12px 0 0 12px;";

/// 画面上の矩形（px、getBoundingClientRect の値）
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct NoteRect {
    pub top: f64,
    pub bottom: f64,
    pub left: f64,
    pub right: f64,
}

/// 拡大・縮小のアニメーションの長さ（ms）
const EXPAND_MS: u32 = 160;

#[derive(Properties, PartialEq)]
pub struct StickyNoteEditorProps {
    /// 開いた時の本文（作成時は空、編集時は貼り付けたメモの本文）
    #[prop_or_default]
    pub initial_text: String,
    /// 編集モード。Esc／オーバーレイのクリックでも内容を確定する（作成時は何も作らずに閉じる）
    #[prop_or_default]
    pub save_on_close: bool,
    /// 確定した本文（空かどうか・変わったかどうかの判定は呼び出し側の
    /// `add_sticky_note`／`update_sticky_note` に任せる）
    pub on_commit: Callback<String>,
    /// 作成時の Esc／オーバーレイのクリックで、何も作らずに閉じる
    pub on_cancel: Callback<()>,
    /// 編集時: クリックされたメモの画面上の位置（px）。指定すると画面中央ではなく
    /// 右端のその高さに置き、そのメモがその場から拡大する形で出す
    #[prop_or_default]
    pub anchor: Option<NoteRect>,
    /// 付箋の色のキー（None は既定の黄色）
    #[prop_or_default]
    pub color: Option<String>,
}

#[function_component(StickyNoteEditor)]
pub fn sticky_note_editor(props: &StickyNoteEditorProps) -> Html {
    let lang = Language::detect();
    let textarea_ref = use_node_ref();
    let body_ref = use_node_ref();
    let note_ref = use_node_ref();
    let overlay_ref = use_node_ref();
    let hint_ref = use_node_ref();
    // 閉じる時に元のメモの大きさへ縮むための、メモの位置・見える大きさ（開いた時に求める）
    let collapsed_shape: std::rc::Rc<std::cell::RefCell<Option<String>>> = use_mut_ref(|| None);
    // 閉じるアニメーション中（Esc の連打などで二重に閉じないように）
    let is_closing = use_mut_ref(|| false);
    let note_style_s = note_style(props.color.as_deref());

    // 編集時の縦位置: 付箋の上端を、右端に貼り付いているクリックしたメモの上端に揃える。
    // それで付箋の下がブラウザの外へ出る時は、付箋の下端をそのメモの下端に揃える。
    // 付箋の実際の高さを測る必要があるため、描画直後（画面に出る前）に位置を決める
    {
        let body_ref = body_ref.clone();
        let note_ref = note_ref.clone();
        let anchor = props.anchor;
        let collapsed_shape = collapsed_shape.clone();
        let note_style_s = note_style_s.clone();
        use_effect_with((), move |_| {
            if let (Some(anchor), Some(body), Some(note)) = (
                anchor,
                body_ref.cast::<web_sys::HtmlElement>(),
                note_ref.cast::<web_sys::HtmlElement>(),
            ) {
                let view_h = web_sys::window()
                    .and_then(|w| w.inner_height().ok())
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                let note_h = note.offset_height() as f64;
                let mut target = anchor.top;
                if target + note_h > view_h {
                    target = anchor.bottom - note_h;
                }
                // 付箋がブラウザより高い時は上端を画面の上に揃える
                let target = target.max(0.0);
                // 付箋は外枠の中で操作説明の下にあるので、その分だけ外枠を上げる
                let body_top = target - note.offset_top() as f64;
                let _ = body.set_attribute("style", &format!("top: {:.0}px;", body_top));

                // クリックしたメモがその場から拡大する: 最初は付箋をメモの位置へずらし、
                // メモと同じ大きさだけ見えるように切り取る（中身の並びはメモと同じ）。
                // 次の描画で元の位置・全体表示へ戻し、その間をアニメーションさせる
                let fin = note.get_bounding_client_rect();
                let dx = anchor.left - fin.left();
                let dy = anchor.top - fin.top();
                let clip_right = (fin.width() - (anchor.right - anchor.left)).max(0.0);
                let clip_bottom = (fin.height() - (anchor.bottom - anchor.top)).max(0.0);
                let shape = format!(
                    "transform: translate({:.1}px, {:.1}px); clip-path: inset(0px {:.1}px {:.1}px 0px);",
                    dx, dy, clip_right, clip_bottom
                );
                let _ = note.set_attribute("style", &format!("{}transition: none; {}", note_style_s, shape));
                *collapsed_shape.borrow_mut() = Some(shape);
                // 最初の状態を確定させてからアニメーションを始める
                let _ = note.offset_height();
                let _ = note.set_attribute(
                    "style",
                    &format!(
                        "{}transition: transform {ms}ms ease-out, clip-path {ms}ms ease-out; transform: none; clip-path: inset(0px 0px 0px 0px);",
                        note_style_s,
                        ms = EXPAND_MS
                    ),
                );
            }
            || ()
        });
    }

    // 開いたら本文を入れてすぐ入力できるようにする（カーソルは末尾）
    {
        let r = textarea_ref.clone();
        let initial = props.initial_text.clone();
        use_effect_with((), move |_| {
            // 本文は描画直後に入れる（拡大のアニメーションの最初から本文が見えるように）
            if let Some(el) = r.cast::<web_sys::HtmlTextAreaElement>() {
                el.set_value(&initial);
            }
            gloo::timers::callback::Timeout::new(10, move || {
                if let Some(el) = r.cast::<web_sys::HtmlTextAreaElement>() {
                    let end = initial.encode_utf16().count() as u32;
                    let _ = el.set_selection_range(end, end);
                    let _ = el.focus();
                }
            })
            .forget();
            || ()
        });
    }

    let current_text = {
        let r = textarea_ref.clone();
        move || {
            r.cast::<web_sys::HtmlTextAreaElement>()
                .map(|el| el.value())
                .unwrap_or_default()
        }
    };

    // 閉じる（Some(本文) = 確定、None = 何も作らずにやめる）。
    // 編集時は元のメモの大きさへ縮むアニメーションの後に、呼び出し側へ知らせる
    let leave = {
        let on_commit = props.on_commit.clone();
        let on_cancel = props.on_cancel.clone();
        let note_ref = note_ref.clone();
        let overlay_ref = overlay_ref.clone();
        let hint_ref = hint_ref.clone();
        let collapsed_shape = collapsed_shape.clone();
        let is_closing = is_closing.clone();
        let note_style_s = note_style_s.clone();
        Callback::from(move |result: Option<String>| {
            if *is_closing.borrow() {
                return;
            }
            *is_closing.borrow_mut() = true;
            let finish = {
                let on_commit = on_commit.clone();
                let on_cancel = on_cancel.clone();
                move || match result {
                    Some(text) => on_commit.emit(text),
                    None => on_cancel.emit(()),
                }
            };
            let shape = collapsed_shape.borrow().clone();
            match (shape, note_ref.cast::<web_sys::HtmlElement>()) {
                (Some(shape), Some(note)) => {
                    let _ = note.set_attribute(
                        "style",
                        &format!(
                            "{}transition: transform {ms}ms ease-in, clip-path {ms}ms ease-in; {}",
                            note_style_s,
                            shape,
                            ms = EXPAND_MS
                        ),
                    );
                    let fade = format!("transition: opacity {}ms ease-in; opacity: 0;", EXPAND_MS);
                    for r in [&overlay_ref, &hint_ref] {
                        if let Some(el) = r.cast::<web_sys::Element>() {
                            let _ = el.set_attribute("style", &fade);
                        }
                    }
                    gloo::timers::callback::Timeout::new(EXPAND_MS, finish).forget();
                }
                _ => finish(),
            }
        })
    };

    // Esc／オーバーレイのクリック: 編集時は確定、作成時は何も作らずに閉じる
    let close = {
        let leave = leave.clone();
        let save_on_close = props.save_on_close;
        let current_text = current_text.clone();
        Callback::from(move |_: ()| {
            leave.emit(if save_on_close { Some(current_text()) } else { None });
        })
    };

    let on_keydown = {
        let leave = leave.clone();
        let close = close.clone();
        let current_text = current_text.clone();
        Callback::from(move |e: KeyboardEvent| {
            // IME の変換確定中の Enter は確定操作として扱わない
            if e.is_composing() {
                return;
            }
            if e.key() == "Enter" && e.alt_key() {
                e.prevent_default();
                e.stop_propagation();
                leave.emit(Some(current_text()));
            } else if e.key() == "Escape" {
                e.prevent_default();
                e.stop_propagation();
                close.emit(());
            }
        })
    };

    let hint_key = if props.save_on_close { "sticky_note_edit_hint" } else { "sticky_note_hint" };

    // 作成時は画面中央。編集時はメモの高さで右端に置き、メモがその場から拡大する形で出す。
    // 編集時は付箋の上端・下端を揃えるため、操作説明を付箋の上に出す（縦位置は上の effect で決める）
    let (layout_class, body_class, body_style) = match props.anchor {
        Some(anchor) => (
            "pointer-events-auto fixed inset-0 z-[160]",
            "absolute right-2 flex flex-col-reverse items-end gap-3",
            format!("top: {:.0}px;", anchor.top),
        ),
        None => (
            "pointer-events-auto fixed inset-0 z-[160] flex items-center justify-center",
            "relative flex flex-col items-center gap-3",
            String::new(),
        ),
    };

    html! {
        <div class={layout_class}>
            <div ref={overlay_ref} class={classes!("absolute", "inset-0", "bg-black/70", props.anchor.is_some().then_some("leaf-sticky-fade-in"))} onclick={close.reform(|_| ())}></div>
            <div ref={body_ref} class={body_class} style={body_style}>
                // 黄色いポストイット調（わずかに傾けて影を付ける）
                // 編集時は貼り付いているメモと上端・下端を揃えるので傾けない
                <div ref={note_ref} class={classes!("relative", "rounded-sm", "shadow-2xl", "px-3", "pt-3", "pb-9", props.anchor.is_none().then_some("-rotate-1"))} style={note_style_s.clone()}>
                    <textarea
                        ref={textarea_ref}
                        data-leaf-sticky="true"
                        rows="10"
                        cols="40"
                        spellcheck="false"
                        placeholder={i18n::t("sticky_note_placeholder", lang)}
                        onkeydown={on_keydown}
                        class="block resize-none bg-transparent outline-none border-0 font-mono text-sm leading-normal placeholder:text-[#3f3a1c]/40"
                    ></textarea>
                    // 右下のチェックマーク: Alt+Enter と同じ（作成時は貼り付け、編集時は保存して閉じる）
                    <button
                        type="button"
                        title={i18n::t("sticky_note_done", lang)}
                        aria-label={i18n::t("sticky_note_done", lang)}
                        onclick={{
                            let leave = leave.clone();
                            let current_text = current_text.clone();
                            Callback::from(move |e: MouseEvent| {
                                e.stop_propagation();
                                leave.emit(Some(current_text()));
                            })
                        }}
                        class="absolute right-1 bottom-1 w-7 h-7 flex items-center justify-center rounded-full hover:bg-black/10 active:bg-black/20 transition-colors"
                        style="color: #3f3a1c;"
                    >
                        <svg xmlns="http://www.w3.org/2000/svg" fill="none" viewBox="0 0 24 24" stroke-width="2.5" stroke="currentColor" class="w-5 h-5">
                            <path stroke-linecap="round" stroke-linejoin="round" d="M4.5 12.75l6 6 9-13.5" />
                        </svg>
                    </button>
                </div>
                <div ref={hint_ref} class={classes!("text-[11px]", "text-gray-300", props.anchor.is_some().then_some("leaf-sticky-fade-in"))}>{ i18n::t(hint_key, lang) }</div>
            </div>
        </div>
    }
}

#[derive(Properties, PartialEq)]
pub struct StickyNoteBoardProps {
    /// 現在のプロジェクトの付箋メモ（貼り付けた順）
    pub notes: Vec<StickyNote>,
    /// 列を出すか（Alt+Shift+K）。メモが無い時も枠は出す（中は空）。
    /// 出す／隠す時は幅を開け閉めするアニメーションにする
    pub visible: bool,
    /// メモがクリックされた（編集用の付箋を開く）。2 つ目はそのメモの画面上の位置
    pub on_open: Callback<(StickyNote, NoteRect)>,
    /// つまみで並べ替えた（メモの ID、移動後の位置）。場所が変わった時だけ呼ぶ
    pub on_move: Callback<(String, usize)>,
    /// 一番上の「＋」が押された（Alt+K と同じく付箋の入力を開く）
    pub on_new: Callback<()>,
    /// 左スワイプで削除された（メモの ID）。呼び出し側で削除し「戻す」を出す（§3.8）
    pub on_delete: Callback<String>,
    /// 右スワイプで色を選ぶ（メモの ID）。呼び出し側で色選択のダイアログを出す（§3.9）
    pub on_color: Callback<String>,
    /// 右クリックで色のメニューを出す（メモの ID、クリックした位置 x・y）（§3.10）
    pub on_color_menu: Callback<(String, f64, f64)>,
    /// 付箋の編集中。列の外をクリックしても、のぞき表示を閉じない
    /// （そのクリックは編集を終えるためのもの）
    #[prop_or_default]
    pub hold_open: bool,
    /// スマートフォンモード（縦長画面）。表示の設定によらず普段は隠し、
    /// 列をタップした時だけ重ねて出す（§3.7）
    #[prop_or_default]
    pub mobile: bool,
}

/// 隠している時に見せておく、列の左端の幅（ここにマウスが入るとのぞき表示する）
const BOARD_PEEK_EDGE: &str = "8px";
/// スマートフォンモードで隠している時の、タップを受ける幅（見えるのは 8px のまま）
const MOBILE_TAP_WIDTH: &str = "28px";

/// 入れ替えのアニメーションの長さ（ms）
const SWAP_MS: u32 = 160;

/// つまみを掴んで動かしている付箋
#[derive(Clone, Debug)]
struct Drag {
    id: String,
    /// 掴んだ時の位置（並びの中の番号）
    from: usize,
    /// 掴んだ時の各付箋の場所（列の中身の座標。列のスクロールに左右されない）
    slots: Vec<Slot>,
    /// 掴んだ時のポインタの縦位置（列の中身の座標）
    start_y: f64,
    /// 掴んだ時からの縦の移動量
    dy: f64,
    /// 今の行き先
    target: usize,
    /// 放した後、行き先へ滑って収まるところ
    dropping: bool,
}

#[derive(Default)]
struct BoardState {
    drag: Option<Drag>,
    /// 左スワイプ中の付箋（タッチ操作のみ）
    swipe: Option<Swipe>,
    /// 放した直後の並び（ID 順）。保存された並びが props で届くまでは、これで表示する
    order: Option<Vec<String>>,
    /// 並べ替えの直後に、放した位置でのクリックで編集が開かないようにする
    suppress_click: bool,
    /// 最後に付箋を押したのがタッチ（ペン）か。長押しでは色メニューを出さない（§3.10）
    last_pointer_touch: bool,
    /// マウスで付箋を押したところ（まだ動かしていない）。少し動いたら掴む（§3.6）
    press: Option<Press>,
}

/// マウスで付箋を押した位置（docs/STICKY_NOTES_SPEC.md §3.6）
#[derive(Clone, Debug)]
struct Press {
    id: String,
    x: f64,
    y: f64,
}

/// 付箋 `id` を掴む。各付箋の場所をここで測っておく。掴めたら true。
/// `client_y` は掴んだ時のポインタの縦位置（画面の座標）
fn begin_drag(state: &std::cell::RefCell<BoardState>, board: &web_sys::Element, id: &str, client_y: f64) -> bool {
    let Ok(list) = board.query_selector_all("[data-leaf-sticky-note]") else { return false };
    let base = board.get_bounding_client_rect().top() - board.scroll_top() as f64;
    let mut slots = Vec::new();
    let mut order = Vec::new();
    for k in 0..list.length() {
        if let Some(el) = list.get(k).and_then(|n| n.dyn_into::<web_sys::Element>().ok()) {
            let r = el.get_bounding_client_rect();
            slots.push(Slot { top: r.top() - base, bottom: r.bottom() - base });
            order.push(el.get_attribute("data-leaf-sticky-id").unwrap_or_default());
        }
    }
    let Some(from) = order.iter().position(|x| x == id) else { return false };
    let mut st = state.borrow_mut();
    st.order = Some(order);
    st.drag = Some(Drag {
        id: id.to_string(),
        from,
        slots,
        start_y: content_y(board, client_y),
        dy: 0.0,
        target: from,
        dropping: false,
    });
    true
}

/// 左スワイプ中の付箋（docs/STICKY_NOTES_SPEC.md §3.8）
#[derive(Clone, Debug)]
struct Swipe {
    id: String,
    start_x: f64,
    start_y: f64,
    /// 左への移動量（0 以下）
    dx: f64,
    /// 付箋の見える幅（この半分で削除できる）
    width: f64,
    /// 横方向のスワイプと決まった（縦の動きなら列のスクロールに任せてやめる）
    locked: bool,
    /// 指を離して元の位置へ戻るところ
    releasing: bool,
}

/// 横か縦かを決めるまでの動きの大きさ（px）
const SWIPE_LOCK_DISTANCE: f64 = 8.0;

/// 列の中身の座標でのポインタの縦位置
fn content_y(board: &web_sys::Element, client_y: f64) -> f64 {
    client_y - board.get_bounding_client_rect().top() + board.scroll_top() as f64
}

#[function_component(StickyNoteBoard)]
pub fn sticky_note_board(props: &StickyNoteBoardProps) -> Html {
    let lang = Language::detect();
    let board_ref = use_node_ref();
    let state: std::rc::Rc<std::cell::RefCell<BoardState>> = use_mut_ref(BoardState::default);
    let redraw = use_force_update();
    // 一時的に出している（PC は隠している時に左端へマウスが入った、スマホは列をタップした）
    let peeking = use_state(|| false);
    let mode = board_mode(props.mobile, props.visible, *peeking);

    // PC で Alt+Shift+K で出したら、一時表示はやめる（出している間はこの動きをしない）。
    // PC とスマートフォンモードが切り替わった時も、いったん閉じる
    {
        let peeking = peeking.clone();
        use_effect_with((props.visible, props.mobile), move |(visible, mobile)| {
            if *visible || *mobile {
                peeking.set(false);
            }
            || ()
        });
    }
    // のぞき表示は、列の外をクリックしたら閉じる。
    // ただし付箋の編集中のクリックは編集を終えるためのものなので閉じない
    // （編集を終えた後、もう一度列の外をクリックしたら閉じる）
    let hold_open_ref = use_mut_ref(|| false);
    *hold_open_ref.borrow_mut() = props.hold_open;
    {
        let peeking = peeking.clone();
        let board_ref = board_ref.clone();
        let hold_open_ref = hold_open_ref.clone();
        let active = mode == BoardMode::Overlay;
        use_effect_with(active, move |active| {
            let listener = active.then(|| {
                gloo::events::EventListener::new_with_options(
                    &gloo::utils::document(),
                    // タップでも閉じられるよう pointerdown で受ける
                    "pointerdown",
                    gloo::events::EventListenerOptions::run_in_capture_phase(),
                    move |e: &Event| {
                        if *hold_open_ref.borrow() {
                            return;
                        }
                        let inside = match (
                            board_ref.cast::<web_sys::Element>(),
                            e.target().and_then(|t| t.dyn_into::<web_sys::Node>().ok()),
                        ) {
                            (Some(board), Some(target)) => board.contains(Some(&target)),
                            _ => false,
                        };
                        // 「削除しました。[戻す]」や色選択のダイアログの操作では閉じない
                        let keep = e
                            .target()
                            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                            .and_then(|el| el.closest("[data-leaf-sticky-keep-open]").ok().flatten())
                            .is_some();
                        if !inside && !keep {
                            peeking.set(false);
                        }
                    },
                )
            });
            move || drop(listener)
        });
    }

    // 保存された並びが届いたら（または別のプロジェクトに切り替わったら）、仮の並びをやめる
    {
        let state = state.clone();
        let redraw = redraw.clone();
        let ids: Vec<String> = props.notes.iter().map(|n| n.id.clone()).collect();
        use_effect_with(ids, move |_| {
            let mut st = state.borrow_mut();
            if st.order.is_some() || st.swipe.is_some() {
                st.order = None;
                // スワイプで削除した付箋が消えたら、スワイプの状態も片付ける
                st.swipe = None;
                drop(st);
                redraw.force_update();
            }
            || ()
        });
    }

    // 左スワイプ（タッチ操作）の間は、指の動きを追う（§3.8）
    let swiping = state.borrow().swipe.as_ref().map(|s| !s.releasing).unwrap_or(false);
    {
        let state = state.clone();
        let redraw = redraw.clone();
        let on_delete = props.on_delete.clone();
        let on_color = props.on_color.clone();
        use_effect_with(swiping, move |active| {
            let mut listeners: Vec<gloo::events::EventListener> = Vec::new();
            if *active {
                let document = gloo::utils::document();
                let on_move = {
                    let state = state.clone();
                    let redraw = redraw.clone();
                    move |e: &Event| {
                        let Some(e) = e.dyn_ref::<web_sys::MouseEvent>() else { return };
                        let mut st = state.borrow_mut();
                        let Some(s) = st.swipe.as_mut() else { return };
                        let dx = e.client_x() as f64 - s.start_x;
                        let dy = e.client_y() as f64 - s.start_y;
                        if !s.locked {
                            if dx.abs() < SWIPE_LOCK_DISTANCE && dy.abs() < SWIPE_LOCK_DISTANCE {
                                return;
                            }
                            if dx.abs() > dy.abs() {
                                s.locked = true;
                            } else {
                                // 縦の動き（列のスクロール）はスワイプにしない
                                st.swipe = None;
                                drop(st);
                                redraw.force_update();
                                return;
                            }
                        }
                        e.prevent_default();
                        // 見える幅の半分（アイコンになる所）で止め、それ以上は動かさない
                        s.dx = dx.clamp(-s.width / 2.0, s.width / 2.0);
                        drop(st);
                        redraw.force_update();
                    }
                };
                let finish = {
                    let state = state.clone();
                    let redraw = redraw.clone();
                    let on_delete = on_delete.clone();
                    let on_color = on_color.clone();
                    move |delete_allowed: bool| {
                        let mut st = state.borrow_mut();
                        let Some(locked) = st.swipe.as_ref().map(|s| s.locked) else { return };
                        if !locked {
                            st.swipe = None;
                            drop(st);
                            redraw.force_update();
                            return;
                        }
                        // スワイプの後のクリックで付箋が開かないようにする
                        st.suppress_click = true;
                        let Some(s) = st.swipe.as_mut() else { return };
                        {
                            let state = state.clone();
                            gloo::timers::callback::Timeout::new(0, move || {
                                state.borrow_mut().suppress_click = false;
                            })
                            .forget();
                        }
                        let action = if delete_allowed { swipe_release(s.dx, s.width) } else { None };
                        if action == Some(SwipeAction::Delete) {
                            // 付箋が消えるまでスワイプした位置のまま（消えたら ids の effect で片付く）
                            let id = s.id.clone();
                            s.releasing = true;
                            drop(st);
                            redraw.force_update();
                            on_delete.emit(id);
                            // 削除できなかった時のために、少し後で元に戻す
                            let state = state.clone();
                            let redraw = redraw.clone();
                            gloo::timers::callback::Timeout::new(800, move || {
                                if state.borrow_mut().swipe.take().is_some() {
                                    redraw.force_update();
                                }
                            })
                            .forget();
                        } else {
                            // 半分に届かなかった時と、色を選ぶ時は元の位置へ戻す
                            let pick = (action == Some(SwipeAction::PickColor)).then(|| s.id.clone());
                            s.releasing = true;
                            s.dx = 0.0;
                            drop(st);
                            redraw.force_update();
                            if let Some(id) = pick {
                                on_color.emit(id);
                            }
                            let state = state.clone();
                            let redraw = redraw.clone();
                            gloo::timers::callback::Timeout::new(SWAP_MS, move || {
                                state.borrow_mut().swipe = None;
                                redraw.force_update();
                            })
                            .forget();
                        }
                    }
                };
                listeners.push(gloo::events::EventListener::new_with_options(
                    &document,
                    "pointermove",
                    gloo::events::EventListenerOptions::enable_prevent_default(),
                    on_move,
                ));
                let up = finish.clone();
                listeners.push(gloo::events::EventListener::new(&document, "pointerup", move |_| up(true)));
                listeners.push(gloo::events::EventListener::new(&document, "pointercancel", move |_| finish(false)));
            }
            move || drop(listeners)
        });
    }

    // マウスで付箋を押している間（まだ掴んでいない）。少し動いたら掴み、動かさずに放したらクリックのまま（§3.6）
    let pressing = state.borrow().press.is_some();
    {
        let state = state.clone();
        let redraw = redraw.clone();
        let board_ref = board_ref.clone();
        use_effect_with(pressing, move |active| {
            let mut listeners: Vec<gloo::events::EventListener> = Vec::new();
            if *active {
                let document = gloo::utils::document();
                let on_pointer_move = {
                    let state = state.clone();
                    let redraw = redraw.clone();
                    move |e: &Event| {
                        let (Some(e), Some(board)) = (
                            e.dyn_ref::<web_sys::MouseEvent>(),
                            board_ref.cast::<web_sys::Element>(),
                        ) else {
                            return;
                        };
                        let Some(p) = state.borrow().press.clone() else { return };
                        let (x, y) = (e.client_x() as f64, e.client_y() as f64);
                        if !drag_should_start(x - p.x, y - p.y) {
                            return;
                        }
                        e.prevent_default();
                        state.borrow_mut().press = None;
                        // 押した位置で掴み、そこからの動きをすぐ反映する
                        if begin_drag(&state, &board, &p.id, p.y) {
                            let pointer = content_y(&board, y);
                            let mut st = state.borrow_mut();
                            if let Some(d) = st.drag.as_mut() {
                                d.dy = pointer - d.start_y;
                                let own = d.slots[d.from];
                                d.target = drag_target_index(&d.slots, d.from, own.top + d.dy, own.bottom + d.dy);
                            }
                        }
                        redraw.force_update();
                    }
                };
                let on_release = {
                    let state = state.clone();
                    let redraw = redraw.clone();
                    move |_: &Event| {
                        if state.borrow_mut().press.take().is_some() {
                            redraw.force_update();
                        }
                    }
                };
                listeners.push(gloo::events::EventListener::new_with_options(
                    &document,
                    "pointermove",
                    gloo::events::EventListenerOptions::enable_prevent_default(),
                    on_pointer_move,
                ));
                listeners.push(gloo::events::EventListener::new(&document, "pointerup", on_release.clone()));
                listeners.push(gloo::events::EventListener::new(&document, "pointercancel", on_release));
            }
            move || drop(listeners)
        });
    }

    // 掴んでいる間は、列の外へ出てもポインタを追う
    let dragging = state.borrow().drag.as_ref().map(|d| !d.dropping).unwrap_or(false);
    {
        let state = state.clone();
        let redraw = redraw.clone();
        let board_ref = board_ref.clone();
        let on_move = props.on_move.clone();
        use_effect_with(dragging, move |active| {
            let mut listeners: Vec<gloo::events::EventListener> = Vec::new();
            if *active {
                let document = gloo::utils::document();
                let on_pointer_move = {
                    let state = state.clone();
                    let redraw = redraw.clone();
                    let board_ref = board_ref.clone();
                    move |e: &Event| {
                        let (Some(e), Some(board)) = (
                            e.dyn_ref::<web_sys::MouseEvent>(),
                            board_ref.cast::<web_sys::Element>(),
                        ) else {
                            return;
                        };
                        e.prevent_default();
                        // 列の上端・下端の近くでは列をスクロールする
                        let rect = board.get_bounding_client_rect();
                        let y = e.client_y() as f64;
                        if y < rect.top() + 24.0 {
                            board.set_scroll_top(board.scroll_top() - 8);
                        } else if y > rect.bottom() - 24.0 {
                            board.set_scroll_top(board.scroll_top() + 8);
                        }
                        let pointer = content_y(&board, y);
                        let mut st = state.borrow_mut();
                        if let Some(d) = st.drag.as_mut() {
                            d.dy = pointer - d.start_y;
                            let own = d.slots[d.from];
                            d.target = drag_target_index(&d.slots, d.from, own.top + d.dy, own.bottom + d.dy);
                        }
                        drop(st);
                        redraw.force_update();
                    }
                };
                let on_pointer_up = {
                    let state = state.clone();
                    let redraw = redraw.clone();
                    let on_move = on_move.clone();
                    move |_: &Event| {
                        let mut st = state.borrow_mut();
                        let Some(d) = st.drag.as_mut() else { return };
                        // 行き先の場所へ滑って収まる
                        d.dropping = true;
                        d.dy = d.slots[d.target].top - d.slots[d.from].top;
                        st.suppress_click = true;
                        drop(st);
                        redraw.force_update();
                        // 放した位置で起きるクリックを無視してから戻す
                        {
                            let state = state.clone();
                            gloo::timers::callback::Timeout::new(0, move || {
                                state.borrow_mut().suppress_click = false;
                            })
                            .forget();
                        }
                        let state = state.clone();
                        let redraw = redraw.clone();
                        let on_move = on_move.clone();
                        gloo::timers::callback::Timeout::new(SWAP_MS, move || {
                            let mut st = state.borrow_mut();
                            let Some(d) = st.drag.take() else { return };
                            let moved = d.from != d.target;
                            if moved {
                                // 保存された並びが届くまで、新しい並びで表示する（並びと位置を同時に変えて揺れないように）
                                let mut ids = st.order.clone().unwrap_or_default();
                                if ids.len() <= d.from || ids[d.from] != d.id {
                                    ids.clear();
                                }
                                if !ids.is_empty() {
                                    let id = ids.remove(d.from);
                                    ids.insert(d.target, id);
                                    st.order = Some(ids);
                                }
                            }
                            drop(st);
                            redraw.force_update();
                            if moved {
                                on_move.emit((d.id.clone(), d.target));
                            }
                        })
                        .forget();
                    }
                };
                listeners.push(gloo::events::EventListener::new_with_options(
                    &document,
                    "pointermove",
                    gloo::events::EventListenerOptions::enable_prevent_default(),
                    on_pointer_move,
                ));
                listeners.push(gloo::events::EventListener::new(&document, "pointerup", on_pointer_up.clone()));
                listeners.push(gloo::events::EventListener::new(&document, "pointercancel", on_pointer_up));
            }
            move || drop(listeners)
        });
    }

    // 表示する並び: 放した直後は仮の並び、それ以外は props の並び
    let displayed: Vec<StickyNote> = {
        let st = state.borrow();
        match &st.order {
            Some(order) if order.len() == props.notes.len() => {
                let picked: Vec<StickyNote> = order
                    .iter()
                    .filter_map(|id| props.notes.iter().find(|n| &n.id == id).cloned())
                    .collect();
                if picked.len() == props.notes.len() { picked } else { props.notes.clone() }
            }
            _ => props.notes.clone(),
        }
    };
    let drag = state.borrow().drag.clone();

    // メモが無い時も同じように枠を出す（開いた時は枠だけで中は空）
    let pinned = mode == BoardMode::Pinned;
    let peek_open = mode == BoardMode::Overlay;
    let full_width = format!("calc({} + 2px)", BOARD_INNER_WIDTH);
    // 横に並ぶ場所の幅: 出している時は列の幅（その分コンテンツエリアが狭くなる）、
    // 隠している時は左端の 8px だけ
    // 列の場所の幅: 列の左にシートとの間隔（BOARD_GAP）を空ける（列は右端に寄せて置く）
    let slot_width = format!(
        "calc({} + {})",
        if pinned { full_width.clone() } else { BOARD_PEEK_EDGE.to_string() },
        BOARD_GAP
    );
    // 列そのものの幅: のぞき表示の時はコンテンツエリアの上に重ねて広げる（エディタの幅は変えない）
    let panel_width = if pinned || peek_open { full_width } else { BOARD_PEEK_EDGE.to_string() };
    let slot_style = format!(
        "width: {}; transition: width {ms}ms ease-out;",
        slot_width,
        ms = BOARD_TOGGLE_MS
    );
    let panel_style = format!(
        "{}width: {}; border-width: {}; transition: width {ms}ms ease-out, border-width {ms}ms ease-out;",
        BOARD_BORDER,
        panel_width,
        "2px 0 2px 2px",
        ms = BOARD_TOGGLE_MS
    );
    // PC: 隠している時に左端の 8px へマウスが入ったら出す
    let on_enter = {
        let peeking = peeking.clone();
        let collapsed = mode == BoardMode::Collapsed;
        let mobile = props.mobile;
        Callback::from(move |_: MouseEvent| {
            if collapsed && !mobile {
                peeking.set(true);
            }
        })
    };
    // スマートフォンモード: 隠している時は、見えている 8px より広い透明なタップ領域を
    // 右端に重ねる。8px だけだと、Chrome のタップ位置の補正（近くの押せる要素へ寄せる）で
    // エディタ側にタップを取られてしまうため。リスナーも要素そのものに付ける
    // （Yew のイベントは根元でまとめて受けるので、要素が「押せる」と判断されにくい）
    let tap_ref = use_node_ref();
    let show_tap_area = props.mobile && mode == BoardMode::Collapsed;
    {
        let tap_ref = tap_ref.clone();
        let peeking = peeking.clone();
        use_effect_with(show_tap_area, move |show| {
            let listener = if *show {
                tap_ref.cast::<web_sys::Element>().map(|el| {
                    gloo::events::EventListener::new(&el, "click", move |_| peeking.set(true))
                })
            } else {
                None
            };
            move || drop(listener)
        });
    }
    // スマートフォンモード: 隠している列をタップ（クリック）したら左へ伸ばして出す
    let on_tap = {
        let peeking = peeking.clone();
        let collapsed = mode == BoardMode::Collapsed;
        let mobile = props.mobile;
        Callback::from(move |_: MouseEvent| {
            if collapsed && mobile {
                peeking.set(true);
            }
        })
    };

    html! {
        // コンテンツエリアの右端の付箋専用の列（docs/STICKY_NOTES_SPEC.md §3.2）。
        // 呼び出し側でエディタ等と横に並べるので、列の分だけコンテンツエリアが狭くなる。
        // Alt+Shift+K で隠している時は左端の 8px だけを見せ、そこにマウスが入ったら
        // コンテンツエリアの上に重ねて一時的に出す（§3.5）。
        // スマートフォンモードは設定によらず 8px だけを見せ、タップしたら重ねて出す（§3.7）
        // 幅の ch は列と同じ文字（等幅の text-sm）で測る。違うと列より場所が広くなり、隙間が空きすぎる
        <div class="relative flex-shrink-0 font-mono text-sm" style={slot_style}>
        <div ref={board_ref.clone()}
             onmouseenter={on_enter}
             onclick={on_tap}
             class={classes!("absolute", "top-0", "right-0", "bottom-0", "z-40", "overflow-x-hidden", "overscroll-contain", "custom-scrollbar", "bg-gray-900", "font-mono", "text-sm",
                             if pinned || peek_open { "overflow-y-auto" } else { "overflow-y-hidden" },
                             peek_open.then_some("shadow-2xl"))}
             style={panel_style}>
            // 付箋の右端はコンテンツエリアの右端に揃える（右の余白なし）
            <div class="flex flex-col gap-2 py-2 pl-2" style={format!("width: {};", BOARD_INNER_WIDTH)}>
                // 一番上の「＋」: 付箋の入力を開く（Alt+K と同じ）。下に区切りの線を引く。
                // 列を隠している時のタップは列を出すためのものなので、入力は開かない
                <div class="sticky top-0 z-30 -mt-2 pt-1 pb-1 bg-gray-900 border-b border-white/60">
                    <button
                        type="button"
                        title={i18n::t("sticky_note_add", lang)}
                        aria-label={i18n::t("sticky_note_add", lang)}
                        onclick={{
                            let on_new = props.on_new.clone();
                            let collapsed = mode == BoardMode::Collapsed;
                            Callback::from(move |_: MouseEvent| {
                                if !collapsed {
                                    on_new.emit(());
                                }
                            })
                        }}
                        class="w-full h-6 flex items-center justify-center rounded text-gray-300 hover:text-white hover:bg-white/10 active:bg-white/20 transition-colors"
                    >
                        <svg xmlns="http://www.w3.org/2000/svg" fill="none" viewBox="0 0 24 24" stroke-width="2.5" stroke="currentColor" class="w-4 h-4">
                            <path stroke-linecap="round" stroke-linejoin="round" d="M12 4.5v15m7.5-7.5h-15" />
                        </svg>
                    </button>
                </div>
                { for displayed.iter().enumerate().map(|(i, note)| {
                    let open = {
                        let on_open = props.on_open.clone();
                        let note = note.clone();
                        let state = state.clone();
                        // 隠している時のタップは列を出すためのもの（付箋は開かない）
                        let collapsed = mode == BoardMode::Collapsed;
                        Callback::from(move |e: MouseEvent| {
                            if collapsed {
                                return;
                            }
                            {
                                let st = state.borrow();
                                if st.drag.is_some() || st.suppress_click {
                                    return;
                                }
                            }
                            // Yew はイベントを根元でまとめて受けるため current_target は
                            // メモの要素にならない。クリックされた要素からメモの要素まで遡る
                            let edges = e
                                .target()
                                .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                                .and_then(|el| el.closest("[data-leaf-sticky-note]").ok().flatten())
                                .map(|el| {
                                    let r = el.get_bounding_client_rect();
                                    NoteRect { top: r.top(), bottom: r.bottom(), left: r.left(), right: r.right() }
                                })
                                .unwrap_or_default();
                            on_open.emit((note.clone(), edges));
                        })
                    };
                    // つまみを押したら、その付箋を掴む（各付箋の場所をここで測っておく）
                    let grab = {
                        let state = state.clone();
                        let redraw = redraw.clone();
                        let board_ref = board_ref.clone();
                        let id = note.id.clone();
                        Callback::from(move |e: PointerEvent| {
                            if e.button() != 0 || state.borrow().drag.is_some() {
                                return;
                            }
                            e.prevent_default();
                            e.stop_propagation();
                            let Some(board) = board_ref.cast::<web_sys::Element>() else { return };
                            if begin_drag(&state, &board, &id, e.client_y() as f64) {
                                redraw.force_update();
                            }
                        })
                    };
                    // 左スワイプ（タッチ操作）を始める。つまみ（並べ替え）と、隠している時は除く
                    let start_swipe = {
                        let state = state.clone();
                        let redraw = redraw.clone();
                        let id = note.id.clone();
                        let collapsed = mode == BoardMode::Collapsed;
                        Callback::from(move |e: PointerEvent| {
                            state.borrow_mut().last_pointer_touch = e.pointer_type() != "mouse";
                            if collapsed {
                                return;
                            }
                            // マウスは付箋のどこでも、押して少し動かしたら並べ替え（§3.6）
                            if e.pointer_type() == "mouse" {
                                let mut st = state.borrow_mut();
                                if e.button() == 0 && st.drag.is_none() && st.swipe.is_none() {
                                    st.press = Some(Press { id: id.clone(), x: e.client_x() as f64, y: e.client_y() as f64 });
                                    drop(st);
                                    redraw.force_update();
                                }
                                return;
                            }
                            {
                                let st = state.borrow();
                                if st.drag.is_some() || st.swipe.is_some() {
                                    return;
                                }
                            }
                            let width = e
                                .target()
                                .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                                .and_then(|el| el.closest("[data-leaf-sticky-note]").ok().flatten())
                                .map(|el| el.get_bounding_client_rect().width())
                                .unwrap_or(0.0);
                            state.borrow_mut().swipe = Some(Swipe {
                                id: id.clone(),
                                start_x: e.client_x() as f64,
                                start_y: e.client_y() as f64,
                                dx: 0.0,
                                width,
                                locked: false,
                                releasing: false,
                            });
                            redraw.force_update();
                        })
                    };
                    // 右クリックで色のメニュー（§3.10）。隠している時・並べ替え中・スワイプ中・
                    // タッチの長押しでは出さない
                    let open_color_menu = {
                        let state = state.clone();
                        let id = note.id.clone();
                        let on_color_menu = props.on_color_menu.clone();
                        let collapsed = mode == BoardMode::Collapsed;
                        Callback::from(move |e: MouseEvent| {
                            let st = state.borrow();
                            if collapsed || st.last_pointer_touch || st.drag.is_some() || st.swipe.is_some() {
                                return;
                            }
                            drop(st);
                            e.prevent_default();
                            e.stop_propagation();
                            on_color_menu.emit((id.clone(), e.client_x() as f64, e.client_y() as f64));
                        })
                    };
                    // スワイプ中の付箋: 指に合わせて左へ動かし、進み具合に合わせて赤くする。
                    // 半分まで来たら中身をゴミ箱のアイコンにする
                    let swipe_view = state.borrow().swipe.as_ref().filter(|s| s.id == note.id).map(|s| {
                        let progress = swipe_progress(s.dx, s.width);
                        let target = if s.dx < 0.0 { SWIPE_DELETE_COLOR } else { SWIPE_COLOR_PICK_COLOR };
                        let style = format!(
                            "transform: translateX({:.1}px); background-color: {}; transition: {};",
                            s.dx,
                            mix_color(sticky_color_hex(note.color.as_deref()), target, progress),
                            if s.releasing && s.dx == 0.0 {
                                format!("transform {ms}ms ease-out, background-color {ms}ms ease-out", ms = SWAP_MS)
                            } else {
                                "none".to_string()
                            }
                        );
                        (style, swipe_release(s.dx, s.width))
                    });
                    let swipe_icon = swipe_view.as_ref().and_then(|(_, a)| *a);
                    // 掴んでいる付箋はポインタに合わせて上下に動かし、他の付箋は行き先に合わせて滑らせる
                    let (motion, lifted) = match &drag {
                        Some(d) if i == d.from => (
                            format!(
                                "transform: translateY({:.1}px); z-index: 20; transition: {};",
                                d.dy,
                                if d.dropping { format!("transform {}ms ease-out", SWAP_MS) } else { "none".to_string() }
                            ),
                            true,
                        ),
                        Some(d) => {
                            let shift = if d.from < d.target && i > d.from && i <= d.target {
                                d.slots[i - 1].top - d.slots[i].top
                            } else if d.target < d.from && i >= d.target && i < d.from {
                                d.slots[i + 1].top - d.slots[i].top
                            } else {
                                0.0
                            };
                            (
                                format!("transform: translateY({:.1}px); transition: transform {}ms ease-out;", shift, SWAP_MS),
                                false,
                            )
                        }
                        None => (swipe_view.map(|(s, _)| s).unwrap_or_default(), false),
                    };
                    html! {
                        // 見える幅は列の幅（作成時の半分）。中身は 40 文字幅のまま並べて左側だけを見せる
                        <div
                            key={note.id.clone()}
                            data-leaf-sticky-note="true"
                            data-leaf-sticky-id={note.id.clone()}
                            onclick={open}
                            onpointerdown={start_swipe}
                            oncontextmenu={open_color_menu}
                            class={classes!("relative", "cursor-pointer", "rounded-sm", "overflow-hidden", "w-full", "hover:shadow-xl", "transition-shadow", "select-none",
                                            if lifted { "shadow-2xl" } else { "shadow-lg" })}
                            // touch-action: pan-y … 縦のスクロールはブラウザに任せ、横の動きはスワイプとして受ける
                            style={format!("{}touch-action: pan-y; {}", note_style(note.color.as_deref()), motion)}
                        >
                            // 左へ半分までスワイプしたら、中身の代わりにゴミ箱のアイコンを
                            // 見えている付箋の右半分の中央に出す
                            if swipe_icon == Some(SwipeAction::Delete) {
                                <div class="absolute top-0 bottom-0 right-0 w-1/2 z-10 flex items-center justify-center text-white">
                                    <svg xmlns="http://www.w3.org/2000/svg" fill="none" viewBox="0 0 24 24" stroke-width="2" stroke="currentColor" class="w-6 h-6">
                                        <path stroke-linecap="round" stroke-linejoin="round" d="M14.74 9l-.346 9m-4.788 0L9.26 9m9.968-3.21c.342.052.682.107 1.022.166m-1.022-.165L18.16 19.673a2.25 2.25 0 01-2.244 2.077H8.084a2.25 2.25 0 01-2.244-2.077L4.772 5.79m14.456 0a48.108 48.108 0 00-3.478-.397m-12 .562c.34-.059.68-.114 1.022-.165m0 0a48.11 48.11 0 013.478-.397m7.5 0v-.916c0-1.18-.91-2.164-2.09-2.201a51.964 51.964 0 00-3.32 0c-1.18.037-2.09 1.022-2.09 2.201v.916m7.5 0a48.667 48.667 0 00-7.5 0" />
                                    </svg>
                                </div>
                            }
                            // 右端のつまみ（縦棒 2 本）。ここを掴んで上下に入れ替える
                            <div
                                data-leaf-sticky-grip="true"
                                class={classes!("absolute", "top-0", "right-0", "bottom-0", "w-4", "flex", "items-center", "justify-center", "gap-[2px]",
                                                if lifted { "cursor-grabbing" } else { "cursor-grab" })}
                                style="background-color: rgba(0, 0, 0, 0.06); touch-action: none;"
                                onpointerdown={grab}
                                onclick={Callback::from(|e: MouseEvent| e.stop_propagation())}
                            >
                                <div class="w-[2px] h-5 rounded-full" style="background-color: rgba(0, 0, 0, 0.45);"></div>
                                <div class="w-[2px] h-5 rounded-full" style="background-color: rgba(0, 0, 0, 0.45);"></div>
                            </div>
                            // 右へ半分までスワイプしたら、色選択の上の段の 3 色（黄色・ピンク・水色）を
                            // 縦棒にして横に並べたアイコンを、見えている付箋（左半分）の中央に出す
                            if swipe_icon == Some(SwipeAction::PickColor) {
                                <div class="absolute top-0 bottom-0 left-0 w-1/2 z-10 flex items-center justify-center gap-[2px]">
                                    { for STICKY_COLORS.iter().take(3).map(|(_, hex)| html! {
                                        <div class="w-2 h-7" style={format!("background-color: {}; border: 1px solid #000000;", hex)}></div>
                                    }) }
                                </div>
                            }
                            <div class={classes!("p-3", "box-border", swipe_icon.is_some().then_some("invisible"))} style={NOTE_WIDTH}>
                                // 先頭 2 行だけ見える高さ（3 行目以降は隠す）
                                <div class="leading-normal whitespace-pre-wrap break-all overflow-hidden" style="height: calc(1.5em * 2);">
                                    { note.text.clone() }
                                </div>
                            </div>
                        </div>
                    }
                }) }
            </div>
        </div>
        if show_tap_area {
            <div ref={tap_ref}
                 role="button"
                 aria-label={i18n::t("sticky_note_open_board", lang)}
                 class="absolute top-0 right-0 bottom-0 z-50 cursor-pointer"
                 style={format!("width: {};", MOBILE_TAP_WIDTH)}></div>
        }
        </div>
    }
}

/// 付箋の色（キー、地の色）。パステルカラー 6 色。先頭が既定（キーが無い・知らない時）
pub const STICKY_COLORS: &[(&str, &str)] = &[
    ("yellow", "#fef08a"),
    ("pink", "#fbcfe8"),
    ("blue", "#bfdbfe"),
    ("green", "#bbf7d0"),
    ("purple", "#ddd6fe"),
    ("orange", "#fed7aa"),
];

/// 付箋の色のキーから地の色を求める。None・知らないキーは既定の黄色
pub fn sticky_color_hex(key: Option<&str>) -> &'static str {
    key.and_then(|k| STICKY_COLORS.iter().find(|(name, _)| *name == k))
        .unwrap_or(&STICKY_COLORS[0])
        .1
}

/// 付箋エリアの表示設定の保存値を読む（§3.11）。保存値が無い時は表示、"0" の時だけ非表示
pub fn sticky_board_from_storage(value: Option<&str>) -> bool {
    value != Some("0")
}

/// 付箋エリアの表示設定の保存値（§3.11）。表示は "1"、非表示は "0"
pub fn sticky_board_storage_value(visible: bool) -> &'static str {
    if visible { "1" } else { "0" }
}

/// マウスで付箋を押してから、この距離（px）動いたら掴んだことにする（§3.6）
pub const DRAG_START_DISTANCE: f64 = 4.0;

/// マウスで付箋を押した位置からの移動量で、並べ替えを始めるか（§3.6）。
/// `DRAG_START_DISTANCE` 未満ならまだクリックとして扱う
pub fn drag_should_start(dx: f64, dy: f64) -> bool {
    dx.hypot(dy) >= DRAG_START_DISTANCE
}

/// 右クリックの色メニューの左上の位置（docs/STICKY_NOTES_SPEC.md §3.10）。
/// 入り切ればカーソルの位置。はみ出す側は画面の端に揃うまで内側へ寄せ、負にはしない
pub fn context_menu_position(x: f64, y: f64, menu_w: f64, menu_h: f64, view_w: f64, view_h: f64) -> (f64, f64) {
    let left = if x + menu_w > view_w { view_w - menu_w } else { x };
    let top = if y + menu_h > view_h { view_h - menu_h } else { y };
    (left.max(0.0), top.max(0.0))
}

/// スワイプを離した時の動作（docs/STICKY_NOTES_SPEC.md §3.8・§3.9）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipeAction {
    /// 左へ半分: 削除
    Delete,
    /// 右へ半分: 色を選ぶ
    PickColor,
}

/// スワイプの進み具合（0.0〜1.0）。左右どちらでも、付箋の見える幅の半分で 1.0。
/// 幅 0 以下は 0.0
pub fn swipe_progress(dx: f64, note_width: f64) -> f64 {
    if note_width <= 0.0 {
        return 0.0;
    }
    (dx.abs() / (note_width / 2.0)).min(1.0)
}

/// 指を離した時の動作。半分に届いていなければ None
pub fn swipe_release(dx: f64, note_width: f64) -> Option<SwipeAction> {
    if swipe_progress(dx, note_width) < 1.0 {
        None
    } else if dx < 0.0 {
        Some(SwipeAction::Delete)
    } else {
        Some(SwipeAction::PickColor)
    }
}

/// 2 つの色（#rrggbb）を t（0.0〜1.0、範囲外は端に丸める）で線形に混ぜる。
/// スワイプ中に付箋の色から赤（左）・緑（右）へ近づけるのに使う
pub fn mix_color(from: &str, to: &str, t: f64) -> String {
    fn rgb(hex: &str) -> [f64; 3] {
        let h = hex.trim_start_matches('#');
        let c = |i: usize| h.get(i..i + 2).and_then(|s| u8::from_str_radix(s, 16).ok()).unwrap_or(0) as f64;
        [c(0), c(2), c(4)]
    }
    let (a, b) = (rgb(from), rgb(to));
    let t = t.clamp(0.0, 1.0);
    let mix = |i: usize| (a[i] + (b[i] - a[i]) * t).round() as u8;
    format!("#{:02x}{:02x}{:02x}", mix(0), mix(1), mix(2))
}

/// 付箋の列の状態（docs/STICKY_NOTES_SPEC.md §3.5・§3.7）
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BoardMode {
    /// 出している（コンテンツエリアの横に並べ、その分コンテンツエリアが狭くなる）
    Pinned,
    /// 一時的に出している（コンテンツエリアの上に重ねて左へ伸ばす）
    Overlay,
    /// 隠している（左端の 8px の枠だけ）
    Collapsed,
}

/// 付箋の列をどう出すか。
///
/// * `is_mobile`: スマートフォンモード（縦長画面）
/// * `setting_visible`: 表示／非表示の設定（Alt+Shift+K）
/// * `peeking`: 一時的に出している（PC は 8px にマウスが入った、スマホは列をタップした）
///
/// スマートフォンモードでは設定によらず、普段は隠し、タップした時だけ重ねて出す。
pub fn board_mode(is_mobile: bool, setting_visible: bool, peeking: bool) -> BoardMode {
    if !is_mobile && setting_visible {
        BoardMode::Pinned
    } else if peeking {
        BoardMode::Overlay
    } else {
        BoardMode::Collapsed
    }
}

/// 列の中の 1 枚分の場所（上端・下端、px。列の中身の座標）
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Slot {
    pub top: f64,
    pub bottom: f64,
}

impl Slot {
    fn middle(&self) -> f64 {
        (self.top + self.bottom) / 2.0
    }
}

/// つまみを掴んで動かしている付箋の行き先（docs/STICKY_NOTES_SPEC.md §3.6）。
///
/// * `slots`: 列の上から順の各場所。`slots[dragging]` は掴んでいる付箋の元の場所
/// * `drag_top`／`drag_bottom`: 動かしている付箋の今の上端・下端
///
/// 上の付箋に重なって、上端がその付箋の真ん中より上へ出たら入れ替わる。
/// 下も同じく、下端が下の付箋の真ん中より下へ出たら入れ替わる。
/// 真ん中ちょうどでは入れ替えない（入れ替わった直後に戻ってしまわないように）。
/// 速く動かして何枚も越えた時は、越えた分だけ進む。
pub fn drag_target_index(slots: &[Slot], dragging: usize, drag_top: f64, drag_bottom: f64) -> usize {
    if slots.is_empty() {
        return 0;
    }
    let start = dragging.min(slots.len() - 1);
    let mut index = start;
    // 上へ: 上端が上の付箋の真ん中より上へ出ている間、1 つずつ上がる
    while index > 0 && drag_top < slots[index - 1].middle() {
        index -= 1;
    }
    if index != start {
        return index;
    }
    // 下へ: 下端が下の付箋の真ん中より下へ出ている間、1 つずつ下がる
    while index + 1 < slots.len() && drag_bottom > slots[index + 1].middle() {
        index += 1;
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 高さ 50px の付箋を 8px 空けて並べた列（0〜50, 58〜108, 116〜166, …）
    fn slots(n: usize) -> Vec<Slot> {
        (0..n)
            .map(|i| {
                let top = i as f64 * 58.0;
                Slot { top, bottom: top + 50.0 }
            })
            .collect()
    }

    /// 付箋 `i` を元の場所から `dy` だけ動かした時の行き先
    fn target(n: usize, i: usize, dy: f64) -> usize {
        let s = slots(n);
        drag_target_index(&s, i, s[i].top + dy, s[i].bottom + dy)
    }

    #[test]
    fn swipe_progress_reaches_one_at_half_width_both_ways() {
        // 幅 200 の付箋: 半分の 100 で 1.0（左右どちらでも）
        assert_eq!(swipe_progress(0.0, 200.0), 0.0);
        assert_eq!(swipe_progress(-50.0, 200.0), 0.5);
        assert_eq!(swipe_progress(50.0, 200.0), 0.5);
        assert_eq!(swipe_progress(-100.0, 200.0), 1.0);
        assert_eq!(swipe_progress(100.0, 200.0), 1.0);
        // それ以上は 1.0 のまま
        assert_eq!(swipe_progress(-180.0, 200.0), 1.0);
        assert_eq!(swipe_progress(180.0, 200.0), 1.0);
    }

    #[test]
    fn swipe_progress_is_zero_for_zero_width() {
        assert_eq!(swipe_progress(-30.0, 0.0), 0.0);
        assert_eq!(swipe_progress(30.0, -10.0), 0.0);
    }

    #[test]
    fn release_deletes_left_and_picks_color_right() {
        assert_eq!(swipe_release(-99.0, 200.0), None);
        assert_eq!(swipe_release(-100.0, 200.0), Some(SwipeAction::Delete));
        assert_eq!(swipe_release(-150.0, 200.0), Some(SwipeAction::Delete));
        assert_eq!(swipe_release(99.0, 200.0), None);
        assert_eq!(swipe_release(100.0, 200.0), Some(SwipeAction::PickColor));
        assert_eq!(swipe_release(0.0, 200.0), None);
        assert_eq!(swipe_release(-100.0, 0.0), None);
    }

    #[test]
    fn mix_color_blends_linearly() {
        assert_eq!(mix_color("#fef08a", "#ef4444", 0.0), "#fef08a");
        assert_eq!(mix_color("#fef08a", "#ef4444", 1.0), "#ef4444");
        // 途中は各成分を線形に混ぜる（四捨五入）
        assert_eq!(mix_color("#fef08a", "#ef4444", 0.5), "#f79a67");
        assert_eq!(mix_color("#000000", "#ffffff", 0.5), "#808080");
        // 範囲外は端に丸める
        assert_eq!(mix_color("#fef08a", "#ef4444", -1.0), "#fef08a");
        assert_eq!(mix_color("#fef08a", "#ef4444", 2.0), "#ef4444");
        // 大文字も読める
        assert_eq!(mix_color("#FFFFFF", "#000000", 0.0), "#ffffff");
    }

    #[test]
    fn six_pastel_colors_with_yellow_first() {
        assert_eq!(STICKY_COLORS.len(), 6);
        assert_eq!(STICKY_COLORS[0], ("yellow", "#fef08a"));
        let mut keys: Vec<&str> = STICKY_COLORS.iter().map(|(k, _)| *k).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), 6);
    }

    #[test]
    fn color_key_resolves_with_yellow_fallback() {
        assert_eq!(sticky_color_hex(None), "#fef08a");
        assert_eq!(sticky_color_hex(Some("pink")), "#fbcfe8");
        assert_eq!(sticky_color_hex(Some("orange")), "#fed7aa");
        assert_eq!(sticky_color_hex(Some("no-such-color")), "#fef08a");
    }

    #[test]
    fn desktop_follows_the_setting() {
        // 表示の設定なら、のぞき表示の状態によらず横に並べる
        assert_eq!(board_mode(false, true, false), BoardMode::Pinned);
        assert_eq!(board_mode(false, true, true), BoardMode::Pinned);
        // 非表示の設定なら 8px だけ。マウスが入ったら重ねて出す
        assert_eq!(board_mode(false, false, false), BoardMode::Collapsed);
        assert_eq!(board_mode(false, false, true), BoardMode::Overlay);
    }

    #[test]
    fn mobile_ignores_the_setting() {
        // スマートフォンモードは設定によらず普段は隠す（常に出す状態にはならない）
        assert_eq!(board_mode(true, true, false), BoardMode::Collapsed);
        assert_eq!(board_mode(true, false, false), BoardMode::Collapsed);
        // タップしたら重ねて出す
        assert_eq!(board_mode(true, true, true), BoardMode::Overlay);
        assert_eq!(board_mode(true, false, true), BoardMode::Overlay);
    }

    #[test]
    fn small_drag_stays() {
        // 少し重なっただけでは入れ替わらない
        assert_eq!(target(3, 1, 0.0), 1);
        assert_eq!(target(3, 1, -20.0), 1);
        assert_eq!(target(3, 1, 20.0), 1);
    }

    #[test]
    fn crossing_middle_of_upper_note_swaps_up() {
        // 上の付箋（0〜50）の真ん中は 25。上端（58 + dy）が 25 より上へ出たら入れ替わる
        assert_eq!(target(3, 1, -34.0), 0); // 上端 24
        assert_eq!(target(3, 2, -34.0), 1); // 上端 82 < 83（2 枚目の真ん中）
    }

    #[test]
    fn crossing_middle_of_lower_note_swaps_down() {
        // 下の付箋（116〜166）の真ん中は 141。下端（108 + dy）が 141 より下へ出たら入れ替わる
        assert_eq!(target(3, 1, 34.0), 2); // 下端 142
        assert_eq!(target(3, 0, 34.0), 1); // 下端 84 > 83
    }

    #[test]
    fn exactly_at_middle_does_not_swap() {
        assert_eq!(target(3, 1, -33.0), 1); // 上端 25 ちょうど
        assert_eq!(target(3, 1, 33.0), 1); // 下端 141 ちょうど
    }

    #[test]
    fn fast_drag_skips_several_notes() {
        // 真ん中は 25, 83, 141, 199, 257
        assert_eq!(target(5, 0, 210.0), 4); // 下端 260: 83・141・199・257 を越える
        assert_eq!(target(5, 4, -232.0), 0); // 上端 0: 199・141・83・25 を越える
        assert_eq!(target(5, 4, -150.0), 1); // 上端 82: 199・141・83 を越え、25 は越えない
    }

    #[test]
    fn sticky_board_is_visible_unless_stored_off() {
        assert!(sticky_board_from_storage(None));
        assert!(sticky_board_from_storage(Some("1")));
        assert!(!sticky_board_from_storage(Some("0")));
    }

    #[test]
    fn sticky_board_storage_round_trips() {
        assert_eq!(sticky_board_storage_value(true), "1");
        assert_eq!(sticky_board_storage_value(false), "0");
        for visible in [true, false] {
            assert_eq!(sticky_board_from_storage(Some(sticky_board_storage_value(visible))), visible);
        }
    }

    #[test]
    fn small_mouse_movement_is_still_a_click() {
        assert!(!drag_should_start(0.0, 0.0));
        assert!(!drag_should_start(3.0, 0.0));
        assert!(!drag_should_start(0.0, -3.9));
        assert!(!drag_should_start(2.0, 2.0)); // 斜めで約 2.8px
    }

    #[test]
    fn moving_mouse_a_few_pixels_starts_drag() {
        assert!(drag_should_start(0.0, 4.0));
        assert!(drag_should_start(0.0, -4.0));
        assert!(drag_should_start(4.0, 0.0));
        assert!(drag_should_start(-3.0, 3.0)); // 斜めで約 4.2px
        assert!(drag_should_start(0.0, 120.0));
    }

    #[test]
    fn context_menu_opens_at_the_cursor() {
        assert_eq!(context_menu_position(100.0, 200.0, 160.0, 220.0, 1280.0, 800.0), (100.0, 200.0));
        // ちょうど右端・下端に収まる時も動かさない
        assert_eq!(context_menu_position(1120.0, 580.0, 160.0, 220.0, 1280.0, 800.0), (1120.0, 580.0));
    }

    #[test]
    fn context_menu_shifts_left_at_right_edge() {
        assert_eq!(context_menu_position(1250.0, 200.0, 160.0, 220.0, 1280.0, 800.0), (1120.0, 200.0));
    }

    #[test]
    fn context_menu_shifts_up_at_bottom_edge() {
        assert_eq!(context_menu_position(100.0, 790.0, 160.0, 220.0, 1280.0, 800.0), (100.0, 580.0));
        // 右下の角では両方寄せる
        assert_eq!(context_menu_position(1270.0, 790.0, 160.0, 220.0, 1280.0, 800.0), (1120.0, 580.0));
    }

    #[test]
    fn context_menu_larger_than_viewport_sticks_to_top_left() {
        assert_eq!(context_menu_position(50.0, 60.0, 400.0, 300.0, 300.0, 200.0), (0.0, 0.0));
    }

    #[test]
    fn edges_cannot_go_further() {
        assert_eq!(target(3, 0, -100.0), 0);
        assert_eq!(target(3, 2, 100.0), 2);
        assert_eq!(target(1, 0, 100.0), 0);
        assert_eq!(drag_target_index(&[], 0, 0.0, 0.0), 0);
    }
}
