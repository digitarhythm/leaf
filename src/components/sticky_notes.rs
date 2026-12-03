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

/// 付箋の地の色・文字色・黒い枠（作成・編集と貼り付け後で揃える）
const NOTE_STYLE: &str = "background-color: #fef08a; color: #3f3a1c; border: 1px solid #000000;";
/// 付箋 1 枚の幅（作成時の 40 文字分 + 左右の余白）。
/// 貼り付けて畳んでいる時も、中身はこの幅のまま並べて左側だけを見せる
/// （右側は折り返さずに隠す）
const NOTE_WIDTH: &str = "width: calc(40ch + 1.5rem);";
/// 右端の付箋専用の列の中身の幅: 付箋の見える幅（作成時の半分）+ 左の余白（0.5rem）。
/// 付箋の右端はコンテンツエリアの右端に揃えるので右の余白は無い。
/// ch は列に指定した文字の大きさ（text-sm の等幅）で決まる
const BOARD_INNER_WIDTH: &str = "calc((40ch + 1.5rem) / 2 + 0.5rem)";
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

    // 編集時の縦位置: 付箋の上端を、右端に貼り付いているクリックしたメモの上端に揃える。
    // それで付箋の下がブラウザの外へ出る時は、付箋の下端をそのメモの下端に揃える。
    // 付箋の実際の高さを測る必要があるため、描画直後（画面に出る前）に位置を決める
    {
        let body_ref = body_ref.clone();
        let note_ref = note_ref.clone();
        let anchor = props.anchor;
        let collapsed_shape = collapsed_shape.clone();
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
                let _ = note.set_attribute("style", &format!("{}transition: none; {}", NOTE_STYLE, shape));
                *collapsed_shape.borrow_mut() = Some(shape);
                // 最初の状態を確定させてからアニメーションを始める
                let _ = note.offset_height();
                let _ = note.set_attribute(
                    "style",
                    &format!(
                        "{}transition: transform {ms}ms ease-out, clip-path {ms}ms ease-out; transform: none; clip-path: inset(0px 0px 0px 0px);",
                        NOTE_STYLE,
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
                            NOTE_STYLE,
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
                <div ref={note_ref} class={classes!("rounded-sm", "shadow-2xl", "p-3", props.anchor.is_none().then_some("-rotate-1"))} style={NOTE_STYLE}>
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
    /// 列を出すか（Alt+Shift+K）。メモが無い時も出さない。
    /// 出す／隠す時は幅を開け閉めするアニメーションにする
    pub visible: bool,
    /// メモがクリックされた（編集用の付箋を開く）。2 つ目はそのメモの画面上の位置
    pub on_open: Callback<(StickyNote, NoteRect)>,
    /// つまみで並べ替えた（メモの ID、移動後の位置）。場所が変わった時だけ呼ぶ
    pub on_move: Callback<(String, usize)>,
    /// 付箋の編集中。列の外をクリックしても、のぞき表示を閉じない
    /// （そのクリックは編集を終えるためのもの）
    #[prop_or_default]
    pub hold_open: bool,
}

/// 隠している時に見せておく、列の左端の幅（ここにマウスが入るとのぞき表示する）
const BOARD_PEEK_EDGE: &str = "8px";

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
    /// 放した直後の並び（ID 順）。保存された並びが props で届くまでは、これで表示する
    order: Option<Vec<String>>,
    /// 並べ替えの直後に、放した位置でのクリックで編集が開かないようにする
    suppress_click: bool,
}

/// 列の中身の座標でのポインタの縦位置
fn content_y(board: &web_sys::Element, client_y: f64) -> f64 {
    client_y - board.get_bounding_client_rect().top() + board.scroll_top() as f64
}

#[function_component(StickyNoteBoard)]
pub fn sticky_note_board(props: &StickyNoteBoardProps) -> Html {
    let board_ref = use_node_ref();
    let state: std::rc::Rc<std::cell::RefCell<BoardState>> = use_mut_ref(BoardState::default);
    let redraw = use_force_update();
    // のぞき表示（隠している時に左端へマウスが入って一時的に出している）
    let peeking = use_state(|| false);

    // Alt+Shift+K で出したら、のぞき表示はやめる（出している間はこの動きをしない）
    {
        let peeking = peeking.clone();
        use_effect_with(props.visible, move |visible| {
            if *visible {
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
        let active = *peeking && !props.visible;
        use_effect_with(active, move |active| {
            let listener = active.then(|| {
                gloo::events::EventListener::new_with_options(
                    &gloo::utils::document(),
                    "mousedown",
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
                        if !inside {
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
            if state.borrow().order.is_some() {
                state.borrow_mut().order = None;
                redraw.force_update();
            }
            || ()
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

    let has_notes = !props.notes.is_empty();
    let pinned = props.visible && has_notes;
    let peek_open = !props.visible && has_notes && *peeking;
    let full_width = format!("calc({} + 2px)", BOARD_INNER_WIDTH);
    // 横に並ぶ場所の幅: 出している時は列の幅（その分コンテンツエリアが狭くなる）、
    // 隠している時は左端の 8px だけ、メモが無い時は 0
    let slot_width = if pinned {
        full_width.clone()
    } else if has_notes {
        BOARD_PEEK_EDGE.to_string()
    } else {
        "0px".to_string()
    };
    // 列そのものの幅: のぞき表示の時はコンテンツエリアの上に重ねて広げる（エディタの幅は変えない）
    let panel_width = if pinned || peek_open { full_width } else { slot_width.clone() };
    let slot_style = format!(
        "width: {}; transition: width {ms}ms ease-out;",
        slot_width,
        ms = BOARD_TOGGLE_MS
    );
    let panel_style = format!(
        "{}width: {}; border-width: {}; transition: width {ms}ms ease-out, border-width {ms}ms ease-out;",
        BOARD_BORDER,
        panel_width,
        if has_notes { "2px 0 2px 2px" } else { "0" },
        ms = BOARD_TOGGLE_MS
    );
    let on_enter = {
        let peeking = peeking.clone();
        let visible = props.visible;
        Callback::from(move |_: MouseEvent| {
            if !visible {
                peeking.set(true);
            }
        })
    };

    html! {
        // コンテンツエリアの右端の付箋専用の列（docs/STICKY_NOTES_SPEC.md §3.2）。
        // 呼び出し側でエディタ等と横に並べるので、列の分だけコンテンツエリアが狭くなる。
        // Alt+Shift+K で隠している時は左端の 8px だけを見せ、そこにマウスが入ったら
        // コンテンツエリアの上に重ねて一時的に出す（§3.5）
        <div class="relative flex-shrink-0" style={slot_style}>
        <div ref={board_ref.clone()}
             onmouseenter={on_enter}
             class={classes!("absolute", "top-0", "right-0", "bottom-0", "z-40", "overflow-x-hidden", "overscroll-contain", "custom-scrollbar", "bg-gray-900", "font-mono", "text-sm",
                             if pinned || peek_open { "overflow-y-auto" } else { "overflow-y-hidden" },
                             peek_open.then_some("shadow-2xl"))}
             style={panel_style}>
            // 付箋の右端はコンテンツエリアの右端に揃える（右の余白なし）
            <div class="flex flex-col gap-2 py-2 pl-2" style={format!("width: {};", BOARD_INNER_WIDTH)}>
                { for displayed.iter().enumerate().map(|(i, note)| {
                    let open = {
                        let on_open = props.on_open.clone();
                        let note = note.clone();
                        let state = state.clone();
                        Callback::from(move |e: MouseEvent| {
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
                            let Ok(list) = board.query_selector_all("[data-leaf-sticky-note]") else { return };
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
                            let Some(from) = order.iter().position(|x| x == &id) else { return };
                            let mut st = state.borrow_mut();
                            st.order = Some(order);
                            st.drag = Some(Drag {
                                id: id.clone(),
                                from,
                                slots,
                                start_y: content_y(&board, e.client_y() as f64),
                                dy: 0.0,
                                target: from,
                                dropping: false,
                            });
                            drop(st);
                            redraw.force_update();
                        })
                    };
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
                        None => (String::new(), false),
                    };
                    html! {
                        // 見える幅は列の幅（作成時の半分）。中身は 40 文字幅のまま並べて左側だけを見せる
                        <div
                            key={note.id.clone()}
                            data-leaf-sticky-note="true"
                            data-leaf-sticky-id={note.id.clone()}
                            onclick={open}
                            class={classes!("relative", "cursor-pointer", "rounded-sm", "overflow-hidden", "w-full", "hover:shadow-xl", "transition-shadow", "select-none",
                                            if lifted { "shadow-2xl" } else { "shadow-lg" })}
                            style={format!("{}{}", NOTE_STYLE, motion)}
                        >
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
                            <div class="p-3 box-border" style={NOTE_WIDTH}>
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
        </div>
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
    fn edges_cannot_go_further() {
        assert_eq!(target(3, 0, -100.0), 0);
        assert_eq!(target(3, 2, 100.0), 2);
        assert_eq!(target(1, 0, 100.0), 0);
        assert_eq!(drag_target_index(&[], 0, 0.0, 0.0), 0);
    }
}
