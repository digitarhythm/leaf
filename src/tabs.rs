//! タブの振り分けロジック。
//!
//! タブエリアは次の 3 つに分かれる。
//!
//! * 左端に固定される「ターミナル」タブ（ドロップダウン）
//! * その右に固定される「プロジェクト」タブ（ドロップダウン。開いているプロジェクトのシート）
//! * それ以外の通常のシートタブ（ドラッグで並べ替え可能）
//!
//! どのシートがどこに入るかはインデックス演算だけで決まるため、
//! 純粋関数として切り出して単体テストの対象にしている。

use std::collections::HashSet;

/// ターミナルタブの ID 接頭辞
pub const TERMINAL_ID_PREFIX: &str = "__TERM__";

pub fn is_terminal_tab(id: &str) -> bool {
    id.starts_with(TERMINAL_ID_PREFIX)
}

/// Drive 上のファイル名（`{guid}.{拡張子}`）から guid を取り出す
pub fn guid_from_drive_name(name: &str) -> String {
    match name.rfind('.') {
        Some(pos) if pos > 0 => name[..pos].to_string(),
        _ => name.to_string(),
    }
}

/// シートがどのプロジェクト guid に対応するかの候補を返す。
///
/// `Sheet.guid` は開かれた経路によって拡張子が残る場合（`abc.md`）と
/// 残らない場合（`abc`）があるため、`guid` と `title` の双方から
/// 拡張子を除いた値も候補に含めて取りこぼしを防ぐ。
pub fn sheet_project_keys(guid: Option<&str>, title: &str) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(guid) = guid {
        keys.push(guid.to_string());
        keys.push(guid_from_drive_name(guid));
    }
    if !title.is_empty() {
        keys.push(guid_from_drive_name(title));
    }
    keys
}

/// 重複タブ整理の入力となるタブ 1 件
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DedupeEntry {
    pub id: String,
    /// プロジェクト guid 候補（`sheet_project_keys` の結果）
    pub keys: Vec<String>,
    pub drive_id: Option<String>,
    /// 未保存の変更を抱えているか
    pub has_unsaved: bool,
}

/// 同じ Drive 上のファイルを指すかどうかの識別子。
/// 判定できない（未保存の新規シート等）場合は None を返し、重複扱いしない。
fn identity_of(entry: &DedupeEntry) -> Option<String> {
    if let Some(drive_id) = entry.drive_id.as_ref() {
        return Some(format!("drive:{}", drive_id));
    }
    // guid は拡張子の有無で表記が揺れるため、除いた形で揃える
    entry
        .keys
        .iter()
        .map(|k| guid_from_drive_name(k))
        .find(|k| !k.is_empty())
        .map(|k| format!("guid:{}", k))
}

/// 同じシートが複数のタブとして開かれている場合に、閉じてよいタブの ID を返す。
///
/// * 最初の 1 つは必ず残す
/// * 未保存の変更を抱えているタブは、重複していても残す（編集内容を失わないため）
/// * Drive 上に実体が無いシート（未保存の新規シート）は重複扱いしない
pub fn duplicate_tab_ids(entries: &[DedupeEntry]) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut removable = Vec::new();
    for entry in entries {
        let identity = match identity_of(entry) {
            Some(id) => id,
            None => continue,
        };
        if seen.insert(identity) {
            continue; // 最初の 1 つ
        }
        if !entry.has_unsaved {
            removable.push(entry.id.clone());
        }
    }
    removable
}

/// シートの表示名にする本文の先頭行（空でない最初の行、前後の空白を除く）。
/// 本文が空なら None（呼び出し側で「---」などを出す）。
/// リモートシートのファイル名は `{guid}.{拡張子}` で意味が無いため表示に使わない
/// （docs/HIDE_REMOTE_FILE_NAMES_SPEC.md）
pub fn sheet_label(content: &str) -> Option<String> {
    content.lines().map(|l| l.trim()).find(|l| !l.is_empty()).map(|l| l.to_string())
}

/// 開いているローカルタブ 1 件（`find_local_tab` の入力）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalTab {
    pub id: String,
    /// ファイル名
    pub title: String,
    /// ファイルの絶対パス。再起動で失われていれば None
    pub path: Option<String>,
}

