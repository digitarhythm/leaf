# ローカルファイルのプロジェクト所属 仕様

- 状態: **実装済み・動作確認中（2026-12-19）**。cargo test 209 件成功、wasm の警告 0
- 関連: `docs/PROJECT_FEATURE_SPEC.md`（「guid を持たないシートはプロジェクトへ追加できない」を本仕様で一部変更）、`docs/PROJECT_WORKSPACE_SPEC.md`、`docs/SWITCHER_SPLIT_OPEN_CLOSED_SPEC.md`

## 1. 要望

| 項目 | 内容 |
|---|---|
| 追加 | ローカルファイルも、リモートシートと同じように**開いた時に現在のプロジェクトへ追加**する |
| 復元（追加したマシン） | Leaf を開いた時のプロジェクトの復元で、リモートシートと同じように開く |
| 復元（他のマシン） | 追加したマシン以外では復元しない（そのマシンには対象ファイルが無いため） |
| ファイルが無い | ローカルに対象ファイルが無いマシンでは復元しない |

## 2. 決めたこと（レビューで確認する）

| 項目 | 決定 | 理由 |
|---|---|---|
| 対象 | **デスクトップ版（Tauri）**で開いたローカルファイル（パスが分かるもの） | Web 版はファイルのパスが取れず、次回起動時に開き直せない。Web 版の動きは今のまま |
| 保存先 | プロジェクトの設定ファイル（Drive の `.leaf_projects.json`）。プロジェクトごとに「マシン ID とファイルのパス」を持つ | プロジェクトと一緒に保存する。他のマシンの分は読み飛ばし、消さずに残す |
| マシン ID | 初めて使う時に UUID を作り、そのマシンの localStorage（`leaf_machine_id`）に保存する | アカウントをまたいでも同じマシンは同じ ID |
| 表示されるプロジェクト | 開いた時のプロジェクトのタブにだけ出す（リモートシートと同じ）。今は全プロジェクトに出ている | 「プロジェクトに追加」と同じ動きにする |
| タブを閉じた時 | **リモートシートと同じくプロジェクトに残す**（「閉じている」にする）。起動時の復元では開いているものだけを開く | ユーザー回答（2026-12-19） |
| 閉じたものを開き直す | Alt+R の下段（閉じているシート）の末尾に、このマシンの分を出す。選ぶとファイルを読み込んで開く | リモートシートと同じ |
| プロジェクトから外す | プロジェクトダイアログ（Alt+P）の右側のシート一覧に、このマシンの分をリモートシートの後に並べ、「×」で外す | ユーザー回答（2026-12-19） |
| ファイルが無かった時（追加したマシン） | 起動時の復元では開かずに、プロジェクトには残す。Alt+R から開こうとした時は「ファイルが見つかりません」を出す | 外付けディスクなど、後でまた使える場合があるため。不要ならプロジェクトダイアログで外す |
| 同じファイルが既に開いている | 2 つ目のタブは作らず、そのタブを使う（パスが同じ、またはパスの無い同名のローカルタブ） | 二重に開かない |

- 補足: ファイルのパス（ユーザー名を含むことがある）は、ご自身の Google Drive のアプリ専用領域に保存される。

## 3. 動きの流れ

```mermaid
sequenceDiagram
  participant U as ユーザー
  participant A as app.rs
  participant S as ProjectStore
  participant D as Drive（.leaf_projects.json）
  U->>A: ローカルファイルを開く（デスクトップ版）
  A->>S: add_local_file(プロジェクト, マシン ID, パス)
  S-->>A: Some(true)
  A->>D: 保存
  U->>A: タブを閉じる
  A->>S: set_local_file_open(…, false)（プロジェクトには残る）
  A->>D: 保存
  U->>A: Alt+R の下段から選ぶ
  A->>S: add_local_file（開いている状態に戻す）
  U->>A: Alt+P で「×」
  A->>S: remove_local_file(プロジェクト, マシン ID, パス)
  A->>D: 保存
  Note over A: 次に Leaf を開いた時
  A->>S: local_files_to_restore(プロジェクト, マシン ID)
  S-->>A: このマシンの開いていた分だけ
  A->>A: ファイルがあれば開く（無ければ開かない）
```

```mermaid
flowchart LR
  A[起動時の復元] --> B{このマシンの分?}
  B -- いいえ --> X[開かない・設定は残す]
  B -- はい --> C{ファイルがある?}
  C -- いいえ --> X
  C -- はい --> D{同じファイルのタブがある?}
  D -- はい --> E[そのタブを使う]
  D -- いいえ --> F[新しいタブで開く]
```

## 4. データ

