//! プロジェクト機能のデータモデル。
//!
//! Google ドライブのアプリケーションフォルダに置く `.leaf_projects.json` の
//! 内容そのものを表す。UI と Drive アクセスから切り離した純粋なロジックのみを持ち、
//! `cargo test`（ネイティブ）で検証できるようにしてある。
//!
//! GUID の採番と現在時刻は副作用（JS 依存）になるため、呼び出し側から引数で受け取る。

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// Drive 上の設定ファイル名。先頭がドットのためシート一覧には現れない。
pub const PROJECTS_FILE_NAME: &str = ".leaf_projects.json";

/// デフォルトプロジェクトの ID。
/// 起動時に必ず開かれ、閉じる・削除・改名ができない特別なプロジェクト。
/// 名前は表示時に i18n で解決するため、設定ファイルには保存しない。
pub const DEFAULT_PROJECT_ID: &str = "__default__";

const SCHEMA_VERSION: u32 = 1;

fn default_version() -> u32 {
    SCHEMA_VERSION
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// プロジェクトの GUID（シートと同じく GUID で管理する）
    pub id: String,
    /// プロジェクト名。ストア内でユニーク。
    pub name: String,
    /// 自由記述のメモ。一覧でプロジェクト名の下に表示する。ユニーク制約は無い。
    #[serde(default)]
    pub memo: String,
    /// 所属シートの `Sheet.guid`。追加順を保持し、タブを開く順序になる。
    #[serde(default)]
    pub sheets: Vec<String>,
    /// タブとして開いている所属シートの guid。
    ///
    /// 設定ファイルに保存し、プロジェクトを開いた時や起動時の復元では
    /// ここに入っているシートだけを Drive から読み込む（端末をまたいで同じになる）。
    /// 旧形式のファイルには無いため、欠けていれば空として読む。
    #[serde(default)]
    pub open_sheets: Vec<String>,
    /// 付箋メモ（貼り付けた順。docs/STICKY_NOTES_SPEC.md）。
    /// 旧形式のファイルには無いため、欠けていれば空として読む。
    #[serde(default)]
    pub sticky_notes: Vec<StickyNote>,
    /// このプロジェクトに追加したローカルファイル（追加した順。docs/PROJECT_LOCAL_FILES_SPEC.md）。
    /// 他のマシンの分も消さずに持つ。空なら JSON に書かない（以前の版でもそのまま読める）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub local_files: Vec<LocalFile>,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub updated_at: u64,
}

/// 画面の右端に貼り付ける付箋メモ 1 枚
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StickyNote {
    /// メモの GUID（呼び出し側で採番）
    pub id: String,
    /// 本文。前後の空白や改行も削らずにそのまま保存する
    pub text: String,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub updated_at: u64,
    /// 付箋の色（`STICKY_COLORS` のキー）。None は既定の黄色（右スワイプで選ぶ、§3.9）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// プロジェクトに追加したローカルファイル 1 件（デスクトップ版のみ）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalFile {
    /// 追加したマシンの ID（そのマシンの localStorage `leaf_machine_id`）
    pub machine_id: String,
    /// ファイルの絶対パス
    pub path: String,
    /// タブとして開いているか。起動時の復元では開いているものだけを開く
    /// （閉じたものは Alt+R の下段から開き直せる）
    #[serde(default)]
    pub open: bool,
}

/// `update_sticky_note` の結果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteUpdate {
    /// 本文が変わった（保存が必要）
    Updated,
    /// 同じ本文だった（保存不要）
    Unchanged,
    /// 空白だけになったので削除した（保存が必要）
    Deleted,
}

impl Project {
    /// デフォルトプロジェクトかどうか
    pub fn is_default(&self) -> bool {
        self.id == DEFAULT_PROJECT_ID
    }

    /// 所属シートのうち、まだタブとして開かれていない guid を登録順で返す。
    ///
    /// 起動時にプロジェクトを復元する際、既に開いているタブはそのまま活かし、
    /// 他の端末で追加されたシートだけを後から開くために使う。
    pub fn missing_sheets(&self, open_guids: &HashSet<String>) -> Vec<String> {
        let mut seen = HashSet::new();
        self.sheets
            .iter()
            .filter(|guid| !open_guids.contains(*guid))
            // 同じ guid が二重に登録されていても 1 回だけ返す
            .filter(|guid| seen.insert((*guid).clone()))
            .cloned()
            .collect()
    }