/// 復元・追加しようとしているローカルファイルが既にタブで開いていれば、そのタブの ID を返す
/// （docs/PROJECT_LOCAL_FILES_SPEC.md §4.2）。パスが同じタブを優先し、
/// 無ければパスの無い同名のタブ。どちらも無ければ None
pub fn find_local_tab(tabs: &[LocalTab], path: &str) -> Option<String> {
    if let Some(tab) = tabs.iter().find(|t| t.path.as_deref() == Some(path)) {
        return Some(tab.id.clone());
    }
    let name = file_name_of(path);
    tabs.iter().find(|t| t.path.is_none() && t.title == name).map(|t| t.id.clone())
}

/// プロジェクトのローカルファイルのうち、タブで開いていないもの（Alt+R の下段に出す。§4.2）。
/// 開いているかは `find_local_tab` と同じ規則で判定する
pub fn closed_local_paths(paths: &[String], tabs: &[LocalTab]) -> Vec<String> {
    paths.iter().filter(|p| find_local_tab(tabs, p).is_none()).cloned().collect()
}

/// プロジェクトから外す時に見る、開いているタブ 1 件
/// （docs/CLOSE_TABS_ON_PROJECT_REMOVE_SPEC.md §4）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectTab {
    pub id: String,
    /// 実行時の対応表での所属。無ければ None
    pub project_id: Option<String>,
    /// `sheet_project_keys` で得たキー（guid など）
    pub keys: Vec<String>,
    /// ローカルファイルのパス
    pub local_path: Option<String>,
}

/// プロジェクトから外したもの
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveTarget {
    /// リモートシート（guid）
    Sheet(String),
    /// ローカルファイル（パス）
    LocalFile(String),
}

/// プロジェクトから外した時に閉じるタブの ID（タブの並び順）。
/// 規則は docs/CLOSE_TABS_ON_PROJECT_REMOVE_SPEC.md §3.1。
/// `held_by_other_project` は、外したプロジェクト以外にその guid を持つプロジェクトがあるか
pub fn tabs_to_close_on_remove(
    tabs: &[ProjectTab],
    project_id: &str,
    target: &RemoveTarget,
    held_by_other_project: bool,
) -> Vec<String> {
    let in_project = |t: &ProjectTab| t.project_id.as_deref() == Some(project_id);
    tabs.iter()
        .filter(|t| match target {
            RemoveTarget::Sheet(guid) => {
                t.keys.iter().any(|k| k == guid)
                    && (in_project(t) || (t.project_id.is_none() && !held_by_other_project))
            }
            RemoveTarget::LocalFile(path) => t.local_path.as_deref() == Some(path.as_str()) && in_project(t),
        })
        .map(|t| t.id.clone())
        .collect()
}

/// プロジェクトを切り替えた時にアクティブにするターミナル
/// （docs/PROJECT_SWITCH_ACTIVATE_TERMINAL_SPEC.md）。
/// そのプロジェクトのターミナルのうち、前回そのプロジェクトで使っていたもの、
/// 無ければタブの並びで先頭のもの。ターミナルが無ければ None
///
/// * `terminal_ids`: 開いているターミナルのタブ ID（タブの並び順）
/// * `terminal_project`: ターミナルのタブ ID → プロジェクト ID
/// * `last_terminal`: そのプロジェクトで前回アクティブだったターミナル
pub fn terminal_to_activate(
    terminal_ids: &[String],
    terminal_project: &std::collections::HashMap<String, String>,
    project_id: &str,
    last_terminal: Option<&str>,
) -> Option<String> {
    let belongs = |id: &str| terminal_project.get(id).map(|p| p == project_id).unwrap_or(false);
    if let Some(last) = last_terminal {
        if terminal_ids.iter().any(|t| t == last) && belongs(last) {
            return Some(last.to_string());
        }
    }
    terminal_ids.iter().find(|t| belongs(t)).cloned()
}