`Project` に追加する。

```rust
/// このプロジェクトに追加したローカルファイル（追加した順）。
/// 他のマシンの分も消さずに持つ。空なら JSON に書かない（以前の版でもそのまま読める）
#[serde(default, skip_serializing_if = "Vec::is_empty")]
pub local_files: Vec<LocalFile>,

pub struct LocalFile {
    /// 追加したマシンの ID
    pub machine_id: String,
    /// ファイルの絶対パス
    pub path: String,
    /// タブとして開いているか（起動時の復元は開いているものだけ）
    pub open: bool,
}
```

### 4.1 関数（`ProjectStore`）

| 関数 | 規則 |
|---|---|
| `add_local_file(project_id, machine_id, path, now) -> Option<bool>` | 開いた時に呼ぶ。無ければ末尾に「開いている」で追加、閉じていれば「開いている」にして `Some(true)`。既に開いている・パスが空なら `Some(false)`。プロジェクトが無ければ `None`。変わった時だけ `updated_at` を更新 |
| `set_local_file_open(project_id, machine_id, path, open, now) -> Option<bool>` | タブを閉じた時（`open = false`）に呼ぶ。変わったら `Some(true)`、変わらない・入っていなければ `Some(false)`、プロジェクトが無ければ `None` |
| `remove_local_file(project_id, machine_id, path, now) -> Option<bool>` | Alt+P の「×」。外したら `Some(true)`、無ければ `Some(false)`、プロジェクトが無ければ `None`。他のマシンの分は外さない |
| `local_files_for(project_id, machine_id) -> Vec<String>` | そのマシンの分のパス（開いている・閉じているの両方）を追加した順で返す。プロジェクトが無ければ空。Alt+P・Alt+R で使う |
| `local_files_to_restore(project_id, machine_id) -> Vec<String>` | そのマシンの分のうち開いているもの（起動時の復元で使う） |

- `prune_missing_sheets`（Drive に無くなったシートの整理）はローカルファイルに触れない

### 4.2 同じファイルのタブ探し（`tabs.rs`）