    /// 復元で開くべき guid を `sheets` の登録順で返す。
    /// `open_sheets` に残っていても所属から外れている guid は無視する。
    pub fn open_sheets_to_restore(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        self.sheets
            .iter()
            .filter(|guid| self.open_sheets.iter().any(|open| open == *guid))
            // 同じ guid が二重に登録されていても 1 回だけ返す
            .filter(|guid| seen.insert((*guid).clone()))
            .cloned()
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectStore {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub projects: Vec<Project>,
    /// guid → 本文プレビュー（先頭 20 行）の**キャッシュ**。
    ///
    /// Drive 上のファイル名は `{guid}.{拡張子}` で内容が分からないため、
    /// シート選択ダイアログが取得済みの本文から先頭 20 行を控えておき、
    /// プロジェクトダイアログの一覧表示に使う。正本はあくまで `sheets` の guid で、
    /// ここが欠けていても機能に影響はない。
    #[serde(default)]
    pub previews: BTreeMap<String, String>,
    /// guid → 拡張子（小文字、ドット無し。例: "md"）の**キャッシュ**。
    ///
    /// 未オープンのシートを Alt+R の一覧で拡張子に応じて描画するために使う。
    /// 古い設定ファイルには無いので、足りない分は Drive の一覧から補う
    /// （docs/PREVIEW_THUMBNAIL_RENDERING_SPEC.md §4）。
    #[serde(default)]
    pub extensions: BTreeMap<String, String>,
}

impl Default for ProjectStore {
    fn default() -> Self {
        Self { version: SCHEMA_VERSION, projects: Vec::new(), previews: BTreeMap::new(), extensions: BTreeMap::new() }
    }
}

/// 本文から一覧表示用のプレビュー（先頭 20 行）を作る。
/// 行数だけでなく 1 行の長さも抑え、設定ファイルが肥大化しないようにする。
pub fn preview_from_content(content: &str) -> String {
    const MAX_LINES: usize = 20;
    const MAX_CHARS_PER_LINE: usize = 80;
    content
        .lines()
        .take(MAX_LINES)
        .map(|line| line.chars().take(MAX_CHARS_PER_LINE).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end()
        .to_string()
}

/// ファイル名から拡張子（小文字、ドット無し）を取り出す。
/// 拡張子が無い・末尾がドット・先頭のドットだけ（`.env`）の場合は None。
pub fn extension_from_name(name: &str) -> Option<String> {
    match name.rfind('.') {
        Some(pos) if pos > 0 && pos + 1 < name.len() => Some(name[pos + 1..].to_lowercase()),
        _ => None,
    }
}

/// プロジェクト名の検証エラー
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameError {
    /// 空文字または空白のみ
    Empty,
    /// 既存プロジェクトと重複
    Duplicate,
}

impl NameError {
    /// 表示用メッセージの i18n キー
    pub fn i18n_key(self) -> &'static str {
        match self {
            NameError::Empty => "project_name_empty",
            NameError::Duplicate => "project_name_duplicate",
        }
    }
}

/// 名前の同一性判定に使う正規化。前後の空白のみを除去する。
/// 大文字小文字は区別するため、`Project` と `project` は別のプロジェクトとして共存できる。
fn normalize(name: &str) -> String {
    name.trim().to_string()
}

impl ProjectStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// JSON から復元する。壊れている場合はデータ消失を避けるためエラーにせず空として扱う。
    pub fn from_json(json: &str) -> Self {
        serde_json::from_str(json).unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{\"version\":1,\"projects\":[]}".to_string())
    }

    pub fn find(&self, id: &str) -> Option<&Project> {
        self.projects.iter().find(|p| p.id == id)
    }

    fn find_mut(&mut self, id: &str) -> Option<&mut Project> {
        self.projects.iter_mut().find(|p| p.id == id)
    }

    /// プロジェクト名を検証し、保存に使う正規化済み（trim 済み）の名前を返す。
    /// `exclude_id` に指定したプロジェクトは重複判定から除外する（改名時に自分自身を許すため）。
    pub fn validate_name(&self, name: &str, exclude_id: Option<&str>) -> Result<String, NameError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(NameError::Empty);
        }
        let key = normalize(trimmed);
        let duplicated = self
            .projects
            .iter()
            .filter(|p| Some(p.id.as_str()) != exclude_id)
            .any(|p| normalize(&p.name) == key);
        if duplicated {
            return Err(NameError::Duplicate);
        }
        Ok(trimmed.to_string())
    }

    /// プロジェクトを追加する。`id` と `now` は呼び出し側が生成して渡す。
    pub fn add(&mut self, name: &str, memo: &str, id: &str, now: u64) -> Result<Project, NameError> {
        let name = self.validate_name(name, None)?;
        let project = Project {
            id: id.to_string(),
            name,
            memo: memo.trim().to_string(),
            sheets: Vec::new(),
            open_sheets: Vec::new(),
            sticky_notes: Vec::new(),
            local_files: Vec::new(),
            created_at: now,
            updated_at: now,
        };
        self.projects.push(project.clone());
        Ok(project)
    }

    /// プロジェクト名とメモを更新する。存在しない ID の場合は何もせず Ok を返す。
    /// デフォルトプロジェクトは改名できない（名前は i18n で解決するため）。
    pub fn update(&mut self, id: &str, new_name: &str, memo: &str, now: u64) -> Result<(), NameError> {
        if id == DEFAULT_PROJECT_ID {
            return Ok(());
        }
        let name = self.validate_name(new_name, Some(id))?;
        if let Some(project) = self.find_mut(id) {
            project.name = name;
            project.memo = memo.trim().to_string();
            project.updated_at = now;
        }
        Ok(())
    }

    /// デフォルトプロジェクトが無ければ作成する。作成した場合のみ true。
    /// 名前は表示時に i18n で解決するため空のままにしておく。
    pub fn ensure_default(&mut self, now: u64) -> bool {
        if self.find(DEFAULT_PROJECT_ID).is_some() {
            return false;
        }
        self.projects.insert(
            0,
            Project {
                id: DEFAULT_PROJECT_ID.to_string(),
                name: String::new(),
                memo: String::new(),
                sheets: Vec::new(),
                open_sheets: Vec::new(),
                sticky_notes: Vec::new(),
                local_files: Vec::new(),
                created_at: now,
                updated_at: now,
            },
        );
        true
    }

    /// プロジェクトを削除する。削除した場合のみ true。シート本体には影響しない。
    /// デフォルトプロジェクトは削除できない。
    pub fn remove(&mut self, id: &str) -> bool {
        if id == DEFAULT_PROJECT_ID {
            return false;
        }
        let before = self.projects.len();
        self.projects.retain(|p| p.id != id);
        self.projects.len() != before
    }

    pub fn contains_sheet(&self, project_id: &str, sheet_guid: &str) -> bool {
        self.find(project_id)
            .map(|p| p.sheets.iter().any(|s| s == sheet_guid))
            .unwrap_or(false)
    }

    /// シートの所属を切り替える。追加したら `Some(true)`、外したら `Some(false)`、
    /// プロジェクトが見つからなければ `None`。
    pub fn toggle_sheet(&mut self, project_id: &str, sheet_guid: &str, now: u64) -> Option<bool> {
        let project = self.find_mut(project_id)?;
        if let Some(pos) = project.sheets.iter().position(|s| s == sheet_guid) {
            project.sheets.remove(pos);
            // 所属から外れたシートは「開いている」状態も持てない
            project.open_sheets.retain(|s| s != sheet_guid);
            project.updated_at = now;
            Some(false)
        } else {
            project.sheets.push(sheet_guid.to_string());
            project.updated_at = now;
            Some(true)
        }
    }

    /// シートをプロジェクトから外す。外した場合のみ true。
    pub fn remove_sheet(&mut self, project_id: &str, sheet_guid: &str, now: u64) -> bool {
        match self.find_mut(project_id) {
            Some(project) => {
                let before = project.sheets.len();
                project.sheets.retain(|s| s != sheet_guid);
                let changed = project.sheets.len() != before;
                if changed {
                    // 所属から外れたシートは「開いている」状態も持てない
                    project.open_sheets.retain(|s| s != sheet_guid);
                    project.updated_at = now;
                }
                changed
            }
            None => false,
        }
    }

    /// シートを「開いている」状態にする／外す。
    ///
    /// 変化があれば `Some(true)`、無ければ `Some(false)`、プロジェクトが無ければ `None`。
    /// `open = true` は所属シートにしか付けない（所属していない guid は無視する）。
    /// 変化があった時だけ `updated_at` を更新する。
    ///
    pub fn set_sheet_open(&mut self, project_id: &str, sheet_guid: &str, open: bool, now: u64) -> Option<bool> {
        let project = self.find_mut(project_id)?;
        let changed = if open {
            let is_member = project.sheets.iter().any(|s| s == sheet_guid);
            let already = project.open_sheets.iter().any(|s| s == sheet_guid);
            if is_member && !already {
                project.open_sheets.push(sheet_guid.to_string());
                true
            } else {
                false
            }
        } else {
            let before = project.open_sheets.len();
            project.open_sheets.retain(|s| s != sheet_guid);
            project.open_sheets.len() != before
        };
        if changed {
            project.updated_at = now;
        }
        Some(changed)
    }

    /// 本文プレビューのキャッシュを更新する。
    /// 空文字は無視する（古いプレビューを空で潰さないため）。
    /// 内容が変わっていない場合は false を返し、無駄な保存を避ける。
    pub fn set_sheet_preview(&mut self, sheet_guid: &str, content: &str) -> bool {
        let preview = preview_from_content(content);
        if preview.trim().is_empty() {
            return false;
        }
        if self.previews.get(sheet_guid) == Some(&preview) {
            return false;
        }
        self.previews.insert(sheet_guid.to_string(), preview);
        true
    }

    /// 拡張子のキャッシュを更新する。`name` はシートの表示名（`{guid}.{拡張子}`）。
    /// 拡張子が取れない場合と、既に同じ値の場合は false を返す（無駄な保存を避ける）。
    pub fn set_sheet_extension(&mut self, sheet_guid: &str, name: &str) -> bool {
        let Some(ext) = extension_from_name(name) else {
            return false;
        };
        if self.extensions.get(sheet_guid) == Some(&ext) {
            return false;
        }
        self.extensions.insert(sheet_guid.to_string(), ext);
        true
    }

    /// いずれかのプロジェクトに所属していて、拡張子が未記録の guid（登録順、重複無し）
    pub fn guids_missing_extension(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        self.projects
            .iter()
            .flat_map(|p| p.sheets.iter())
            .filter(|guid| !self.extensions.contains_key(*guid))
            .filter(|guid| seen.insert((*guid).clone()))
            .cloned()
            .collect()
    }

    /// 未記録の guid だけ `names`（guid → 表示名）から拡張子を補う。記録済みは上書きしない。
    /// 1 件でも補えたら true。
    pub fn fill_missing_extensions(&mut self, names: &BTreeMap<String, String>) -> bool {
        let mut changed = false;
        for guid in self.guids_missing_extension() {
            if let Some(name) = names.get(&guid) {
                if self.set_sheet_extension(&guid, name) {
                    changed = true;
                }
            }
        }
        changed
    }

    /// 付箋メモを末尾に追加する。本文が空白だけなら追加せず `Some(false)`。
    /// プロジェクトが無ければ None。プロジェクトの `updated_at` は変えない
    /// （プロジェクト一覧の並びに影響させないため）。
    pub fn add_sticky_note(&mut self, project_id: &str, note_id: &str, text: &str, now: u64) -> Option<bool> {
        let project = self.find_mut(project_id)?;
        if text.trim().is_empty() {
            return Some(false);
        }
        project.sticky_notes.push(StickyNote {
            id: note_id.to_string(),
            text: text.to_string(),
            created_at: now,
            updated_at: now,
            color: None,
        });
        Some(true)
    }

    /// 付箋メモの本文を更新する。空白だけになったら削除する。
    /// プロジェクトかメモが無ければ None。
    pub fn update_sticky_note(&mut self, project_id: &str, note_id: &str, text: &str, now: u64) -> Option<NoteUpdate> {
        let project = self.find_mut(project_id)?;
        let index = project.sticky_notes.iter().position(|n| n.id == note_id)?;
        if text.trim().is_empty() {
            project.sticky_notes.remove(index);
            return Some(NoteUpdate::Deleted);
        }
        let note = &mut project.sticky_notes[index];
        if note.text == text {
            return Some(NoteUpdate::Unchanged);
        }
        note.text = text.to_string();
        note.updated_at = now;
        Some(NoteUpdate::Updated)
    }

    /// 付箋メモの並びを変える（つまみを掴んで上下に入れ替えた結果）。
    /// `to` は移動後の位置（0 始まり）。末尾より後ろを指したら末尾へ。
    /// 動いたら `Some(true)`、同じ位置なら `Some(false)`、プロジェクトかメモが無ければ `None`。
    /// プロジェクトの `updated_at` は変えない（docs/STICKY_NOTES_SPEC.md §3.6）
    pub fn move_sticky_note(&mut self, project_id: &str, note_id: &str, to: usize) -> Option<bool> {
        let project = self.find_mut(project_id)?;
        let from = project.sticky_notes.iter().position(|n| n.id == note_id)?;
        let to = to.min(project.sticky_notes.len() - 1);
        if from == to {
            return Some(false);
        }
        let note = project.sticky_notes.remove(from);
        project.sticky_notes.insert(to, note);
        Some(true)
    }

    /// 付箋メモを削除し、元の位置とメモを返す（左スワイプでの削除。「戻す」で使う）。
    /// プロジェクトかメモが無ければ `None`。プロジェクトの `updated_at` は変えない（§3.8）
    pub fn remove_sticky_note(&mut self, project_id: &str, note_id: &str) -> Option<(usize, StickyNote)> {
        let project = self.find_mut(project_id)?;
        let index = project.sticky_notes.iter().position(|n| n.id == note_id)?;
        Some((index, project.sticky_notes.remove(index)))
    }

    /// 付箋メモの色を変える（右スワイプの色選択、§3.9）。None は既定の黄色。
    /// 変わったら `Some(true)`（メモの `updated_at` を `now` に）、同じなら `Some(false)`、
    /// プロジェクトかメモが無ければ `None`。プロジェクトの `updated_at` は変えない
    pub fn set_sticky_note_color(&mut self, project_id: &str, note_id: &str, color: Option<&str>, now: u64) -> Option<bool> {
        let project = self.find_mut(project_id)?;
        let note = project.sticky_notes.iter_mut().find(|n| n.id == note_id)?;
        if note.color.as_deref() == color {
            return Some(false);
        }
        note.color = color.map(str::to_string);
        note.updated_at = now;
        Some(true)
    }

    /// 削除した付箋メモを元の位置に戻す（「戻す」）。位置が末尾より後ろなら末尾へ。
    /// 戻したら true。プロジェクトが無い時と、同じ ID のメモが既にある時は false
    pub fn restore_sticky_note(&mut self, project_id: &str, index: usize, note: StickyNote) -> bool {
        let Some(project) = self.find_mut(project_id) else { return false };
        if project.sticky_notes.iter().any(|n| n.id == note.id) {
            return false;
        }
        let index = index.min(project.sticky_notes.len());
        project.sticky_notes.insert(index, note);
        true
    }

    /// ローカルファイルを開いた時に、プロジェクトへ「開いている」状態で追加する
    /// （docs/PROJECT_LOCAL_FILES_SPEC.md §4.1）。
    /// 新しく追加した・閉じていたものを開いている状態にしたら `Some(true)`、
    /// 既に開いている状態で入っている／パスが空なら `Some(false)`、プロジェクトが無ければ `None`。
    /// 変わった時だけ `updated_at` を更新する
    pub fn add_local_file(&mut self, project_id: &str, machine_id: &str, path: &str, now: u64) -> Option<bool> {
        let project = self.find_mut(project_id)?;
        if path.is_empty() {
            return Some(false);
        }
        match project.local_files.iter_mut().find(|f| f.machine_id == machine_id && f.path == path) {
            Some(file) if file.open => return Some(false),
            Some(file) => file.open = true,
            None => project.local_files.push(LocalFile {
                machine_id: machine_id.to_string(),
                path: path.to_string(),
                open: true,
            }),
        }
        project.updated_at = now;
        Some(true)
    }

    /// ローカルファイルをプロジェクトから外す。他のマシンの分は外さない。
    /// 外したら `Some(true)`、無ければ `Some(false)`、プロジェクトが無ければ `None`
    pub fn remove_local_file(&mut self, project_id: &str, machine_id: &str, path: &str, now: u64) -> Option<bool> {
        let project = self.find_mut(project_id)?;
        let before = project.local_files.len();
        project.local_files.retain(|f| !(f.machine_id == machine_id && f.path == path));
        let changed = project.local_files.len() != before;
        if changed {
            project.updated_at = now;
        }
        Some(changed)
    }

    /// ローカルファイルを「開いている」／「閉じている」にする（タブを閉じた時など）。
    /// 変わったら `Some(true)`、変わらない・入っていなければ `Some(false)`、プロジェクトが無ければ `None`
    pub fn set_local_file_open(&mut self, project_id: &str, machine_id: &str, path: &str, open: bool, now: u64) -> Option<bool> {
        let project = self.find_mut(project_id)?;
        match project.local_files.iter_mut().find(|f| f.machine_id == machine_id && f.path == path) {
            Some(file) if file.open != open => {
                file.open = open;
                project.updated_at = now;
                Some(true)
            }
            _ => Some(false),
        }
    }

    /// そのマシンで追加したローカルファイルのパス（開いている・閉じているの両方、追加した順）。
    /// プロジェクトが無ければ空
    pub fn local_files_for(&self, project_id: &str, machine_id: &str) -> Vec<String> {
        self.find(project_id)
            .map(|p| p.local_files.iter().filter(|f| f.machine_id == machine_id).map(|f| f.path.clone()).collect())
            .unwrap_or_default()
    }

    /// 起動時の復元で開くパス（そのマシンの分のうち開いているもの、追加した順）
    pub fn local_files_to_restore(&self, project_id: &str, machine_id: &str) -> Vec<String> {
        self.find(project_id)
            .map(|p| {
                p.local_files
                    .iter()
                    .filter(|f| f.machine_id == machine_id && f.open)
                    .map(|f| f.path.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// そのシートが所属している全プロジェクト
    pub fn projects_for_sheet(&self, sheet_guid: &str) -> Vec<&Project> {
        self.projects
            .iter()
            .filter(|p| p.sheets.iter().any(|s| s == sheet_guid))
            .collect()
    }

    /// Drive 上に存在しなくなったシートを全プロジェクトから取り除く。
    /// 変更があった場合のみ true（呼び出し側が保存要否を判断できるようにする）。
    pub fn prune_missing_sheets(&mut self, existing: &HashSet<String>, now: u64) -> bool {
        let mut changed = false;
        for project in self.projects.iter_mut() {
            let before = project.sheets.len();
            project.sheets.retain(|s| existing.contains(s));
            let before_open = project.open_sheets.len();
            project.open_sheets.retain(|s| existing.contains(s));
            if project.sheets.len() != before || project.open_sheets.len() != before_open {
                project.updated_at = now;
                changed = true;
            }
        }
        // どのプロジェクトからも参照されなくなったプレビューキャッシュを捨てる
        let referenced: HashSet<&String> =
            self.projects.iter().flat_map(|p| p.sheets.iter()).collect();
        let before_previews = self.previews.len();
        self.previews.retain(|guid, _| referenced.contains(guid));
        if self.previews.len() != before_previews {
            changed = true;
        }
        let before_extensions = self.extensions.len();
        self.extensions.retain(|guid, _| referenced.contains(guid));
        if self.extensions.len() != before_extensions {
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_750_000_000_000;
    const T1: u64 = 1_750_000_001_000;

    fn store_with(names: &[(&str, &str)]) -> ProjectStore {
        let mut store = ProjectStore::new();
        for (id, name) in names {
            store.add(name, "", id, T0).expect("setup add should succeed");
        }
        store
    }

    #[test]
    fn json_round_trip_preserves_memo() {
        let mut store = ProjectStore::new();
        store.add("Alpha", "次期リリース用", "id-1", T0).unwrap();

        let restored = ProjectStore::from_json(&store.to_json());
        assert_eq!(restored.find("id-1").unwrap().memo, "次期リリース用");
    }

    #[test]
    fn add_registers_project_with_given_id() {
        let mut store = ProjectStore::new();
        let project = store.add("Alpha", "", "id-1", T0).unwrap();

        assert_eq!(project.id, "id-1");
        assert_eq!(project.name, "Alpha");
        assert!(project.sheets.is_empty());
        assert_eq!(project.created_at, T0);
        assert_eq!(store.projects.len(), 1);
    }


    #[test]
    fn ensure_default_creates_it_only_once() {
        let mut store = ProjectStore::new();
        assert!(store.ensure_default(T0), "無ければ作成する");
        assert!(store.find(DEFAULT_PROJECT_ID).is_some());
        assert!(!store.ensure_default(T1), "既にあれば何もしない");
        assert_eq!(store.projects.len(), 1);
    }

    #[test]
    fn default_project_is_first_in_the_list() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        store.ensure_default(T0);
        assert_eq!(store.projects[0].id, DEFAULT_PROJECT_ID);
    }

    #[test]
    fn default_project_cannot_be_removed() {
        let mut store = ProjectStore::new();
        store.ensure_default(T0);
        assert!(!store.remove(DEFAULT_PROJECT_ID));
        assert!(store.find(DEFAULT_PROJECT_ID).is_some());
    }

    #[test]
    fn default_project_cannot_be_renamed() {
        let mut store = ProjectStore::new();
        store.ensure_default(T0);
        assert!(store.update(DEFAULT_PROJECT_ID, "勝手な名前", "メモ", T1).is_ok());
        let project = store.find(DEFAULT_PROJECT_ID).unwrap();
        assert_eq!(project.name, "", "名前は空のまま（表示時に i18n で解決する）");
        assert_eq!(project.memo, "", "メモも変わらない");
    }

    #[test]
    fn is_default_matches_only_the_default_id() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        store.ensure_default(T0);
        assert!(store.find(DEFAULT_PROJECT_ID).unwrap().is_default());
        assert!(!store.find("id-1").unwrap().is_default());
    }

    #[test]
    fn default_project_can_hold_sheets_like_any_other() {
        let mut store = ProjectStore::new();
        store.ensure_default(T0);
        assert_eq!(store.toggle_sheet(DEFAULT_PROJECT_ID, "guid-a", T1), Some(true));
        assert!(store.contains_sheet(DEFAULT_PROJECT_ID, "guid-a"));
    }

    #[test]
    fn add_stores_memo() {
        let mut store = ProjectStore::new();
        let project = store.add("Alpha", "  次期リリース用  ", "id-1", T0).unwrap();

        assert_eq!(project.memo, "次期リリース用", "前後の空白は除去される");
        assert_eq!(store.find("id-1").unwrap().memo, "次期リリース用");
    }

    #[test]
    fn memo_is_optional_and_has_no_unique_constraint() {
        let mut store = ProjectStore::new();
        assert!(store.add("Alpha", "", "id-1", T0).is_ok());
        // メモが同じでも名前が違えば作成できる
        assert!(store.add("Beta", "同じメモ", "id-2", T0).is_ok());
        assert!(store.add("Gamma", "同じメモ", "id-3", T0).is_ok());
        assert_eq!(store.find("id-1").unwrap().memo, "");
    }

    #[test]
    fn update_changes_name_and_memo_together() {
        let mut store = ProjectStore::new();
        store.add("Alpha", "旧メモ", "id-1", T0).unwrap();

        assert!(store.update("id-1", "Beta", "新メモ", T1).is_ok());
        let project = store.find("id-1").unwrap();
        assert_eq!(project.name, "Beta");
        assert_eq!(project.memo, "新メモ");
        assert_eq!(project.updated_at, T1);
    }

    #[test]
    fn update_can_clear_memo() {
        let mut store = ProjectStore::new();
        store.add("Alpha", "旧メモ", "id-1", T0).unwrap();

        assert!(store.update("id-1", "Alpha", "", T1).is_ok());
        assert_eq!(store.find("id-1").unwrap().memo, "");
    }

    #[test]
    fn memo_defaults_to_empty_when_absent_in_json() {
        let json = r#"{ "projects": [ { "id": "id-1", "name": "Alpha" } ] }"#;
        let store = ProjectStore::from_json(json);
        assert_eq!(store.find("id-1").unwrap().memo, "");
    }

    #[test]
    fn add_rejects_empty_name() {
        let mut store = ProjectStore::new();
        assert_eq!(store.add("", "", "id-1", T0), Err(NameError::Empty));
        assert_eq!(store.add("   ", "", "id-2", T0), Err(NameError::Empty));
        assert!(store.projects.is_empty());
    }

    #[test]
    fn add_rejects_duplicate_name() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        assert_eq!(store.add("Alpha", "", "id-2", T0), Err(NameError::Duplicate));
        assert_eq!(store.projects.len(), 1);
    }

    #[test]
    fn duplicate_check_is_case_sensitive() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        // 大文字小文字が違えば別のプロジェクトとして共存できる
        assert!(store.add("alpha", "", "id-2", T0).is_ok());
        assert!(store.add("ALPHA", "", "id-3", T0).is_ok());
        assert_eq!(store.projects.len(), 3);
        // 完全一致のみ重複
        assert_eq!(store.add("Alpha", "", "id-4", T0), Err(NameError::Duplicate));
    }

    #[test]
    fn name_is_trimmed_and_duplicate_check_ignores_surrounding_spaces() {
        let mut store = ProjectStore::new();
        let project = store.add("  Alpha  ", "", "id-1", T0).unwrap();
        assert_eq!(project.name, "Alpha", "保存時に前後の空白は除去される");
        assert_eq!(store.add(" Alpha ", "", "id-2", T0), Err(NameError::Duplicate));
        // 空白を除いても別名なら追加できる
        assert!(store.add(" alpha ", "", "id-3", T0).is_ok());
    }

    #[test]
    fn rename_updates_name_and_timestamp() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        assert!(store.update("id-1", "Beta", "", T1).is_ok());

        let project = store.find("id-1").unwrap();
        assert_eq!(project.name, "Beta");
        assert_eq!(project.updated_at, T1);
        assert_eq!(project.created_at, T0, "作成日時は変わらない");
    }

    #[test]
    fn rename_to_own_current_name_is_allowed() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        assert!(store.update("id-1", "Alpha", "", T1).is_ok());
        // 大文字小文字だけを変える改名（Alpha → ALPHA）もできる
        assert!(store.update("id-1", "ALPHA", "", T1).is_ok());
        assert_eq!(store.find("id-1").unwrap().name, "ALPHA");
    }

    #[test]
    fn rename_rejects_other_projects_name() {
        let mut store = store_with(&[("id-1", "Alpha"), ("id-2", "Beta")]);
        assert_eq!(store.update("id-2", "Alpha", "", T1), Err(NameError::Duplicate));
        assert_eq!(store.find("id-2").unwrap().name, "Beta");
    }

    #[test]
    fn remove_deletes_only_the_target() {
        let mut store = store_with(&[("id-1", "Alpha"), ("id-2", "Beta")]);

        assert!(store.remove("id-1"));
        assert!(store.find("id-1").is_none());
        assert!(store.find("id-2").is_some());
        // 存在しない ID では false
        assert!(!store.remove("id-unknown"));
    }

    #[test]
    fn toggle_sheet_adds_then_removes() {
        let mut store = store_with(&[("id-1", "Alpha")]);

        assert_eq!(store.toggle_sheet("id-1", "guid-a", T1), Some(true));
        assert!(store.contains_sheet("id-1", "guid-a"));

        assert_eq!(store.toggle_sheet("id-1", "guid-a", T1), Some(false));
        assert!(!store.contains_sheet("id-1", "guid-a"));
    }

    #[test]
    fn toggle_sheet_returns_none_for_unknown_project() {
        let mut store = ProjectStore::new();
        assert_eq!(store.toggle_sheet("id-unknown", "guid-a", T1), None);
    }

    #[test]
    fn sheets_keep_insertion_order_without_duplicates() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        store.toggle_sheet("id-1", "guid-a", T1);
        store.toggle_sheet("id-1", "guid-b", T1);
        store.toggle_sheet("id-1", "guid-c", T1);
        // 既に所属しているシートを再度トグルすると外れるだけで、重複登録はされない
        store.toggle_sheet("id-1", "guid-b", T1);
        store.toggle_sheet("id-1", "guid-b", T1);

        assert_eq!(store.find("id-1").unwrap().sheets, vec!["guid-a", "guid-c", "guid-b"]);
    }

    fn guids(list: &[&str]) -> HashSet<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn missing_sheets_returns_only_unopened_in_registration_order() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        for g in ["guid-a", "guid-b", "guid-c"] {
            store.toggle_sheet("id-1", g, T0);
        }
        let project = store.find("id-1").unwrap();

        // 何も開いていなければ登録順どおり全部
        assert_eq!(
            project.missing_sheets(&guids(&[])),
            vec!["guid-a", "guid-b", "guid-c"]
        );
        // 一部だけ開いている場合は残りだけを登録順で
        assert_eq!(project.missing_sheets(&guids(&["guid-b"])), vec!["guid-a", "guid-c"]);
        // 全部開いていれば空
        assert!(project.missing_sheets(&guids(&["guid-a", "guid-b", "guid-c"])).is_empty());
    }

    #[test]
    fn missing_sheets_ignores_open_sheets_outside_the_project() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        store.toggle_sheet("id-1", "guid-a", T0);
        let project = store.find("id-1").unwrap();

        // プロジェクトに属さないシートが開かれていても影響しない
        assert_eq!(project.missing_sheets(&guids(&["guid-other"])), vec!["guid-a"]);
    }

    #[test]
    fn missing_sheets_of_empty_project_is_empty() {
        let store = store_with(&[("id-1", "Alpha")]);
        assert!(store.find("id-1").unwrap().missing_sheets(&guids(&[])).is_empty());
    }

    #[test]
    fn remove_sheet_detaches_without_touching_others() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        store.toggle_sheet("id-1", "guid-a", T0);
        store.toggle_sheet("id-1", "guid-b", T0);

        assert!(store.remove_sheet("id-1", "guid-a", T1));
        assert_eq!(store.find("id-1").unwrap().sheets, vec!["guid-b"]);
        // 所属していないシートでは false
        assert!(!store.remove_sheet("id-1", "guid-a", T1));
    }

    #[test]
    fn projects_for_sheet_returns_every_owner() {
        let mut store = store_with(&[("id-1", "Alpha"), ("id-2", "Beta"), ("id-3", "Gamma")]);
        store.toggle_sheet("id-1", "guid-a", T0);
        store.toggle_sheet("id-3", "guid-a", T0);
        store.toggle_sheet("id-2", "guid-b", T0);

        let owners: Vec<&str> = store
            .projects_for_sheet("guid-a")
            .iter()
            .map(|p| p.id.as_str())
            .collect();
        assert_eq!(owners, vec!["id-1", "id-3"]);
        assert!(store.projects_for_sheet("guid-unknown").is_empty());
    }

    #[test]
    fn prune_missing_sheets_keeps_only_existing_guids() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        store.toggle_sheet("id-1", "guid-a", T0);
        store.toggle_sheet("id-1", "guid-gone", T0);
        store.toggle_sheet("id-1", "guid-b", T0);

        let existing: HashSet<String> =
            ["guid-a", "guid-b"].iter().map(|s| s.to_string()).collect();

        assert!(store.prune_missing_sheets(&existing, T1));
        assert_eq!(store.find("id-1").unwrap().sheets, vec!["guid-a", "guid-b"]);
        // 変化が無ければ false（無駄な保存を避ける）
        assert!(!store.prune_missing_sheets(&existing, T1));
    }

    #[test]
    fn preview_keeps_only_first_twenty_lines() {
        let content: String = (1..=25).map(|i| format!("{}行目", i)).collect::<Vec<_>>().join("\n");
        let expected: String = (1..=20).map(|i| format!("{}行目", i)).collect::<Vec<_>>().join("\n");
        assert_eq!(preview_from_content(&content), expected);
    }

    // --- 拡張子の記録（docs/PREVIEW_THUMBNAIL_RENDERING_SPEC.md §4） ---

    #[test]
    fn extension_is_taken_from_name_in_lower_case() {
        assert_eq!(extension_from_name("abc.MD").as_deref(), Some("md"));
        assert_eq!(extension_from_name("a.b.rs").as_deref(), Some("rs"));
    }

    #[test]
    fn name_without_extension_has_no_extension() {
        assert_eq!(extension_from_name("abc"), None);
        assert_eq!(extension_from_name("abc."), None);
        assert_eq!(extension_from_name(".env"), None);
        assert_eq!(extension_from_name(""), None);
    }

    #[test]
    fn set_sheet_extension_reports_changes_only() {
        let mut store = ProjectStore::new();
        assert!(store.set_sheet_extension("guid-a", "guid-a.md"));
        assert_eq!(store.extensions.get("guid-a").map(|s| s.as_str()), Some("md"));
        // 同じ値なら保存不要
        assert!(!store.set_sheet_extension("guid-a", "guid-a.MD"));
        assert!(store.set_sheet_extension("guid-a", "guid-a.txt"));
        // 拡張子が取れない名前では記録も上書きもしない
        assert!(!store.set_sheet_extension("guid-a", "guid-a"));
        assert_eq!(store.extensions.get("guid-a").map(|s| s.as_str()), Some("txt"));
        assert!(!store.set_sheet_extension("guid-b", "guid-b"));
        assert_eq!(store.extensions.get("guid-b"), None);
    }

    #[test]
    fn guids_missing_extension_lists_unrecorded_project_sheets() {
        let mut store = store_with(&[("id-1", "Alpha"), ("id-2", "Beta")]);
        store.toggle_sheet("id-1", "guid-a", T0);
        store.toggle_sheet("id-1", "guid-b", T0);
        store.toggle_sheet("id-2", "guid-c", T0);
        // 別プロジェクトにも所属している guid は 1 回だけ
        store.toggle_sheet("id-2", "guid-a", T0);
        store.set_sheet_extension("guid-b", "guid-b.md");
        // どのプロジェクトにも所属していない guid は対象外
        store.set_sheet_preview("guid-x", "所属外");

        assert_eq!(store.guids_missing_extension(), vec!["guid-a", "guid-c"]);
    }

    #[test]
    fn fill_missing_extensions_does_not_overwrite_recorded() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        store.toggle_sheet("id-1", "guid-a", T0);
        store.toggle_sheet("id-1", "guid-b", T0);
        store.set_sheet_extension("guid-a", "guid-a.md");

        let names: BTreeMap<String, String> = [
            ("guid-a", "guid-a.txt"),
            ("guid-b", "guid-b.rs"),
        ]
        .iter()
        .map(|(g, n)| (g.to_string(), n.to_string()))
        .collect();
        assert!(store.fill_missing_extensions(&names));
        assert_eq!(store.extensions.get("guid-a").map(|s| s.as_str()), Some("md"));
        assert_eq!(store.extensions.get("guid-b").map(|s| s.as_str()), Some("rs"));
        // 補うものが無ければ false（無駄な保存を避ける）
        assert!(!store.fill_missing_extensions(&names));
    }

    #[test]
    fn prune_drops_extensions_no_longer_referenced() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        store.toggle_sheet("id-1", "guid-a", T0);
        store.toggle_sheet("id-1", "guid-gone", T0);
        store.set_sheet_extension("guid-a", "guid-a.md");
        store.set_sheet_extension("guid-gone", "guid-gone.md");

        let existing: HashSet<String> = ["guid-a"].iter().map(|s| s.to_string()).collect();
        assert!(store.prune_missing_sheets(&existing, T1));

        assert_eq!(store.extensions.get("guid-a").map(|s| s.as_str()), Some("md"));
        assert_eq!(store.extensions.get("guid-gone"), None);
    }

    #[test]
    fn store_without_extensions_field_still_loads() {
        let json = r##"{
            "version": 2,
            "projects": [
                { "id": "id-1", "name": "Alpha", "sheets": ["guid-a"] }
            ],
            "previews": { "guid-a": "本文" }
        }"##;
        let store = ProjectStore::from_json(json);
        assert_eq!(store.find("id-1").unwrap().sheets, vec!["guid-a"]);
        assert!(store.extensions.is_empty());
        assert_eq!(store.guids_missing_extension(), vec!["guid-a"]);
    }

    #[test]
    fn preview_truncates_long_lines() {
        let long = "あ".repeat(200);
        let preview = preview_from_content(&long);
        assert_eq!(preview.chars().count(), 80, "1行あたり80文字で打ち切る");
    }

    #[test]
    fn preview_of_short_content_is_kept_as_is() {
        assert_eq!(preview_from_content("ひとこと"), "ひとこと");
        assert_eq!(preview_from_content(""), "");
        // 末尾の空行は落とすが、行内の空行は保持する
        assert_eq!(preview_from_content("a\n\nb\n\n\n\n"), "a\n\nb");
    }

    #[test]
    fn preview_cache_stores_and_reads_back() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        store.toggle_sheet("id-1", "guid-a", T0);

        assert!(store.set_sheet_preview("guid-a", "会議メモ\n・議題\n・決定事項"));
        assert_eq!(store.previews.get("guid-a").map(|s| s.as_str()), Some("会議メモ\n・議題\n・決定事項"));
        assert_eq!(store.previews.get("guid-unknown"), None);
    }

    #[test]
    fn unchanged_preview_reports_no_change() {
        let mut store = ProjectStore::new();
        assert!(store.set_sheet_preview("guid-a", "同じ内容"));
        // 2回目は変化がないので保存不要
        assert!(!store.set_sheet_preview("guid-a", "同じ内容"));
        assert!(store.set_sheet_preview("guid-a", "違う内容"));
    }

    #[test]
    fn empty_preview_does_not_overwrite_cache() {
        let mut store = ProjectStore::new();
        store.set_sheet_preview("guid-a", "本文あり");
        // 空の本文で既存のプレビューを潰さない（読み込み前の空データ対策）
        assert!(!store.set_sheet_preview("guid-a", "   \n \n"));
        assert_eq!(store.previews.get("guid-a").map(|s| s.as_str()), Some("本文あり"));
    }

    #[test]
    fn prune_drops_previews_no_longer_referenced() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        store.toggle_sheet("id-1", "guid-a", T0);
        store.toggle_sheet("id-1", "guid-gone", T0);
        store.set_sheet_preview("guid-a", "残る");
        store.set_sheet_preview("guid-gone", "消える");

        let existing: HashSet<String> = ["guid-a"].iter().map(|s| s.to_string()).collect();
        assert!(store.prune_missing_sheets(&existing, T1));

        assert_eq!(store.previews.get("guid-a").map(|s| s.as_str()), Some("残る"));
        assert_eq!(store.previews.get("guid-gone"), None);
    }

    #[test]
    fn json_round_trip_preserves_content() {
        let mut store = store_with(&[("id-1", "Alpha"), ("id-2", "Beta")]);
        store.toggle_sheet("id-1", "guid-a", T1);
        store.set_sheet_preview("guid-a", "会議メモ\n・議題");

        let restored = ProjectStore::from_json(&store.to_json());
        assert_eq!(restored, store);
    }

    #[test]
    fn unknown_fields_are_ignored_for_forward_compatibility() {
        let json = r##"{
            "version": 2,
            "future_flag": true,
            "projects": [
                { "id": "id-1", "name": "Alpha", "sheets": ["guid-a"], "color": "#fff" }
            ]
        }"##;
        let store = ProjectStore::from_json(json);

        assert_eq!(store.projects.len(), 1);
        assert_eq!(store.find("id-1").unwrap().sheets, vec!["guid-a"]);
    }

    #[test]
    fn missing_optional_fields_fall_back_to_defaults() {
        let json = r#"{ "projects": [ { "id": "id-1", "name": "Alpha" } ] }"#;
        let store = ProjectStore::from_json(json);

        let project = store.find("id-1").unwrap();
        assert!(project.sheets.is_empty());
        assert_eq!(project.created_at, 0);
        assert_eq!(store.version, SCHEMA_VERSION);
    }

    #[test]
    fn broken_json_is_treated_as_empty_store() {
        // 壊れたファイルで操作不能にならないよう、空として扱う
        assert!(ProjectStore::from_json("").projects.is_empty());
        assert!(ProjectStore::from_json("{ broken").projects.is_empty());
        assert!(ProjectStore::from_json("[]").projects.is_empty());
    }

    // -----------------------------------------------------------------------
    // 開いているシートの保持（docs/PROJECT_SHEET_ON_DEMAND_SPEC.md §4-2）
    // -----------------------------------------------------------------------

    fn store_with_sheets(id: &str, sheets: &[&str]) -> ProjectStore {
        let mut store = store_with(&[(id, "Alpha")]);
        for guid in sheets {
            store.toggle_sheet(id, guid, T0);
        }
        store
    }

    fn open_sheets_of(store: &ProjectStore, id: &str) -> Vec<String> {
        store.find(id).unwrap().open_sheets.clone()
    }

    // 規則 1
    #[test]
    fn open_sheets_default_to_empty_when_missing_in_json() {
        let json = r#"{ "projects": [ { "id": "id-1", "name": "Alpha", "sheets": ["guid-a"] } ] }"#;
        let store = ProjectStore::from_json(json);
        assert!(open_sheets_of(&store, "id-1").is_empty());
    }

    // 規則 2
    #[test]
    fn set_sheet_open_marks_a_member_sheet_once() {
        let mut store = store_with_sheets("id-1", &["guid-a"]);
        assert_eq!(store.set_sheet_open("id-1", "guid-a", true, T1), Some(true));
        assert_eq!(store.set_sheet_open("id-1", "guid-a", true, T1), Some(false), "二重には付かない");
        assert_eq!(open_sheets_of(&store, "id-1"), vec!["guid-a"]);
    }

    // 規則 3
    #[test]
    fn set_sheet_open_ignores_sheets_not_in_the_project() {
        let mut store = store_with_sheets("id-1", &["guid-a"]);
        assert_eq!(store.set_sheet_open("id-1", "guid-x", true, T1), Some(false));
        assert!(open_sheets_of(&store, "id-1").is_empty());
    }

    // 規則 4
    #[test]
    fn set_sheet_open_false_clears_the_state() {
        let mut store = store_with_sheets("id-1", &["guid-a"]);
        store.set_sheet_open("id-1", "guid-a", true, T0);
        assert_eq!(store.set_sheet_open("id-1", "guid-a", false, T1), Some(true));
        assert!(open_sheets_of(&store, "id-1").is_empty());
        assert_eq!(store.set_sheet_open("id-1", "guid-a", false, T1), Some(false), "無いものを外しても変化なし");
    }

    // 規則 5
    #[test]
    fn set_sheet_open_touches_updated_at_only_on_change() {
        let mut store = store_with_sheets("id-1", &["guid-a"]);
        store.set_sheet_open("id-1", "guid-a", true, T1);
        assert_eq!(store.find("id-1").unwrap().updated_at, T1);
        store.set_sheet_open("id-1", "guid-a", true, T1 + 1);
        assert_eq!(store.find("id-1").unwrap().updated_at, T1, "変化が無ければ更新しない");
    }

    // 規則 2（プロジェクト不在）
    #[test]
    fn set_sheet_open_returns_none_for_unknown_project() {
        let mut store = store_with_sheets("id-1", &["guid-a"]);
        assert_eq!(store.set_sheet_open("nope", "guid-a", true, T1), None);
    }

    // 規則 6
    #[test]
    fn removing_a_sheet_from_the_project_also_clears_its_open_state() {
        let mut store = store_with_sheets("id-1", &["guid-a", "guid-b"]);
        store.set_sheet_open("id-1", "guid-a", true, T0);
        store.set_sheet_open("id-1", "guid-b", true, T0);
        // toggle_sheet で所属を外す
        assert_eq!(store.toggle_sheet("id-1", "guid-a", T1), Some(false));
        assert_eq!(open_sheets_of(&store, "id-1"), vec!["guid-b"]);
        // remove_sheet で所属を外す
        assert!(store.remove_sheet("id-1", "guid-b", T1));
        assert!(open_sheets_of(&store, "id-1").is_empty());
    }

    // 規則 6
    #[test]
    fn pruning_missing_sheets_also_clears_their_open_state() {
        let mut store = store_with_sheets("id-1", &["guid-a", "guid-b"]);
        store.set_sheet_open("id-1", "guid-a", true, T0);
        store.set_sheet_open("id-1", "guid-b", true, T0);
        let existing: HashSet<String> = ["guid-b".to_string()].into_iter().collect();
        assert!(store.prune_missing_sheets(&existing, T1));
        assert_eq!(open_sheets_of(&store, "id-1"), vec!["guid-b"]);
    }

    // 規則 7
    #[test]
    fn open_sheets_to_restore_follows_registration_order_and_skips_stale_entries() {
        let mut store = store_with_sheets("id-1", &["g1", "g2", "g3"]);
        // g3 → g1 の順で開いても、復元は登録順 g1 → g3
        store.set_sheet_open("id-1", "g3", true, T0);
        store.set_sheet_open("id-1", "g1", true, T0);
        // 設定ファイルが手で編集された等で所属に無い guid が混ざっていても無視する
        store.find_mut("id-1").unwrap().open_sheets.push("stale".to_string());
        assert_eq!(store.find("id-1").unwrap().open_sheets_to_restore(), vec!["g1", "g3"]);
    }

    // 規則 8
    #[test]
    fn open_state_round_trips_through_json() {
        let mut store = store_with_sheets("id-1", &["guid-a"]);
        store.set_sheet_open("id-1", "guid-a", true, T0);
        let restored = ProjectStore::from_json(&store.to_json());
        assert_eq!(open_sheets_of(&restored, "id-1"), vec!["guid-a"]);
    }

    // --- 付箋メモ（docs/STICKY_NOTES_SPEC.md §4） ---

    fn note_texts(store: &ProjectStore, project_id: &str) -> Vec<String> {
        store.find(project_id).unwrap().sticky_notes.iter().map(|n| n.text.clone()).collect()
    }

    #[test]
    fn sticky_notes_are_appended_in_order() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        assert_eq!(store.add_sticky_note("id-1", "note-a", "買い物\n牛乳", T0), Some(true));
        assert_eq!(store.add_sticky_note("id-1", "note-b", "電話する", T1), Some(true));

        let notes = &store.find("id-1").unwrap().sticky_notes;
        assert_eq!(notes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), vec!["note-a", "note-b"]);
        assert_eq!(notes[0].text, "買い物\n牛乳");
        assert_eq!(notes[0].created_at, T0);
        assert_eq!(notes[0].updated_at, T0);
        assert_eq!(notes[1].created_at, T1);
    }

    #[test]
    fn blank_sticky_note_is_not_added() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        assert_eq!(store.add_sticky_note("id-1", "n1", "", T0), Some(false));
        assert_eq!(store.add_sticky_note("id-1", "n2", "   ", T0), Some(false));
        assert_eq!(store.add_sticky_note("id-1", "n3", "\n\t \n", T0), Some(false));
        assert!(store.find("id-1").unwrap().sticky_notes.is_empty());
    }

    #[test]
    fn sticky_note_for_unknown_project_is_none() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        assert_eq!(store.add_sticky_note("id-missing", "n1", "本文", T0), None);
    }

    #[test]
    fn sticky_notes_are_kept_per_project() {
        let mut store = store_with(&[("id-1", "Alpha"), ("id-2", "Beta")]);
        store.add_sticky_note("id-1", "n1", "Alpha のメモ", T0);
        assert_eq!(note_texts(&store, "id-1"), vec!["Alpha のメモ"]);
        assert!(store.find("id-2").unwrap().sticky_notes.is_empty());
    }

    #[test]
    fn sticky_note_text_is_kept_as_is() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        store.add_sticky_note("id-1", "n1", "  字下げ\n\n末尾の改行\n", T0);
        assert_eq!(note_texts(&store, "id-1"), vec!["  字下げ\n\n末尾の改行\n"]);
    }

    #[test]
    fn updating_sticky_note_reports_changes() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        store.add_sticky_note("id-1", "n1", "最初", T0);

        assert_eq!(store.update_sticky_note("id-1", "n1", "書き換えた", T1), Some(NoteUpdate::Updated));
        let note = &store.find("id-1").unwrap().sticky_notes[0];
        assert_eq!(note.text, "書き換えた");
        assert_eq!(note.created_at, T0);
        assert_eq!(note.updated_at, T1);

        // 同じ本文なら保存不要
        assert_eq!(store.update_sticky_note("id-1", "n1", "書き換えた", T1 + 1), Some(NoteUpdate::Unchanged));
        assert_eq!(store.find("id-1").unwrap().sticky_notes[0].updated_at, T1);
    }

    #[test]
    fn updating_sticky_note_to_blank_deletes_it() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        store.add_sticky_note("id-1", "n1", "上", T0);
        store.add_sticky_note("id-1", "n2", "真ん中", T0);
        store.add_sticky_note("id-1", "n3", "下", T0);

        assert_eq!(store.update_sticky_note("id-1", "n2", " \n ", T1), Some(NoteUpdate::Deleted));
        // 下のメモが詰まる
        assert_eq!(note_texts(&store, "id-1"), vec!["上", "下"]);
    }

    #[test]
    fn updating_unknown_sticky_note_is_none() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        store.add_sticky_note("id-1", "n1", "本文", T0);
        assert_eq!(store.update_sticky_note("id-1", "n-missing", "x", T1), None);
        assert_eq!(store.update_sticky_note("id-missing", "n1", "x", T1), None);
    }

    #[test]
    fn adding_sticky_note_does_not_touch_project_updated_at() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        let before = store.find("id-1").unwrap().updated_at;
        store.add_sticky_note("id-1", "n1", "本文", T1);
        store.update_sticky_note("id-1", "n1", "変更", T1 + 1);
        assert_eq!(store.find("id-1").unwrap().updated_at, before);
    }

    fn store_with_notes(texts: &[&str]) -> ProjectStore {
        let mut store = store_with(&[("id-1", "Alpha"), ("id-2", "Beta")]);
        for (i, t) in texts.iter().enumerate() {
            store.add_sticky_note("id-1", &format!("n{}", i + 1), t, T0);
        }
        store
    }

    #[test]
    fn moving_sticky_note_down_and_up() {
        let mut store = store_with_notes(&["A", "B", "C", "D"]);
        // A を 3 番目へ
        assert_eq!(store.move_sticky_note("id-1", "n1", 2), Some(true));
        assert_eq!(note_texts(&store, "id-1"), vec!["B", "C", "A", "D"]);
        // D を先頭へ
        assert_eq!(store.move_sticky_note("id-1", "n4", 0), Some(true));
        assert_eq!(note_texts(&store, "id-1"), vec!["D", "B", "C", "A"]);
    }

    #[test]
    fn moving_sticky_note_to_same_place_is_unchanged() {
        let mut store = store_with_notes(&["A", "B", "C"]);
        assert_eq!(store.move_sticky_note("id-1", "n2", 1), Some(false));
        assert_eq!(note_texts(&store, "id-1"), vec!["A", "B", "C"]);
    }

    #[test]
    fn moving_sticky_note_past_the_end_goes_last() {
        let mut store = store_with_notes(&["A", "B", "C"]);
        assert_eq!(store.move_sticky_note("id-1", "n1", 99), Some(true));
        assert_eq!(note_texts(&store, "id-1"), vec!["B", "C", "A"]);
        // 既に末尾なら動かない
        assert_eq!(store.move_sticky_note("id-1", "n1", 99), Some(false));
    }

    #[test]
    fn moving_unknown_sticky_note_is_none() {
        let mut store = store_with_notes(&["A"]);
        assert_eq!(store.move_sticky_note("id-1", "n-missing", 0), None);
        assert_eq!(store.move_sticky_note("id-missing", "n1", 0), None);
        // 別のプロジェクトのメモは動かせない
        assert_eq!(store.move_sticky_note("id-2", "n1", 0), None);
    }

    #[test]
    fn moving_sticky_note_keeps_text_and_project_updated_at() {
        let mut store = store_with_notes(&["A", "B"]);
        let before = store.find("id-1").unwrap().updated_at;
        store.move_sticky_note("id-1", "n1", 1);
        let p = store.find("id-1").unwrap();
        assert_eq!(p.updated_at, before);
        assert_eq!(p.sticky_notes[1].id, "n1");
        assert_eq!(p.sticky_notes[1].text, "A");
        assert_eq!(p.sticky_notes[1].updated_at, T0);
        assert!(store.find("id-2").unwrap().sticky_notes.is_empty());
    }

    #[test]
    fn removing_sticky_note_returns_its_place() {
        let mut store = store_with_notes(&["A", "B", "C"]);
        let (index, note) = store.remove_sticky_note("id-1", "n2").unwrap();
        assert_eq!(index, 1);
        assert_eq!(note.text, "B");
        assert_eq!(note_texts(&store, "id-1"), vec!["A", "C"]);
    }

    #[test]
    fn removing_unknown_sticky_note_is_none() {
        let mut store = store_with_notes(&["A"]);
        assert_eq!(store.remove_sticky_note("id-1", "n-missing"), None);
        assert_eq!(store.remove_sticky_note("id-missing", "n1"), None);
        assert_eq!(store.remove_sticky_note("id-2", "n1"), None);
        assert_eq!(note_texts(&store, "id-1"), vec!["A"]);
    }

    #[test]
    fn restoring_sticky_note_puts_it_back_in_place() {
        let mut store = store_with_notes(&["A", "B", "C"]);
        let (index, note) = store.remove_sticky_note("id-1", "n2").unwrap();
        assert!(store.restore_sticky_note("id-1", index, note));
        assert_eq!(note_texts(&store, "id-1"), vec!["A", "B", "C"]);
        // ID・作成日時もそのまま
        let p = store.find("id-1").unwrap();
        assert_eq!(p.sticky_notes[1].id, "n2");
        assert_eq!(p.sticky_notes[1].created_at, T0);
    }

    #[test]
    fn restoring_past_the_end_goes_last() {
        let mut store = store_with_notes(&["A", "B", "C"]);
        let (_, note) = store.remove_sticky_note("id-1", "n3").unwrap();
        // 削除の後に他のメモも消えて、元の位置が末尾より後ろになった場合
        store.remove_sticky_note("id-1", "n2");
        assert!(store.restore_sticky_note("id-1", 2, note));
        assert_eq!(note_texts(&store, "id-1"), vec!["A", "C"]);
    }

    #[test]
    fn restoring_twice_or_to_unknown_project_is_refused() {
        let mut store = store_with_notes(&["A", "B"]);
        let (index, note) = store.remove_sticky_note("id-1", "n1").unwrap();
        assert!(!store.restore_sticky_note("id-missing", index, note.clone()));
        assert!(store.restore_sticky_note("id-1", index, note.clone()));
        // 「戻す」を二度押しても増えない
        assert!(!store.restore_sticky_note("id-1", index, note));
        assert_eq!(note_texts(&store, "id-1"), vec!["A", "B"]);
    }

    #[test]
    fn removing_and_restoring_keep_project_updated_at() {
        let mut store = store_with_notes(&["A", "B"]);
        let before = store.find("id-1").unwrap().updated_at;
        let (index, note) = store.remove_sticky_note("id-1", "n1").unwrap();
        store.restore_sticky_note("id-1", index, note);
        assert_eq!(store.find("id-1").unwrap().updated_at, before);
    }

    #[test]
    fn setting_sticky_note_color_reports_changes() {
        let mut store = store_with_notes(&["A", "B"]);
        let before = store.find("id-1").unwrap().updated_at;
        assert_eq!(store.set_sticky_note_color("id-1", "n2", Some("pink"), T0 + 5), Some(true));
        let p = store.find("id-1").unwrap();
        assert_eq!(p.sticky_notes[1].color.as_deref(), Some("pink"));
        assert_eq!(p.sticky_notes[1].updated_at, T0 + 5);
        assert_eq!(p.sticky_notes[1].text, "B");
        assert_eq!(p.sticky_notes[0].color, None);
        // プロジェクトの updated_at は変えない
        assert_eq!(p.updated_at, before);
        // 同じ色なら変わらない
        assert_eq!(store.set_sticky_note_color("id-1", "n2", Some("pink"), T0 + 9), Some(false));
        assert_eq!(store.find("id-1").unwrap().sticky_notes[1].updated_at, T0 + 5);
        // None で既定の色に戻す
        assert_eq!(store.set_sticky_note_color("id-1", "n2", None, T0 + 9), Some(true));
        assert_eq!(store.find("id-1").unwrap().sticky_notes[1].color, None);
    }

    #[test]
    fn setting_color_of_unknown_sticky_note_is_none() {
        let mut store = store_with_notes(&["A"]);
        assert_eq!(store.set_sticky_note_color("id-1", "n-missing", Some("pink"), T0), None);
        assert_eq!(store.set_sticky_note_color("id-missing", "n1", Some("pink"), T0), None);
    }

    #[test]
    fn sticky_note_color_is_saved_only_when_set() {
        let mut store = store_with_notes(&["A", "B"]);
        store.set_sticky_note_color("id-1", "n2", Some("blue"), T0);
        let notes = &store.find("id-1").unwrap().sticky_notes;
        // 色の無いメモは color を書かない（古い版でも読める）
        let plain = serde_json::to_string(&notes[0]).unwrap();
        assert!(!plain.contains("color"));
        let colored = serde_json::to_string(&notes[1]).unwrap();
        let back: StickyNote = serde_json::from_str(&colored).unwrap();
        assert_eq!(back.color.as_deref(), Some("blue"));
        // color の無い JSON（以前の版の保存データ）は None で読める
        let old: StickyNote = serde_json::from_str(r#"{"id":"x","text":"t","created_at":1,"updated_at":1}"#).unwrap();
        assert_eq!(old.color, None);
    }

    #[test]
    fn store_without_sticky_notes_still_loads() {
        let json = r##"{
            "version": 1,
            "projects": [
                { "id": "id-1", "name": "Alpha", "sheets": ["guid-a"] }
            ]
        }"##;
        let mut store = ProjectStore::from_json(json);
        assert!(store.find("id-1").unwrap().sticky_notes.is_empty());

        // 往復しても内容が変わらない
        store.add_sticky_note("id-1", "n1", "メモ\n2行目", T0);
        let restored = ProjectStore::from_json(&store.to_json());
        assert_eq!(restored, store);
    }

    // ---- ローカルファイル（docs/PROJECT_LOCAL_FILES_SPEC.md）

    const MAC: &str = "machine-mac";
    const WIN: &str = "machine-win";

    #[test]
    fn local_files_are_added_per_machine_in_order() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        assert_eq!(store.add_local_file("id-1", MAC, "/Users/a/one.txt", T1), Some(true));
        assert_eq!(store.add_local_file("id-1", WIN, "C:\\work\\two.md", T1), Some(true));
        assert_eq!(store.add_local_file("id-1", MAC, "/Users/a/three.md", T1), Some(true));
        assert_eq!(store.local_files_for("id-1", MAC), vec!["/Users/a/one.txt", "/Users/a/three.md"]);
        assert_eq!(store.local_files_for("id-1", WIN), vec!["C:\\work\\two.md"]);
        assert!(store.local_files_for("id-1", "machine-other").is_empty());
        assert_eq!(store.find("id-1").unwrap().updated_at, T1);
    }

    #[test]
    fn closed_local_files_stay_but_are_not_restored() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        store.add_local_file("id-1", MAC, "/Users/a/one.txt", T0);
        store.add_local_file("id-1", MAC, "/Users/a/two.txt", T0);
        // タブを閉じた: プロジェクトには残り、復元では開かない
        assert_eq!(store.set_local_file_open("id-1", MAC, "/Users/a/one.txt", false, T1), Some(true));
        assert_eq!(store.find("id-1").unwrap().updated_at, T1);
        assert_eq!(store.local_files_for("id-1", MAC), vec!["/Users/a/one.txt", "/Users/a/two.txt"]);
        assert_eq!(store.local_files_to_restore("id-1", MAC), vec!["/Users/a/two.txt"]);
        // 同じ状態にしても変わらない。入っていないパスも変わらない
        assert_eq!(store.set_local_file_open("id-1", MAC, "/Users/a/one.txt", false, T1), Some(false));
        assert_eq!(store.set_local_file_open("id-1", MAC, "/Users/a/none.txt", true, T1), Some(false));
        assert_eq!(store.set_local_file_open("nope", MAC, "/Users/a/one.txt", true, T1), None);
        // 開き直すと（Alt+R から、またはファイルを開いて）再び復元の対象になる
        assert_eq!(store.add_local_file("id-1", MAC, "/Users/a/one.txt", T1), Some(true));
        assert_eq!(store.local_files_to_restore("id-1", MAC), vec!["/Users/a/one.txt", "/Users/a/two.txt"]);
        // 他のマシンの分は復元しない
        store.add_local_file("id-1", WIN, "C:\\work\\w.md", T1);
        assert_eq!(store.local_files_to_restore("id-1", MAC), vec!["/Users/a/one.txt", "/Users/a/two.txt"]);
    }

    #[test]
    fn adding_same_local_file_twice_is_unchanged() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        assert_eq!(store.add_local_file("id-1", MAC, "/Users/a/one.txt", T0), Some(true));
        assert_eq!(store.add_local_file("id-1", MAC, "/Users/a/one.txt", T1), Some(false));
        assert_eq!(store.add_local_file("id-1", MAC, "", T1), Some(false));
        assert_eq!(store.local_files_for("id-1", MAC), vec!["/Users/a/one.txt"]);
        // 変わらなければ updated_at もそのまま
        assert_eq!(store.find("id-1").unwrap().updated_at, T0);
    }

    #[test]
    fn local_file_for_unknown_project_is_none() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        assert_eq!(store.add_local_file("nope", MAC, "/Users/a/one.txt", T1), None);
        assert_eq!(store.remove_local_file("nope", MAC, "/Users/a/one.txt", T1), None);
        assert!(store.local_files_for("nope", MAC).is_empty());
    }

    #[test]
    fn removing_local_file_keeps_other_machines() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        store.add_local_file("id-1", MAC, "/shared/same.txt", T0);
        store.add_local_file("id-1", WIN, "/shared/same.txt", T0);
        assert_eq!(store.remove_local_file("id-1", MAC, "/shared/same.txt", T1), Some(true));
        assert!(store.local_files_for("id-1", MAC).is_empty());
        assert_eq!(store.local_files_for("id-1", WIN), vec!["/shared/same.txt"]);
        assert_eq!(store.find("id-1").unwrap().updated_at, T1);
        // もう無いものを外しても変わらない
        assert_eq!(store.remove_local_file("id-1", MAC, "/shared/same.txt", T1), Some(false));
    }

    #[test]
    fn local_files_are_kept_per_project() {
        let mut store = store_with(&[("id-1", "Alpha"), ("id-2", "Beta")]);
        store.add_local_file("id-1", MAC, "/Users/a/one.txt", T1);
        assert_eq!(store.local_files_for("id-1", MAC), vec!["/Users/a/one.txt"]);
        assert!(store.local_files_for("id-2", MAC).is_empty());
    }

    #[test]
    fn local_files_are_saved_only_when_present() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        assert!(!store.to_json().contains("local_files"));
        // 以前の JSON（local_files が無い）も読める
        let old = r##"{ "version": 1, "projects": [ { "id": "id-1", "name": "Alpha", "sheets": [] } ] }"##;
        assert!(ProjectStore::from_json(old).find("id-1").unwrap().local_files.is_empty());
        // 往復しても他のマシンの分を含めて変わらない
        store.add_local_file("id-1", MAC, "/Users/a/one.txt", T1);
        store.add_local_file("id-1", WIN, "C:\\work\\two.md", T1);
        assert!(store.to_json().contains("local_files"));
        assert_eq!(ProjectStore::from_json(&store.to_json()), store);
    }

    #[test]
    fn pruning_missing_sheets_keeps_local_files() {
        let mut store = store_with(&[("id-1", "Alpha")]);
        store.add_local_file("id-1", MAC, "/Users/a/one.txt", T0);
        store.prune_missing_sheets(&HashSet::new(), T1);
        assert_eq!(store.local_files_for("id-1", MAC), vec!["/Users/a/one.txt"]);
    }
}