/// パスからファイル名を取り出す（`/` と `\` のどちらの区切りでも）
pub fn file_name_of(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;


    fn dup(id: &str, guid: Option<&str>, title: &str, drive_id: Option<&str>, unsaved: bool) -> DedupeEntry {
        DedupeEntry {
            id: id.to_string(),
            keys: sheet_project_keys(guid, title),
            drive_id: drive_id.map(|d| d.to_string()),
            has_unsaved: unsaved,
        }
    }

    #[test]
    fn no_duplicates_means_nothing_to_remove() {
        let entries = vec![
            dup("s1", Some("guid-a"), "guid-a.txt", Some("drive-a"), false),
            dup("s2", Some("guid-b"), "guid-b.txt", Some("drive-b"), false),
        ];
        assert!(duplicate_tab_ids(&entries).is_empty());
    }

    #[test]
    fn later_tabs_of_the_same_drive_file_are_removable() {
        let entries = vec![
            dup("s1", Some("guid-a"), "guid-a.txt", Some("drive-a"), false),
            dup("s2", Some("guid-a"), "guid-a.txt", Some("drive-a"), false),
            dup("s3", Some("guid-a"), "guid-a.txt", Some("drive-a"), false),
        ];
        // 最初の 1 つは残す
        assert_eq!(duplicate_tab_ids(&entries), vec!["s2", "s3"]);
    }

    #[test]
    fn duplicates_match_across_guid_extension_forms() {
        // guid に拡張子が残っている経路と残らない経路で開かれた同じシート
        let entries = vec![
            dup("s1", Some("guid-a"), "guid-a.md", None, false),
            dup("s2", Some("guid-a.md"), "guid-a.md", None, false),
        ];
        assert_eq!(duplicate_tab_ids(&entries), vec!["s2"]);
    }

    #[test]
    fn unsaved_duplicates_are_kept() {
        let entries = vec![
            dup("s1", Some("guid-a"), "guid-a.txt", Some("drive-a"), false),
            dup("s2", Some("guid-a"), "guid-a.txt", Some("drive-a"), true),
        ];
        // 編集中の内容を失わないよう、未保存のタブは重複でも残す
        assert!(duplicate_tab_ids(&entries).is_empty());
    }

    #[test]
    fn unsaved_new_sheets_are_never_treated_as_duplicates() {
        // Drive 上に実体が無い新規シートは、何枚あっても重複ではない
        let entries = vec![
            dup("s1", None, "", None, false),
            dup("s2", None, "", None, false),
        ];
        assert!(duplicate_tab_ids(&entries).is_empty());
    }

    #[test]
    fn drive_id_takes_precedence_over_guid() {
        // 同じ guid でも別ファイル（drive_id が違う）なら重複ではない
        let entries = vec![
            dup("s1", Some("guid-a"), "guid-a.txt", Some("drive-a"), false),
            dup("s2", Some("guid-a"), "guid-a.txt", Some("drive-b"), false),
        ];
        assert!(duplicate_tab_ids(&entries).is_empty());
    }

    #[test]
    fn terminal_ids_are_detected_by_prefix() {
        assert!(is_terminal_tab("__TERM__1"));
        assert!(!is_terminal_tab("1750000000000"));
        assert!(!is_terminal_tab(""));
    }

    #[test]
    fn guid_is_extracted_from_drive_file_name() {
        assert_eq!(guid_from_drive_name("abc-123.txt"), "abc-123");
        assert_eq!(guid_from_drive_name("abc-123.md"), "abc-123");
        // 拡張子が無い場合はそのまま
        assert_eq!(guid_from_drive_name("abc-123"), "abc-123");
        // 先頭がドットのファイルは削らない
        assert_eq!(guid_from_drive_name(".leaf_projects"), ".leaf_projects");
    }

    #[test]
    fn project_keys_cover_both_guid_forms() {
        // guid に拡張子が残っている経路でも、除いた形が候補に入る
        let keys = sheet_project_keys(Some("abc-123.md"), "abc-123.md");
        assert!(keys.contains(&"abc-123.md".to_string()));
        assert!(keys.contains(&"abc-123".to_string()));

        // guid が無くてもファイル名から拾える
        let keys = sheet_project_keys(None, "abc-123.txt");
        assert_eq!(keys, vec!["abc-123".to_string()]);

        // どちらも無ければ空
        assert!(sheet_project_keys(None, "").is_empty());
    }

    // ---- ローカルファイルのタブ探し（docs/PROJECT_LOCAL_FILES_SPEC.md §4.2）

    fn local(id: &str, title: &str, path: Option<&str>) -> LocalTab {
        LocalTab { id: id.to_string(), title: title.to_string(), path: path.map(|p| p.to_string()) }
    }

    #[test]
    fn local_tab_with_same_path_is_found() {
        let tabs = vec![local("t1", "a.txt", Some("/x/a.txt")), local("t2", "a.txt", None), local("t3", "b.md", Some("/x/b.md"))];
        // 同名のパス無しより、パスが同じタブを優先する
        assert_eq!(find_local_tab(&tabs, "/x/a.txt"), Some("t1".to_string()));
        assert_eq!(find_local_tab(&tabs, "/x/b.md"), Some("t3".to_string()));
    }

    #[test]
    fn local_tab_without_path_is_matched_by_name() {
        let tabs = vec![local("t1", "a.txt", Some("/other/a.txt")), local("t2", "a.txt", None)];
        assert_eq!(find_local_tab(&tabs, "/x/a.txt"), Some("t2".to_string()));
        // Windows の区切り文字でもファイル名を取り出せる
        let win = vec![local("w1", "c.md", None)];
        assert_eq!(find_local_tab(&win, "C:\\work\\c.md"), Some("w1".to_string()));
        // パスの違う同名タブだけなら別のファイル
        let only_other = vec![local("t1", "a.txt", Some("/other/a.txt"))];
        assert_eq!(find_local_tab(&only_other, "/x/a.txt"), None);
    }

    #[test]
    fn no_matching_local_tab_is_none() {
        assert_eq!(find_local_tab(&[], "/x/a.txt"), None);
        let tabs = vec![local("t1", "b.txt", None)];
        assert_eq!(find_local_tab(&tabs, "/x/a.txt"), None);
    }

    #[test]
    fn closed_local_paths_skip_open_tabs() {
        let paths = vec!["/x/a.txt".to_string(), "/x/b.md".to_string(), "/x/c.md".to_string()];
        // a はパスが同じタブ、b はパスを失った同名のタブで開いている
        let tabs = vec![local("t1", "a.txt", Some("/x/a.txt")), local("t2", "b.md", None)];
        assert_eq!(closed_local_paths(&paths, &tabs), vec!["/x/c.md".to_string()]);
        assert_eq!(closed_local_paths(&paths, &[]), paths);
        assert!(closed_local_paths(&[], &tabs).is_empty());
    }

    #[test]
    fn file_name_is_taken_from_either_separator() {
        assert_eq!(file_name_of("/Users/a/memo.md"), "memo.md");
        assert_eq!(file_name_of("C:\\work\\memo.md"), "memo.md");
        assert_eq!(file_name_of("memo.md"), "memo.md");
    }

    // ---- リモートシートのファイル名を出さない（docs/HIDE_REMOTE_FILE_NAMES_SPEC.md）

    #[test]
    fn sheet_label_is_first_non_empty_line() {
        assert_eq!(sheet_label("\n  \n  買い物リスト  \n牛乳"), Some("買い物リスト".to_string()));
        assert_eq!(sheet_label("# 見出し"), Some("# 見出し".to_string()));
    }

    #[test]
    fn empty_sheet_has_no_label() {
        assert_eq!(sheet_label(""), None);
        assert_eq!(sheet_label("  \n\t\n"), None);
    }

    // --- プロジェクトから外した時に閉じるタブ（docs/CLOSE_TABS_ON_PROJECT_REMOVE_SPEC.md）---

    fn remote(id: &str, project: Option<&str>, guid: &str) -> ProjectTab {
        ProjectTab {
            id: id.to_string(),
            project_id: project.map(|p| p.to_string()),
            keys: vec![guid.to_string()],
            local_path: None,
        }
    }

    fn local_tab(id: &str, project: Option<&str>, path: &str) -> ProjectTab {
        ProjectTab {
            id: id.to_string(),
            project_id: project.map(|p| p.to_string()),
            keys: Vec::new(),
            local_path: Some(path.to_string()),
        }
    }

    #[test]
    fn removed_sheet_tab_in_project_is_closed() {
        let tabs = vec![
            remote("t1", Some("p1"), "g1"),
            remote("t2", Some("p1"), "g2"),
            local_tab("t3", Some("p1"), "/a/g1"),
        ];
        let target = RemoveTarget::Sheet("g1".to_string());
        assert_eq!(tabs_to_close_on_remove(&tabs, "p1", &target, false), vec!["t1".to_string()]);
    }

    #[test]
    fn removed_sheet_tab_of_other_project_is_kept() {
        let tabs = vec![remote("t1", Some("p2"), "g1"), remote("t2", Some("p1"), "g1")];
        let target = RemoveTarget::Sheet("g1".to_string());
        // 別のプロジェクトにも入っていても、外したプロジェクトのタブは閉じる
        assert_eq!(tabs_to_close_on_remove(&tabs, "p1", &target, true), vec!["t2".to_string()]);
    }

    #[test]
    fn unmapped_sheet_tab_is_closed_only_if_no_other_project_holds_it() {
        let tabs = vec![remote("t1", None, "g1")];
        let target = RemoveTarget::Sheet("g1".to_string());
        assert_eq!(tabs_to_close_on_remove(&tabs, "p1", &target, false), vec!["t1".to_string()]);
        assert!(tabs_to_close_on_remove(&tabs, "p1", &target, true).is_empty());
    }

    #[test]
    fn removed_local_file_tab_in_project_is_closed() {
        let tabs = vec![
            local_tab("t1", Some("p1"), "/Users/me/memo.md"),
            local_tab("t2", Some("p2"), "/Users/me/memo.md"),
            local_tab("t3", Some("p1"), "/Users/me/other.md"),
        ];
        let target = RemoveTarget::LocalFile("/Users/me/memo.md".to_string());
        // held_by_other_project はローカルファイルでは見ない
        assert_eq!(tabs_to_close_on_remove(&tabs, "p1", &target, true), vec!["t1".to_string()]);
    }

    #[test]
    fn unmapped_local_tab_is_kept() {
        let tabs = vec![local_tab("t1", None, "/Users/me/memo.md")];
        let target = RemoveTarget::LocalFile("/Users/me/memo.md".to_string());
        assert!(tabs_to_close_on_remove(&tabs, "p1", &target, false).is_empty());
    }

    #[test]
    fn nothing_to_close_when_no_tab_matches() {
        let tabs = vec![remote("t1", Some("p1"), "g2"), local_tab("t2", Some("p1"), "/b.md")];
        assert!(tabs_to_close_on_remove(&tabs, "p1", &RemoveTarget::Sheet("g1".to_string()), false).is_empty());
        assert!(tabs_to_close_on_remove(&tabs, "p1", &RemoveTarget::LocalFile("/a.md".to_string()), false).is_empty());
        assert!(tabs_to_close_on_remove(&[], "p1", &RemoveTarget::Sheet("g1".to_string()), false).is_empty());
    }

    // --- プロジェクトを切り替えた時のターミナル（docs/PROJECT_SWITCH_ACTIVATE_TERMINAL_SPEC.md）---

    fn terminal_map(list: &[(&str, &str)]) -> std::collections::HashMap<String, String> {
        list.iter().map(|(t, p)| (t.to_string(), p.to_string())).collect()
    }

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn no_terminal_in_project_activates_nothing() {
        let map = terminal_map(&[("__TERM__1", "p2")]);
        assert_eq!(terminal_to_activate(&ids(&["__TERM__1"]), &map, "p1", None), None);
        assert_eq!(terminal_to_activate(&[], &map, "p1", None), None);
    }

    #[test]
    fn first_terminal_of_project_is_activated() {
        let map = terminal_map(&[("__TERM__1", "p2"), ("__TERM__2", "p1"), ("__TERM__3", "p1")]);
        let terms = ids(&["__TERM__1", "__TERM__2", "__TERM__3"]);
        assert_eq!(terminal_to_activate(&terms, &map, "p1", None), Some("__TERM__2".to_string()));
    }

    #[test]
    fn last_used_terminal_of_project_is_preferred() {
        let map = terminal_map(&[("__TERM__2", "p1"), ("__TERM__3", "p1")]);
        let terms = ids(&["__TERM__2", "__TERM__3"]);
        assert_eq!(
            terminal_to_activate(&terms, &map, "p1", Some("__TERM__3")),
            Some("__TERM__3".to_string())
        );
    }

    #[test]
    fn stale_last_terminal_falls_back_to_first() {
        let map = terminal_map(&[("__TERM__1", "p2"), ("__TERM__2", "p1")]);
        let terms = ids(&["__TERM__1", "__TERM__2"]);
        // 閉じたターミナル
        assert_eq!(
            terminal_to_activate(&terms, &map, "p1", Some("__TERM__9")),
            Some("__TERM__2".to_string())
        );
        // 別のプロジェクトのターミナル
        assert_eq!(
            terminal_to_activate(&terms, &map, "p1", Some("__TERM__1")),
            Some("__TERM__2".to_string())
        );
    }
}