| 関数 | 規則 |
|---|---|
| `find_local_tab(tabs, path) -> Option<String>` | `tabs` は開いているローカルタブ（ID、ファイル名、パス）。パスが同じタブを優先し、無ければパスの無い同名のタブ（再起動でパスを失ったもの）。どちらも無ければ `None` |
| `closed_local_paths(paths, tabs) -> Vec<String>` | `paths` のうち、タブで開いていないもの（`find_local_tab` と同じ規則）。Alt+R の下段に出す |
| `file_name_of(path) -> &str` | パスからファイル名（`/` と `\` のどちらの区切りでも） |

### 4.3 Alt+R の一覧（`project_sheet_switcher.rs`）

| 関数・型 | 規則 |
|---|---|
| `SwitcherItemKind::ClosedLocalFile` | 閉じているローカルファイル。バッジは付けず、上段の件数（`open_count`）に入れない |
| `SwitcherSelection::LoadLocal { path }` | 選んだ時の動作。ファイルを読み込んで開き、プロジェクトでは「開いている」に戻す |
| `with_closed_local_files(items, paths)` | `build_switcher_items` の結果の末尾（閉じているリモートシートの後）に、渡された順で足す。表示名はファイル名 |

### 4.4 プロジェクトダイアログ（Alt+P）

- 右側のシート一覧で、リモートシートの後に、このマシンのローカルファイルを並べる（§4.5 の「ローカル」の印＋拡張子の印。本文の代わりにファイル名とパス）
- 「×」で `remove_local_file`。そのプロジェクトのタブで開いていれば閉じる（2026-12-20 変更。docs/CLOSE_TABS_ON_PROJECT_REMOVE_SPEC.md）
- シートの件数・「シートがありません」の判定は、このマシンのローカルファイルも数に入れる

### 4.5 置き場所の印（「ローカル」「リモート」）

2026-12-19 追加（ユーザー要望）。Alt+R・Alt+P の各シートに、リモートシートかローカルファイルかを示す印を出す。

- 見た目: 文字を**角丸の四角い枠**で囲む（枠と文字は同じ色、背景は塗らない）。ローカルはオレンジ（orange-400）、リモートは Leaf のグリーン（green-500。2026-12-20 変更、ユーザー要望）
- 文言: i18n `sheet_source_local`（「ローカル」）、`sheet_source_remote`（「リモート」）。9 言語
- Alt+R: 各カードの**シートタイトルの右**
- Alt+P: 右側のシート一覧の各カードの**ヘッダー部の左端**（今の拡張子の印の左）
- 出さないもの: ターミナル、未保存の新規シート（まだどちらでもないため）

| シート | 印 |
|---|---|
| 開いている・閉じているリモートシート | リモート |
| 開いている・閉じているローカルファイル（Web 版で開いたローカルファイルも含む） | ローカル |
| 未保存の新規シート・ターミナル | なし |

| 関数・型 | 規則 |
|---|---|
| `SheetSource { Remote, Local }` | 置き場所。`i18n_key()` で表示名のキー |
| `sheet_source(guid, is_local) -> Option<SheetSource>` | ローカルなら Local、guid があれば Remote、どちらでもなければ None |
| `SwitcherItem.source` | Alt+R の各項目の印。`OpenSheetInput.is_local`（ローカルのタブか）を足して判定する |

## 5. テスト（先に追加）

`src/project.rs`

| テスト | 内容 |
|---|---|
| `local_files_are_added_per_machine_in_order` | 追加した順に並び、マシンごとに分かれる。`updated_at` を更新 |
| `closed_local_files_stay_but_are_not_restored` | 閉じても残り、復元の対象から外れる。開き直すと戻る。他のマシンの分は復元しない |
| `adding_same_local_file_twice_is_unchanged` | 同じマシン・同じパスは `Some(false)`。空のパスも追加しない |
| `local_file_for_unknown_project_is_none` | 無いプロジェクトは `None`、`local_files_for` は空 |
| `removing_local_file_keeps_other_machines` | 外すのはそのマシンの分だけ。無ければ `Some(false)` |
| `local_files_are_kept_per_project` | プロジェクト A に追加しても B には出ない |
| `local_files_are_saved_only_when_present` | 無ければ JSON に書かない。以前の JSON も読め、往復で変わらない（他のマシンの分も残る） |
| `pruning_missing_sheets_keeps_local_files` | Drive のシート整理でローカルファイルは消えない |

`src/tabs.rs`

| テスト | 内容 |
|---|---|
| `local_tab_with_same_path_is_found` | パスが同じタブを返す |
| `local_tab_without_path_is_matched_by_name` | パスが同じタブが無ければ、パスの無い同名のタブを返す。パスの違う同名タブは返さない |
| `no_matching_local_tab_is_none` | 一致が無ければ `None` |
| `closed_local_paths_skip_open_tabs` | タブで開いているもの（パスが同じ・パスを失った同名）を除く |
| `file_name_is_taken_from_either_separator` | `/`・`\` のどちらでもファイル名を取り出す |

`src/components/project_sheet_switcher.rs`

| テスト | 内容 |
|---|---|
| `closed_local_files_go_last_and_open_from_their_path` | 閉じているリモートシートの後に並び、表示名はファイル名、選ぶと `LoadLocal`。上段の件数に入らず、バッジも付かない |
| `sheet_source_is_local_remote_or_none` | ローカル → Local、guid あり → Remote、どちらでもない → None |
| `sheet_source_labels_use_i18n_keys` | 表示名のキー |
| `every_sheet_item_carries_its_source` | ターミナル・未保存は印なし、開いている／閉じているリモートはリモート、ローカルはローカル |

`src/i18n.rs`

| テスト | 内容 |
|---|---|
| `sheet_source_labels_are_translated` | 9 言語で訳があり、日本語は「ローカル」「リモート」 |

画面の動き（開いた時の追加、閉じた時の削除、起動時の復元、表示するプロジェクト）は §6 で確認する。

## 6. 動作確認項目（実装後）

- [ ] デスクトップ版でローカルファイルを開くと、現在のプロジェクトのタブにだけ出る
- [ ] Leaf を終了して開き直すと、そのローカルファイルがプロジェクトのタブとして復元される
- [ ] 別のマシンで同じプロジェクトを開いても、そのローカルファイルは出ない（設定は消えない）
- [ ] ファイルを移動・削除してから開き直すと、そのファイルは開かれない（エラーにならない）
- [ ] タブを閉じても Alt+R の下段に出て、そこから開ける。閉じたまま Leaf を開き直すとタブには復元されない
- [ ] Alt+P の右側の一覧にこのマシンのローカルファイルが出て、「×」で外せる。外すと Alt+R にも出ない
- [ ] ファイルを消してから Alt+R で選ぶと「ファイルが見つかりません」が出る
- [ ] Web 版でローカルファイルを開いた時の動きは今までどおり（印は「ローカル」）
- [ ] Alt+R の各シートのタイトルの右、Alt+P の各シートのヘッダーの左端に、角丸の枠で「ローカル」（オレンジ）「リモート」（グリーン）が出る。ターミナル・未保存の新規シートには出ない
