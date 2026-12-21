use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex};

use anyhow::{anyhow, bail, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::git::{self, Identity};
use crate::remote;

pub const TASKS_REF: &str = "refs/packraven/tasks";
pub const REMOTE_TASKS_REF: &str = "refs/packraven/remote-tasks";

static REPO_LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = LazyLock::new(Default::default);
static SYNC_LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = LazyLock::new(Default::default);
static OPEN_COUNT_CACHE: LazyLock<Mutex<HashMap<PathBuf, (Option<String>, usize)>>> = LazyLock::new(Default::default);
static AUTHORS_CACHE: LazyLock<Mutex<HashMap<PathBuf, (Option<String>, Vec<String>)>>> = LazyLock::new(Default::default);
static LAST_SYNC: LazyLock<Mutex<HashMap<PathBuf, SyncRecord>>> = LazyLock::new(Default::default);

#[derive(Clone, Debug, Default)]
struct SyncRecord {
    synced_at: Option<i64>,
    error: Option<String>,
    offline: bool,
}

fn repo_lock(dir: &Path) -> Arc<Mutex<()>> {
    let key = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    REPO_LOCKS.lock().unwrap().entry(key).or_insert_with(|| Arc::new(Mutex::new(()))).clone()
}

fn sync_lock(dir: &Path) -> Arc<Mutex<()>> {
    let key = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    SYNC_LOCKS.lock().unwrap().entry(key).or_insert_with(|| Arc::new(Mutex::new(()))).clone()
}

fn cache_key(dir: &Path) -> PathBuf {
    dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf())
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskColumn {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub done: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BoardConfig {
    pub columns: Vec<TaskColumn>,
    #[serde(default)]
    pub updated_at: i64,
}

pub fn default_columns() -> Vec<TaskColumn> {
    vec![
        TaskColumn { id: "todo".into(), title: "To do".into(), done: false },
        TaskColumn { id: "doing".into(), title: "In progress".into(), done: false },
        TaskColumn { id: "done".into(), title: "Done".into(), done: true },
    ]
}

impl Default for BoardConfig {
    fn default() -> Self {
        Self { columns: default_columns(), updated_at: 0 }
    }
}

fn default_status() -> String {
    "todo".into()
}

fn is_done_status(status: &str, columns: &[TaskColumn]) -> bool {
    columns.iter().find(|c| c.id == status).map_or(status == "done", |c| c.done)
}

fn first_open_column_id(columns: &[TaskColumn]) -> String {
    columns
        .iter()
        .find(|c| !c.done)
        .or_else(|| columns.first())
        .map(|c| c.id.clone())
        .unwrap_or_else(default_status)
}

fn sanitize_columns(raw: Vec<TaskColumn>) -> Vec<TaskColumn> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for mut col in raw {
        col.title = col.title.trim().to_string();
        if col.title.is_empty() {
            continue;
        }
        let mut id = col
            .id
            .trim()
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
            .collect::<String>()
            .trim_matches('-')
            .to_string();
        if id.is_empty() {
            id = format!("col-{}", random_hex(3));
        }
        if seen.insert(id.clone()) {
            col.id = id;
            out.push(col);
        }
    }
    if out.is_empty() {
        return default_columns();
    }
    if !out.iter().any(|c| c.done) {
        out.push(TaskColumn { id: "done".into(), title: "Done".into(), done: true });
    }
    if !out.iter().any(|c| !c.done) {
        out.insert(0, TaskColumn { id: "todo".into(), title: "To do".into(), done: false });
    }
    out
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum TaskPriority {
    Critical,
    High,
    #[default]
    Normal,
    Low,
}

impl TaskPriority {
    pub fn rank(self) -> u8 {
        match self {
            TaskPriority::Critical => 0,
            TaskPriority::High => 1,
            TaskPriority::Normal => 2,
            TaskPriority::Low => 3,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TaskLinkKind {
    File,
    #[serde(alias = "server")]
    Mod,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskLink {
    pub kind: TaskLinkKind,
    pub target: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Subtask {
    pub id: String,
    pub text: String,
    pub done: bool,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FieldTimestamps {
    #[serde(default)]
    pub title: i64,
    #[serde(default)]
    pub notes: i64,
    #[serde(default)]
    pub status: i64,
    #[serde(default)]
    pub priority: i64,
    #[serde(default)]
    pub tags: i64,
    #[serde(default)]
    pub target_version: i64,
    #[serde(default)]
    pub assignee: i64,
    #[serde(default)]
    pub order: i64,
    #[serde(default)]
    pub links: i64,
    #[serde(default)]
    pub subtasks: i64,
    #[serde(default)]
    pub changelogged: i64,
    #[serde(default)]
    pub archived: i64,
    #[serde(default)]
    pub deleted: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub code: String,
    pub title: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default = "default_status")]
    pub status: String,
    #[serde(default)]
    pub priority: TaskPriority,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub target_version: Option<String>,
    #[serde(default)]
    pub assignee: Option<String>,
    #[serde(default)]
    pub order: String,
    #[serde(default)]
    pub links: Vec<TaskLink>,
    #[serde(default)]
    pub subtasks: Vec<Subtask>,
    #[serde(default)]
    pub changelogged: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub created_by: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub field_ts: FieldTimestamps,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TaskSyncStatus {
    pub has_git: bool,
    pub has_remote: bool,
    pub remote_name: Option<String>,
    pub unpushed: usize,
    pub synced_at: Option<i64>,
    pub offline: bool,
    pub error: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TaskBoard {
    pub columns: Vec<TaskColumn>,
    pub tasks: Vec<Task>,
    pub collaborators: Vec<String>,
    pub me: Option<String>,
    pub sync: TaskSyncStatus,
}

#[derive(Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct NewTask {
    pub title: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub priority: TaskPriority,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub target_version: Option<String>,
    #[serde(default)]
    pub assignee: Option<String>,
    #[serde(default)]
    pub links: Vec<TaskLink>,
    #[serde(default)]
    pub subtasks: Vec<String>,
}

fn double_option<'de, T, D>(deserializer: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

#[derive(Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct TaskPatch {
    pub title: Option<String>,
    pub notes: Option<String>,
    pub status: Option<String>,
    pub priority: Option<TaskPriority>,
    pub tags: Option<Vec<String>>,
    /// Outer None means leave unchanged; Some(None) clears the field.
    #[serde(default, deserialize_with = "double_option")]
    pub target_version: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub assignee: Option<Option<String>>,
    pub order: Option<String>,
    pub links: Option<Vec<TaskLink>>,
    pub subtasks: Option<Vec<SubtaskInput>>,
    pub changelogged: Option<bool>,
    pub archived: Option<bool>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SubtaskInput {
    pub id: Option<String>,
    pub text: String,
    pub done: bool,
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    let _ = getrandom::fill(&mut buf);
    hex::encode(buf)
}

fn generate_id(ts: i64) -> (String, String) {
    let rand = random_hex(4);
    let id = format!("{ts:012x}-{rand}");
    let code = format!("#{}", &rand[..4]);
    (id, code)
}

fn generate_subtask_id() -> String {
    random_hex(4)
}

pub fn normalize_version(version: &str) -> String {
    let trimmed = version.trim();
    trimmed.strip_prefix('v').or_else(|| trimmed.strip_prefix('V')).unwrap_or(trimmed).trim().to_string()
}

fn clean_opt(value: Option<String>) -> Option<String> {
    value.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn clean_version(value: Option<String>) -> Option<String> {
    value.map(|s| normalize_version(&s)).filter(|s| !s.is_empty())
}

fn clean_tags(raw: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for tag in raw {
        let normalized = tag.trim().to_lowercase();
        if !normalized.is_empty() && seen.insert(normalized.clone()) {
            out.push(normalized);
        }
    }
    out
}

fn is_git_repo(dir: &Path) -> bool {
    dir.is_dir() && git::run(dir, &["rev-parse", "--git-dir"]).is_ok()
}

fn remote_name(dir: &Path) -> Option<String> {
    if let Some(branch) = git::branch(dir) {
        if let Ok(name) = git::run(dir, &["config", "--get", &format!("branch.{branch}.remote")]) {
            let trimmed = name.trim();
            if !trimmed.is_empty() && git::run(dir, &["remote", "get-url", trimmed]).is_ok() {
                return Some(trimmed.to_string());
            }
        }
    }
    if git::run(dir, &["remote", "get-url", "origin"]).is_ok() {
        return Some("origin".into());
    }
    git::run(dir, &["remote"]).ok()?.lines().map(str::trim).find(|line| !line.is_empty()).map(String::from)
}

fn resolve_ref(dir: &Path, reference: &str) -> Option<String> {
    git::run(dir, &["rev-parse", "--verify", "--quiet", reference])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn is_ancestor(dir: &Path, ancestor: &str, descendant: &str) -> bool {
    git::run_accepting(dir, &["merge-base", "--is-ancestor", ancestor, descendant], &[0, 1])
        .is_ok()
        && git::command()
            .current_dir(dir)
            .args(["merge-base", "--is-ancestor", ancestor, descendant])
            .status()
            .is_ok_and(|s| s.code() == Some(0))
}

fn unpushed_commits(dir: &Path) -> usize {
    let Some(local) = resolve_ref(dir, TASKS_REF) else { return 0 };
    let range = match resolve_ref(dir, REMOTE_TASKS_REF) {
        Some(remote) if remote == local => return 0,
        Some(remote) => format!("{remote}..{local}"),
        None => local,
    };
    git::run(dir, &["rev-list", "--count", &range])
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

fn read_tasks_with_oids_at(dir: &Path, commit_oid: &str) -> Result<(BTreeMap<String, Task>, HashMap<String, String>)> {
    let listing = git::run_accepting(dir, &["ls-tree", "-r", "-z", commit_oid, "tasks"], &[0, 128])?;
    let mut entries: Vec<(String, String)> = Vec::new();
    for entry in listing.split('\0').filter(|s| !s.is_empty()) {
        // Format: "<mode> <type> <oid>\t<path>"
        let Some((meta, path)) = entry.split_once('\t') else { continue };
        if !path.ends_with(".json") {
            continue;
        }
        let mut parts = meta.split_whitespace();
        let _mode = parts.next();
        let kind = parts.next();
        let oid = parts.next();
        if kind == Some("blob") {
            if let Some(oid) = oid {
                entries.push((path.to_string(), oid.to_string()));
            }
        }
    }
    if entries.is_empty() {
        return Ok((BTreeMap::new(), HashMap::new()));
    }

    let mut command = git::command();
    command
        .current_dir(dir)
        .args(["cat-file", "--batch"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().context("spawning git cat-file --batch")?;
    {
        let mut stdin = child.stdin.take().expect("stdin is piped");
        for (_, oid) in &entries {
            writeln!(stdin, "{oid}")?;
        }
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        bail!("git cat-file --batch failed: {}", String::from_utf8_lossy(&output.stderr).trim());
    }

    let buf = &output.stdout;
    let mut pos = 0usize;
    let mut tasks = BTreeMap::new();
    let mut oids = HashMap::new();
    for (_, oid) in &entries {
        let Some(nl) = buf[pos..].iter().position(|&b| b == b'\n') else { break };
        let header = std::str::from_utf8(&buf[pos..pos + nl]).unwrap_or("");
        pos += nl + 1;
        let parts: Vec<&str> = header.split_whitespace().collect();
        if parts.len() < 3 || parts[1] != "blob" {
            continue;
        }
        let size: usize = parts[2].parse().unwrap_or(0);
        if pos + size > buf.len() {
            break;
        }
        let body = &buf[pos..pos + size];
        pos += size;
        if pos < buf.len() && buf[pos] == b'\n' {
            pos += 1;
        }
        if let Ok(task) = serde_json::from_slice::<Task>(body) {
            oids.insert(task.id.clone(), oid.clone());
            tasks.insert(task.id.clone(), task);
        }
    }
    Ok((tasks, oids))
}

fn read_tasks_at(dir: &Path, commit_oid: &str) -> Result<BTreeMap<String, Task>> {
    Ok(read_tasks_with_oids_at(dir, commit_oid)?.0)
}

fn read_board_config_at(dir: &Path, commit_oid: &str) -> BoardConfig {
    let Some(raw) = git::show(dir, commit_oid, "board.json") else {
        return BoardConfig::default();
    };
    match serde_json::from_str::<BoardConfig>(&raw) {
        Ok(mut cfg) => {
            cfg.columns = sanitize_columns(cfg.columns);
            cfg
        }
        Err(_) => BoardConfig::default(),
    }
}

fn read_local_state(dir: &Path) -> Result<(BoardConfig, BTreeMap<String, Task>)> {
    match resolve_ref(dir, TASKS_REF) {
        Some(oid) => Ok((read_board_config_at(dir, &oid), read_tasks_at(dir, &oid)?)),
        None => Ok((BoardConfig::default(), BTreeMap::new())),
    }
}

fn merge_board_config(local: &BoardConfig, remote: &BoardConfig) -> BoardConfig {
    if remote.updated_at > local.updated_at {
        remote.clone()
    } else {
        local.clone()
    }
}

fn resolve_author(dir: &Path, identity: &Identity) -> (String, String) {
    let name = if !identity.name.trim().is_empty() {
        identity.name.trim().to_string()
    } else {
        git::run(dir, &["config", "--get", "user.name"])
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "packraven".into())
    };
    let email = if !identity.email.trim().is_empty() {
        identity.email.trim().to_string()
    } else {
        git::run(dir, &["config", "--get", "user.email"])
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "packraven@local".into())
    };
    (name, email)
}

fn write_commit(
    dir: &Path,
    config: &BoardConfig,
    tasks: &BTreeMap<String, Task>,
    prev: Option<(&BTreeMap<String, Task>, &HashMap<String, String>)>,
    parents: &[String],
    message: &str,
    identity: &Identity,
) -> Result<String> {
    let mut tree_entries = String::new();
    for (id, task) in tasks {
        let reused_oid = prev.and_then(|(prev_tasks, prev_oids)| {
            (prev_tasks.get(id) == Some(task)).then(|| prev_oids.get(id).cloned()).flatten()
        });
        let blob_oid = match reused_oid {
            Some(oid) => oid,
            None => {
                let json = serde_json::to_string_pretty(task)?;
                git::run_with_input(dir, &["hash-object", "-w", "--stdin"], &json)?.trim().to_string()
            }
        };
        tree_entries.push_str(&format!("100644 blob {blob_oid}\t{id}.json\n"));
    }
    let tasks_tree = git::run_with_input(dir, &["mktree"], &tree_entries)?.trim().to_string();
    let cfg_json = serde_json::to_string_pretty(config)?;
    let cfg_oid = git::run_with_input(dir, &["hash-object", "-w", "--stdin"], &cfg_json)?.trim().to_string();
    let root_entries = format!("100644 blob {cfg_oid}\tboard.json\n040000 tree {tasks_tree}\ttasks\n");
    let root_tree = git::run_with_input(dir, &["mktree"], &root_entries)?.trim().to_string();

    let (name, email) = resolve_author(dir, identity);
    let mut args = vec!["commit-tree".to_string(), root_tree];
    for parent in parents {
        args.push("-p".into());
        args.push(parent.clone());
    }
    let mut command = git::command();
    command
        .current_dir(dir)
        .args(&args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", &name)
        .env("GIT_AUTHOR_EMAIL", &email)
        .env("GIT_COMMITTER_NAME", &name)
        .env("GIT_COMMITTER_EMAIL", &email)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().context("spawning git commit-tree")?;
    child.stdin.take().expect("stdin is piped").write_all(message.as_bytes())?;
    let output = child.wait_with_output()?;
    if !output.status.success() {
        bail!("git commit-tree failed: {}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn update_ref(dir: &Path, reference: &str, new_oid: &str, expected_old: Option<&str>) -> Result<()> {
    match expected_old {
        Some(old) => git::run(dir, &["update-ref", reference, new_oid, old])?,
        None => git::run(dir, &["update-ref", reference, new_oid])?,
    };
    Ok(())
}

fn merge_subtasks(a: &[Subtask], b: &[Subtask]) -> Vec<Subtask> {
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, Subtask> = HashMap::new();
    for item in a {
        order.push(item.id.clone());
        map.insert(item.id.clone(), item.clone());
    }
    for item in b {
        if let Some(existing) = map.get_mut(&item.id) {
            if item.updated_at > existing.updated_at {
                *existing = item.clone();
            }
        } else {
            order.push(item.id.clone());
            map.insert(item.id.clone(), item.clone());
        }
    }
    order.into_iter().filter_map(|id| map.remove(&id)).collect()
}

pub fn merge_task(a: &Task, b: &Task) -> Task {
    let mut out = a.clone();
    let pick_b = |ts_a: i64, ts_b: i64| ts_b > ts_a || (ts_b == ts_a && b.updated_at > a.updated_at);

    if pick_b(a.field_ts.title, b.field_ts.title) {
        out.title = b.title.clone();
        out.field_ts.title = b.field_ts.title;
    }
    if pick_b(a.field_ts.notes, b.field_ts.notes) {
        out.notes = b.notes.clone();
        out.field_ts.notes = b.field_ts.notes;
    }
    if pick_b(a.field_ts.status, b.field_ts.status) {
        out.status = b.status.clone();
        out.field_ts.status = b.field_ts.status;
    }
    if pick_b(a.field_ts.priority, b.field_ts.priority) {
        out.priority = b.priority;
        out.field_ts.priority = b.field_ts.priority;
    }
    if pick_b(a.field_ts.tags, b.field_ts.tags) {
        out.tags = b.tags.clone();
        out.field_ts.tags = b.field_ts.tags;
    }
    if pick_b(a.field_ts.target_version, b.field_ts.target_version) {
        out.target_version = b.target_version.clone();
        out.field_ts.target_version = b.field_ts.target_version;
    }
    if pick_b(a.field_ts.assignee, b.field_ts.assignee) {
        out.assignee = b.assignee.clone();
        out.field_ts.assignee = b.field_ts.assignee;
    }
    if pick_b(a.field_ts.order, b.field_ts.order) {
        out.order = b.order.clone();
        out.field_ts.order = b.field_ts.order;
    }
    if pick_b(a.field_ts.links, b.field_ts.links) {
        out.links = b.links.clone();
        out.field_ts.links = b.field_ts.links;
    }
    out.subtasks = merge_subtasks(&a.subtasks, &b.subtasks);
    out.field_ts.subtasks = a.field_ts.subtasks.max(b.field_ts.subtasks);

    if pick_b(a.field_ts.changelogged, b.field_ts.changelogged) {
        out.changelogged = b.changelogged;
        out.field_ts.changelogged = b.field_ts.changelogged;
    }
    if pick_b(a.field_ts.archived, b.field_ts.archived) {
        out.archived = b.archived;
        out.field_ts.archived = b.field_ts.archived;
    }
    if pick_b(a.field_ts.deleted, b.field_ts.deleted) {
        out.deleted = b.deleted;
        out.field_ts.deleted = b.field_ts.deleted;
    }
    out.created_at = a.created_at.min(b.created_at);
    out.updated_at = a.updated_at.max(b.updated_at);
    out
}

pub fn merge_maps(local: &BTreeMap<String, Task>, remote: &BTreeMap<String, Task>) -> BTreeMap<String, Task> {
    let mut merged = local.clone();
    for (id, r_task) in remote {
        match merged.get(id) {
            Some(l_task) => {
                merged.insert(id.clone(), merge_task(l_task, r_task));
            }
            None => {
                merged.insert(id.clone(), r_task.clone());
            }
        }
    }
    merged
}

fn visible_tasks(map: BTreeMap<String, Task>) -> Vec<Task> {
    let mut list: Vec<Task> = map
        .into_values()
        .filter(|t| !t.deleted)
        .map(|mut t| {
            t.subtasks.retain(|s| !s.deleted);
            t
        })
        .collect();
    list.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.created_at.cmp(&b.created_at)).then_with(|| a.id.cmp(&b.id)));
    list
}

fn collaborators(dir: &Path, identity: &Identity, tasks: &[Task]) -> (Option<String>, Vec<String>) {
    let mut seen: HashSet<String> = HashSet::new();
    let mut list: Vec<String> = Vec::new();
    let mut push = |name: &str| {
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("packraven") {
            return;
        }
        let key = trimmed.to_lowercase();
        if seen.insert(key) {
            list.push(trimmed.to_string());
        }
    };

    let me = if !identity.name.trim().is_empty() {
        Some(identity.name.trim().to_string())
    } else {
        git::run(dir, &["config", "--get", "user.name"])
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    if let Some(ref name) = me {
        push(name);
    }
    let head = resolve_ref(dir, "HEAD");
    let key = cache_key(dir);
    let repo_authors = {
        let cached = AUTHORS_CACHE.lock().unwrap().get(&key).cloned();
        match cached {
            Some((cached_head, authors)) if cached_head == head => authors,
            _ => {
                let fresh: Vec<String> = git::run(dir, &["log", "-n", "200", "--format=%an"])
                    .map(|out| out.lines().map(String::from).collect())
                    .unwrap_or_default();
                AUTHORS_CACHE.lock().unwrap().insert(key, (head, fresh.clone()));
                fresh
            }
        }
    };
    for line in &repo_authors {
        push(line);
    }
    for task in tasks {
        if let Some(ref assignee) = task.assignee {
            push(assignee);
        }
        push(&task.created_by);
    }
    (me, list)
}

fn sync_status(dir: &Path, has_git: bool) -> TaskSyncStatus {
    if !has_git {
        return TaskSyncStatus {
            has_git: false,
            has_remote: false,
            remote_name: None,
            unpushed: 0,
            synced_at: None,
            offline: false,
            error: None,
        };
    }
    let remote = remote_name(dir);
    let unpushed = if remote.is_some() { unpushed_commits(dir) } else { 0 };
    let rec = LAST_SYNC.lock().unwrap().get(&cache_key(dir)).cloned().unwrap_or_default();
    TaskSyncStatus {
        has_git: true,
        has_remote: remote.is_some(),
        remote_name: remote,
        unpushed,
        synced_at: rec.synced_at,
        offline: rec.offline,
        error: rec.error,
    }
}

fn update_count_cache(dir: &Path, config: &BoardConfig, tasks: &BTreeMap<String, Task>) {
    let oid = resolve_ref(dir, TASKS_REF);
    let count = tasks.values().filter(|t| !t.deleted && !t.archived && !is_done_status(&t.status, &config.columns)).count();
    OPEN_COUNT_CACHE.lock().unwrap().insert(cache_key(dir), (oid, count));
}

pub fn open_count(dir: &Path) -> usize {
    if !is_git_repo(dir) {
        return 0;
    }
    let oid = resolve_ref(dir, TASKS_REF);
    if oid.is_none() {
        return 0;
    }
    let key = cache_key(dir);
    if let Some((cached_oid, count)) = OPEN_COUNT_CACHE.lock().unwrap().get(&key).cloned() {
        if cached_oid == oid {
            return count;
        }
    }
    let count = read_local_state(dir)
        .map(|(cfg, tasks)| tasks.values().filter(|t| !t.deleted && !t.archived && !is_done_status(&t.status, &cfg.columns)).count())
        .unwrap_or(0);
    OPEN_COUNT_CACHE.lock().unwrap().insert(key, (oid, count));
    count
}

pub fn load_board(dir: &Path, identity: &Identity) -> Result<TaskBoard> {
    let has_git = is_git_repo(dir);
    if !has_git {
        return Ok(TaskBoard {
            columns: default_columns(),
            tasks: Vec::new(),
            collaborators: Vec::new(),
            me: clean_opt(Some(identity.name.clone())),
            sync: sync_status(dir, false),
        });
    }
    let (cfg, map) = read_local_state(dir)?;
    update_count_cache(dir, &cfg, &map);
    let tasks = visible_tasks(map);
    let (me, collaborators) = collaborators(dir, identity, &tasks);
    Ok(TaskBoard { columns: cfg.columns, tasks, collaborators, me, sync: sync_status(dir, true) })
}

fn parse_comparable_version(raw: &str) -> Option<(Vec<u64>, Vec<String>)> {
    let without_build = raw.split('+').next().unwrap_or(raw);
    let (core, pre_raw) = match without_build.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (without_build, None),
    };
    let nums: Vec<u64> = core.split('.').map(|part| part.parse::<u64>().ok()).collect::<Option<Vec<_>>>()?;
    if nums.is_empty() {
        return None;
    }
    let pre = pre_raw
        .map(|s| s.split(['.', '-', '_']).filter(|p| !p.is_empty()).map(String::from).collect())
        .unwrap_or_default();
    Some((nums, pre))
}

fn compare_versions(a: &str, b: &str) -> Option<std::cmp::Ordering> {
    use std::cmp::Ordering;
    let na = normalize_version(a);
    let nb = normalize_version(b);
    if na.is_empty() || nb.is_empty() {
        return None;
    }
    if na == nb {
        return Some(Ordering::Equal);
    }
    let (a_nums, a_pre) = parse_comparable_version(&na)?;
    let (b_nums, b_pre) = parse_comparable_version(&nb)?;
    let len = a_nums.len().max(b_nums.len());
    for i in 0..len {
        let av = *a_nums.get(i).unwrap_or(&0);
        let bv = *b_nums.get(i).unwrap_or(&0);
        if av != bv {
            return Some(av.cmp(&bv));
        }
    }
    match (a_pre.is_empty(), b_pre.is_empty()) {
        (true, true) => Some(Ordering::Equal),
        (true, false) => Some(Ordering::Greater),
        (false, true) => Some(Ordering::Less),
        (false, false) => {
            let pre_len = a_pre.len().max(b_pre.len());
            for i in 0..pre_len {
                match (a_pre.get(i), b_pre.get(i)) {
                    (None, Some(_)) => return Some(Ordering::Less),
                    (Some(_), None) => return Some(Ordering::Greater),
                    (Some(sa), Some(sb)) => {
                        let ord = match (sa.parse::<u64>(), sb.parse::<u64>()) {
                            (Ok(an), Ok(bn)) => an.cmp(&bn),
                            _ => sa.to_lowercase().cmp(&sb.to_lowercase()),
                        };
                        if ord != Ordering::Equal {
                            return Some(ord);
                        }
                    }
                    (None, None) => {}
                }
            }
            Some(Ordering::Equal)
        }
    }
}

fn matches_open_version_scope(task_version: Option<&str>, target_version: &str) -> bool {
    let Some(raw) = task_version else {
        return false;
    };
    let nt = normalize_version(raw);
    let nf = normalize_version(target_version);
    if nt.is_empty() || nf.is_empty() {
        return false;
    }
    if nt == nf {
        return true;
    }
    compare_versions(&nt, &nf) == Some(std::cmp::Ordering::Less)
}

pub fn open_tasks_for_version(dir: &Path, version: &str) -> Result<Vec<Task>> {
    if !is_git_repo(dir) {
        return Ok(Vec::new());
    }
    let wanted = normalize_version(version);
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let (cfg, map) = read_local_state(dir)?;
    let mut tasks: Vec<Task> = visible_tasks(map)
        .into_iter()
        .filter(|t| !t.archived && !is_done_status(&t.status, &cfg.columns) && matches_open_version_scope(t.target_version.as_deref(), &wanted))
        .collect();
    tasks.sort_by(|a, b| {
        a.priority
            .rank()
            .cmp(&b.priority.rank())
            .then_with(|| a.order.cmp(&b.order))
            .then_with(|| a.created_at.cmp(&b.created_at))
    });
    Ok(tasks)
}

fn next_order(tasks: &BTreeMap<String, Task>, status: &str) -> String {
    let max_order = tasks
        .values()
        .filter(|t| !t.deleted && t.status == status)
        .map(|t| t.order.as_str())
        .max();
    match max_order {
        None => "n".into(),
        Some(last) => order_after(last),
    }
}

fn order_after(prev: &str) -> String {
    // Simple lexicographical step that always sorts strictly after `prev`.
    let mut bytes = prev.as_bytes().to_vec();
    if let Some(last) = bytes.last_mut() {
        if *last < b'y' {
            *last += 1;
            return String::from_utf8(bytes).unwrap_or_else(|_| format!("{prev}n"));
        }
    }
    format!("{prev}n")
}

fn mutate<F>(dir: &Path, identity: &Identity, commit_msg: &str, f: F) -> Result<TaskBoard>
where
    F: FnOnce(&mut BoardConfig, &mut BTreeMap<String, Task>, i64) -> Result<()>,
{
    if !is_git_repo(dir) {
        bail!("This pack isn't a Git repository yet. Set up Git first so packraven can store tasks on refs/packraven/tasks.");
    }
    let lock = repo_lock(dir);
    let _guard = lock.lock().unwrap();
    let old_oid = resolve_ref(dir, TASKS_REF);
    let (mut cfg, prev_map, prev_oids) = match old_oid.as_deref() {
        Some(oid) => {
            let (tasks, oids) = read_tasks_with_oids_at(dir, oid)?;
            (read_board_config_at(dir, oid), tasks, oids)
        }
        None => (BoardConfig::default(), BTreeMap::new(), HashMap::new()),
    };
    let mut map = prev_map.clone();
    let ts = now_ms();
    f(&mut cfg, &mut map, ts)?;
    let parents: Vec<String> = old_oid.iter().cloned().collect();
    let new_oid = write_commit(dir, &cfg, &map, Some((&prev_map, &prev_oids)), &parents, commit_msg, identity)?;
    update_ref(dir, TASKS_REF, &new_oid, old_oid.as_deref())?;
    update_count_cache(dir, &cfg, &map);
    let tasks = visible_tasks(map);
    let (me, collaborators) = collaborators(dir, identity, &tasks);
    Ok(TaskBoard { columns: cfg.columns, tasks, collaborators, me, sync: sync_status(dir, true) })
}

pub fn create_task(dir: &Path, identity: &Identity, input: NewTask) -> Result<(Task, TaskBoard)> {
    let title = input.title.trim().to_string();
    if title.is_empty() {
        bail!("Write a task title first.");
    }
    let (author_name, _) = resolve_author(dir, identity);
    let mut created: Option<Task> = None;
    let board = mutate(dir, identity, &format!("Add task: {title}"), |cfg, map, ts| {
        let (id, code) = generate_id(ts);
        let status = input
            .status
            .filter(|s| cfg.columns.iter().any(|c| c.id == *s))
            .unwrap_or_else(|| first_open_column_id(&cfg.columns));
        let order = next_order(map, &status);
        let subtasks: Vec<Subtask> = input
            .subtasks
            .into_iter()
            .filter_map(|text| {
                let trimmed = text.trim().to_string();
                (!trimmed.is_empty()).then(|| Subtask {
                    id: generate_subtask_id(),
                    text: trimmed,
                    done: false,
                    deleted: false,
                    updated_at: ts,
                })
            })
            .collect();
        let task = Task {
            id: id.clone(),
            code,
            title: title.clone(),
            notes: input.notes.trim().to_string(),
            status,
            priority: input.priority,
            tags: clean_tags(input.tags),
            target_version: clean_version(input.target_version),
            assignee: clean_opt(input.assignee),
            order,
            links: input.links,
            subtasks,
            changelogged: false,
            archived: false,
            deleted: false,
            created_by: author_name.clone(),
            created_at: ts,
            updated_at: ts,
            field_ts: FieldTimestamps {
                title: ts,
                notes: ts,
                status: ts,
                priority: ts,
                tags: ts,
                target_version: ts,
                assignee: ts,
                order: ts,
                links: ts,
                subtasks: ts,
                changelogged: ts,
                archived: ts,
                deleted: ts,
            },
        };
        created = Some(task.clone());
        map.insert(id, task);
        Ok(())
    })?;
    Ok((created.unwrap(), board))
}

pub fn update_task(dir: &Path, identity: &Identity, id: &str, patch: TaskPatch) -> Result<TaskBoard> {
    mutate(dir, identity, &format!("Update task {id}"), |_cfg, map, ts| {
        let next_ord = patch.status.as_deref().map(|st| next_order(map, st));
        let task = map.get_mut(id).ok_or_else(|| anyhow!("Task {id} wasn't found."))?;
        if let Some(title) = patch.title {
            let trimmed = title.trim().to_string();
            if trimmed.is_empty() {
                bail!("A task title can't be empty.");
            }
            task.title = trimmed;
            task.field_ts.title = ts;
        }
        if let Some(notes) = patch.notes {
            task.notes = notes;
            task.field_ts.notes = ts;
        }
        if let Some(status) = patch.status {
            if task.status != status {
                task.status = status;
                task.field_ts.status = ts;
                if patch.order.is_none() {
                    if let Some(ord) = next_ord {
                        task.order = ord;
                        task.field_ts.order = ts;
                    }
                }
            }
        }
        if let Some(order) = patch.order {
            task.order = order;
            task.field_ts.order = ts;
        }
        if let Some(priority) = patch.priority {
            task.priority = priority;
            task.field_ts.priority = ts;
        }
        if let Some(tags) = patch.tags {
            task.tags = clean_tags(tags);
            task.field_ts.tags = ts;
        }
        if let Some(target) = patch.target_version {
            task.target_version = clean_version(target);
            task.field_ts.target_version = ts;
        }
        if let Some(assignee) = patch.assignee {
            task.assignee = clean_opt(assignee);
            task.field_ts.assignee = ts;
        }
        if let Some(links) = patch.links {
            task.links = links;
            task.field_ts.links = ts;
        }
        if let Some(inputs) = patch.subtasks {
            let existing: HashMap<String, Subtask> = task.subtasks.drain(..).map(|s| (s.id.clone(), s)).collect();
            let mut kept_ids: HashSet<String> = HashSet::new();
            let mut updated: Vec<Subtask> = Vec::new();
            for item in inputs {
                let text = item.text.trim().to_string();
                if text.is_empty() {
                    continue;
                }
                let sub_id = item.id.filter(|s| !s.is_empty()).unwrap_or_else(generate_subtask_id);
                kept_ids.insert(sub_id.clone());
                let changed = existing
                    .get(&sub_id)
                    .is_none_or(|prev| prev.text != text || prev.done != item.done || prev.deleted);
                let sub_ts = if changed { ts } else { existing.get(&sub_id).map_or(ts, |prev| prev.updated_at) };
                updated.push(Subtask { id: sub_id, text, done: item.done, deleted: false, updated_at: sub_ts });
            }
            // Keep tombstones for deleted subtasks so offline merges don't resurrect them.
            for (sub_id, mut prev) in existing {
                if !kept_ids.contains(&sub_id) {
                    if !prev.deleted {
                        prev.deleted = true;
                        prev.updated_at = ts;
                    }
                    updated.push(prev);
                }
            }
            task.subtasks = updated;
            task.field_ts.subtasks = ts;
        }
        if let Some(changelogged) = patch.changelogged {
            task.changelogged = changelogged;
            task.field_ts.changelogged = ts;
        }
        if let Some(archived) = patch.archived {
            task.archived = archived;
            task.field_ts.archived = ts;
        }
        task.updated_at = ts;
        Ok(())
    })
}

pub fn delete_task(dir: &Path, identity: &Identity, id: &str) -> Result<TaskBoard> {
    mutate(dir, identity, &format!("Delete task {id}"), |_cfg, map, ts| {
        let task = map.get_mut(id).ok_or_else(|| anyhow!("Task {id} wasn't found."))?;
        task.deleted = true;
        task.field_ts.deleted = ts;
        task.updated_at = ts;
        Ok(())
    })
}

pub fn defer_tasks(dir: &Path, identity: &Identity, ids: &[String], target_version: Option<String>) -> Result<TaskBoard> {
    let cleaned = clean_version(target_version);
    let label = cleaned.as_deref().unwrap_or("Later");
    mutate(dir, identity, &format!("Defer {} task(s) to {label}", ids.len()), |_cfg, map, ts| {
        for id in ids {
            if let Some(task) = map.get_mut(id) {
                task.target_version = cleaned.clone();
                task.field_ts.target_version = ts;
                task.updated_at = ts;
            }
        }
        Ok(())
    })
}

pub fn archive_tasks(dir: &Path, identity: &Identity, ids: &[String], archived: bool) -> Result<TaskBoard> {
    let verb = if archived { "Archive" } else { "Unarchive" };
    mutate(dir, identity, &format!("{verb} {} task(s)", ids.len()), |_cfg, map, ts| {
        for id in ids {
            if let Some(task) = map.get_mut(id) {
                task.archived = archived;
                task.field_ts.archived = ts;
                task.updated_at = ts;
            }
        }
        Ok(())
    })
}

pub fn set_columns(dir: &Path, identity: &Identity, columns: Vec<TaskColumn>) -> Result<TaskBoard> {
    let sanitized = sanitize_columns(columns);
    mutate(dir, identity, "Update board columns", |cfg, map, ts| {
        let valid: HashSet<&str> = sanitized.iter().map(|c| c.id.as_str()).collect();
        let fallback = first_open_column_id(&sanitized);
        for task in map.values_mut() {
            if !task.deleted && !valid.contains(task.status.as_str()) {
                task.status = fallback.clone();
                task.field_ts.status = ts;
                task.updated_at = ts;
            }
        }
        cfg.columns = sanitized;
        cfg.updated_at = ts;
        Ok(())
    })
}

fn is_missing_remote_ref(err: &anyhow::Error) -> bool {
    let lower = format!("{err:#}").to_lowercase();
    lower.contains("couldn't find remote ref") || lower.contains("no such ref was fetched")
}

fn is_offline_error(err: &anyhow::Error) -> bool {
    let lower = format!("{err:#}").to_lowercase();
    lower.contains("couldn't reach the remote")
        || lower.contains("could not resolve host")
        || lower.contains("failed to connect")
        || lower.contains("connection timed out")
        || lower.contains("network is unreachable")
}

fn is_non_fast_forward(err: &anyhow::Error) -> bool {
    let lower = format!("{err:#}").to_lowercase();
    lower.contains("pull first")
        || lower.contains("non-fast-forward")
        || lower.contains("fetch first")
        || lower.contains("[rejected]")
}

fn fetch_remote_ref(dir: &Path, remote: &str) -> Result<Option<String>> {
    match remote::run(dir, &["fetch", "--no-tags", remote, &format!("+{TASKS_REF}:{REMOTE_TASKS_REF}")]) {
        Ok(_) => Ok(resolve_ref(dir, REMOTE_TASKS_REF)),
        Err(err) if is_missing_remote_ref(&err) => {
            let _ = git::run(dir, &["update-ref", "-d", REMOTE_TASKS_REF]);
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

pub fn sync_board(dir: &Path, identity: &Identity, push: bool) -> Result<TaskBoard> {
    if !is_git_repo(dir) {
        return load_board(dir, identity);
    }
    let Some(remote) = remote_name(dir) else {
        return load_board(dir, identity);
    };
    // Serialize network syncs against each other without blocking local ref mutations on repo_lock.
    let s_lock = sync_lock(dir);
    let _sync_guard = s_lock.lock().unwrap();
    let r_lock = repo_lock(dir);
    let key = cache_key(dir);

    let result: Result<()> = (|| {
        for attempt in 0..3 {
            let remote_oid = fetch_remote_ref(dir, &remote)?;

            let push_oid = {
                let _ref_guard = r_lock.lock().unwrap();
                let local_oid = resolve_ref(dir, TASKS_REF);

                let effective_local = match (local_oid.as_deref(), remote_oid.as_deref()) {
                    (None, None) => None,
                    (None, Some(r)) => {
                        update_ref(dir, TASKS_REF, r, None)?;
                        Some(r.to_string())
                    }
                    (Some(l), None) => Some(l.to_string()),
                    (Some(l), Some(r)) if l == r => Some(l.to_string()),
                    (Some(l), Some(r)) if is_ancestor(dir, l, r) => {
                        update_ref(dir, TASKS_REF, r, Some(l))?;
                        Some(r.to_string())
                    }
                    (Some(l), Some(r)) if is_ancestor(dir, r, l) => Some(l.to_string()),
                    (Some(l), Some(r)) => {
                        let local_cfg = read_board_config_at(dir, l);
                        let remote_cfg = read_board_config_at(dir, r);
                        let merged_cfg = merge_board_config(&local_cfg, &remote_cfg);
                        let local_map = read_tasks_at(dir, l)?;
                        let remote_map = read_tasks_at(dir, r)?;
                        let merged = merge_maps(&local_map, &remote_map);
                        let merge_oid = write_commit(dir, &merged_cfg, &merged, None, &[l.to_string(), r.to_string()], "Merge tasks", identity)?;
                        update_ref(dir, TASKS_REF, &merge_oid, Some(l))?;
                        Some(merge_oid)
                    }
                };

                if push {
                    effective_local.filter(|l| remote_oid.as_deref() != Some(l.as_str()))
                } else {
                    None
                }
            };

            if let Some(l) = push_oid {
                match remote::run(dir, &["push", "--no-verify", &remote, &format!("{l}:{TASKS_REF}")]) {
                    Ok(_) => {
                        let _ref_guard = r_lock.lock().unwrap();
                        let _ = update_ref(dir, REMOTE_TASKS_REF, &l, None);
                    }
                    Err(err) if is_non_fast_forward(&err) && attempt < 2 => continue,
                    Err(err) => return Err(err),
                }
            }
            break;
        }
        Ok(())
    })();

    match result {
        Ok(()) => {
            LAST_SYNC.lock().unwrap().insert(
                key,
                SyncRecord { synced_at: Some(now_ms()), error: None, offline: false },
            );
        }
        Err(err) => {
            let offline = is_offline_error(&err);
            let prev_synced = LAST_SYNC.lock().unwrap().get(&key).and_then(|r| r.synced_at);
            LAST_SYNC.lock().unwrap().insert(
                key,
                SyncRecord { synced_at: prev_synced, error: Some(format!("{err:#}")), offline },
            );
        }
    }

    let _ref_guard = r_lock.lock().unwrap();
    let (cfg, map) = read_local_state(dir)?;
    update_count_cache(dir, &cfg, &map);
    let tasks = visible_tasks(map);
    let (me, collaborators) = collaborators(dir, identity, &tasks);
    Ok(TaskBoard { columns: cfg.columns, tasks, collaborators, me, sync: sync_status(dir, true) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("packraven-tasks-{name}-{}", random_hex(4)));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn init_repo(dir: &Path, user: &str) {
        git::run(dir, &["init"]).unwrap();
        git::run(dir, &["config", "user.name", user]).unwrap();
        git::run(dir, &["config", "user.email", &format!("{user}@example.com")]).unwrap();
        fs::write(dir.join("README.md"), "pack\n").unwrap();
        git::run(dir, &["add", "README.md"]).unwrap();
        git::run(dir, &["commit", "-m", "init"]).unwrap();
    }

    fn id(name: &str) -> Identity {
        Identity { name: name.into(), email: format!("{name}@example.com") }
    }

    #[test]
    fn crud_never_dirties_working_tree() {
        let dir = temp_dir("crud");
        init_repo(&dir, "alice");

        let (task, board) = create_task(
            &dir,
            &id("alice"),
            NewTask {
                title: "Fix server crash".into(),
                notes: "Check Sound Physics".into(),
                status: Some("todo".into()),
                priority: TaskPriority::Critical,
                tags: vec!["Bug".into(), "performance".into(), "bug".into()],
                target_version: Some("v0.1.0".into()),
                assignee: Some("alice".into()),
                links: vec![TaskLink { kind: TaskLinkKind::File, target: "packraven.toml".into() }],
                subtasks: vec!["Reproduce".into(), "Override".into()],
            },
        )
        .unwrap();

        assert_eq!(board.columns.len(), 3);
        assert_eq!(board.tasks.len(), 1);
        assert_eq!(task.target_version.as_deref(), Some("0.1.0"));
        assert_eq!(task.priority, TaskPriority::Critical);
        assert_eq!(task.tags, vec!["bug", "performance"]);
        assert!(git::changed_files(&dir).is_empty(), "working tree must stay clean");
        assert_eq!(open_count(&dir), 1);

        // Custom column creation and safe reassignment on column removal.
        let mut cols = board.columns.clone();
        cols.insert(2, TaskColumn { id: "review".into(), title: "Review".into(), done: false });
        let board = set_columns(&dir, &id("alice"), cols).unwrap();
        assert_eq!(board.columns.len(), 4);
        update_task(&dir, &id("alice"), &task.id, TaskPatch { status: Some("review".into()), ..Default::default() }).unwrap();
        let board = set_columns(&dir, &id("alice"), default_columns()).unwrap();
        assert_eq!(board.tasks[0].status, "todo");

        let open_for_v = open_tasks_for_version(&dir, "0.1.0").unwrap();
        assert_eq!(open_for_v.len(), 1);

        // JSON null clears nullable fields while omitted fields stay intact.
        let clear_patch: TaskPatch = serde_json::from_str(r#"{"assignee":null,"priority":"high"}"#).unwrap();
        let board = update_task(&dir, &id("alice"), &task.id, clear_patch).unwrap();
        assert_eq!(board.tasks[0].assignee, None);
        assert_eq!(board.tasks[0].priority, TaskPriority::High);
        assert_eq!(board.tasks[0].target_version.as_deref(), Some("0.1.0"));

        // Archiving removes the task from open_count and open_tasks_for_version without deleting it.
        let board = archive_tasks(&dir, &id("alice"), std::slice::from_ref(&task.id), true).unwrap();
        assert!(board.tasks[0].archived);
        assert_eq!(open_count(&dir), 0);
        assert!(open_tasks_for_version(&dir, "0.1.0").unwrap().is_empty());

        let board = archive_tasks(&dir, &id("alice"), std::slice::from_ref(&task.id), false).unwrap();
        assert!(!board.tasks[0].archived);
        assert_eq!(open_count(&dir), 1);

        let board = update_task(
            &dir,
            &id("alice"),
            &task.id,
            TaskPatch { status: Some("done".into()), ..Default::default() },
        )
        .unwrap();
        assert_eq!(board.tasks[0].status, "done");
        assert_eq!(open_count(&dir), 0);
        assert!(open_tasks_for_version(&dir, "0.1.0").unwrap().is_empty());

        let board = delete_task(&dir, &id("alice"), &task.id).unwrap();
        assert!(board.tasks.is_empty());
        assert!(git::changed_files(&dir).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn merges_concurrent_edits_across_clones_and_propagates_deletes() {
        let root = temp_dir("sync");
        let bare = root.join("origin.git");
        let alice = root.join("alice");
        let bob = root.join("bob");
        fs::create_dir_all(&bare).unwrap();
        git::run(&bare, &["init", "--bare"]).unwrap();

        fs::create_dir_all(&alice).unwrap();
        init_repo(&alice, "alice");
        git::run(&alice, &["remote", "add", "origin", bare.to_str().unwrap()]).unwrap();
        git::run(&alice, &["push", "-u", "origin", "HEAD"]).unwrap();

        git::run(&root, &["clone", bare.to_str().unwrap(), bob.to_str().unwrap()]).unwrap();
        git::run(&bob, &["config", "user.name", "bob"]).unwrap();
        git::run(&bob, &["config", "user.email", "bob@example.com"]).unwrap();

        // Alice creates two tasks and syncs (first-time push when remote has no tasks ref).
        let (t1, _) = create_task(
            &alice,
            &id("alice"),
            NewTask {
                title: "Balance loot".into(),
                target_version: Some("0.1.0".into()),
                subtasks: vec!["Step A".into()],
                ..Default::default()
            },
        )
        .unwrap();
        let (t2, _) = create_task(
            &alice,
            &id("alice"),
            NewTask { title: "Remove stale config".into(), ..Default::default() },
        )
        .unwrap();
        let alice_board = sync_board(&alice, &id("alice"), true).unwrap();
        assert_eq!(alice_board.sync.unpushed, 0);
        assert!(alice_board.sync.error.is_none());

        // Bob pulls tasks without touching main branch.
        let bob_board = sync_board(&bob, &id("bob"), false).unwrap();
        assert_eq!(bob_board.tasks.len(), 2);

        // Concurrent offline edits:
        // Alice moves t1 to doing and deletes t2.
        update_task(&alice, &id("alice"), &t1.id, TaskPatch { status: Some("doing".into()), ..Default::default() }).unwrap();
        delete_task(&alice, &id("alice"), &t2.id).unwrap();

        // Bob edits t1's notes and adds a brand-new task t3.
        std::thread::sleep(std::time::Duration::from_millis(5));
        update_task(&bob, &id("bob"), &t1.id, TaskPatch { notes: Some("Updated bastion weights".into()), ..Default::default() }).unwrap();
        let (t3, _) = create_task(&bob, &id("bob"), NewTask { title: "Test shaders".into(), ..Default::default() }).unwrap();

        // Alice pushes first, then Bob syncs (diverged merge + push), then Alice pulls.
        sync_board(&alice, &id("alice"), true).unwrap();
        let bob_merged = sync_board(&bob, &id("bob"), true).unwrap();
        assert_eq!(bob_merged.sync.unpushed, 0);
        assert!(bob_merged.sync.error.is_none());

        let alice_final = sync_board(&alice, &id("alice"), true).unwrap();
        assert_eq!(alice_final.tasks.len(), 2);
        let merged_t1 = alice_final.tasks.iter().find(|t| t.id == t1.id).unwrap();
        assert_eq!(merged_t1.status, "doing");
        assert_eq!(merged_t1.notes, "Updated bastion weights");
        assert!(alice_final.tasks.iter().any(|t| t.id == t3.id));
        assert!(!alice_final.tasks.iter().any(|t| t.id == t2.id));

        // Batch defer t1 to 0.2.0.
        let deferred = defer_tasks(&alice, &id("alice"), std::slice::from_ref(&t1.id), Some("v0.2.0".into())).unwrap();
        assert_eq!(deferred.tasks.iter().find(|t| t.id == t1.id).unwrap().target_version.as_deref(), Some("0.2.0"));

        assert!(git::changed_files(&alice).is_empty());
        assert!(git::changed_files(&bob).is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn open_tasks_for_version_includes_unfinished_earlier_versions_only() {
        let dir = temp_dir("carryover");
        init_repo(&dir, "alice");
        let who = id("alice");

        let (exact, _) = create_task(&dir, &who, NewTask { title: "Current release fix".into(), target_version: Some("0.4.10".into()), ..Default::default() }).unwrap();
        let (earlier_open, _) = create_task(&dir, &who, NewTask { title: "Missed 0.4.9 fix".into(), target_version: Some("0.4.9".into()), ..Default::default() }).unwrap();
        let (prerelease_open, _) = create_task(&dir, &who, NewTask { title: "Beta carry-over".into(), target_version: Some("0.4.10-beta.1".into()), ..Default::default() }).unwrap();
        let (earlier_done, _) = create_task(&dir, &who, NewTask { title: "Shipped in 0.4.3".into(), status: Some("done".into()), target_version: Some("0.4.3".into()), ..Default::default() }).unwrap();
        let (earlier_archived, _) = create_task(&dir, &who, NewTask { title: "Archived old task".into(), target_version: Some("0.4.2".into()), ..Default::default() }).unwrap();
        archive_tasks(&dir, &who, std::slice::from_ref(&earlier_archived.id), true).unwrap();
        let (future, _) = create_task(&dir, &who, NewTask { title: "Next release work".into(), target_version: Some("0.4.11".into()), ..Default::default() }).unwrap();
        let (backlog, _) = create_task(&dir, &who, NewTask { title: "Unversioned idea".into(), ..Default::default() }).unwrap();

        let for_release = open_tasks_for_version(&dir, "0.4.10").unwrap();
        let ids: HashSet<&str> = for_release.iter().map(|t| t.id.as_str()).collect();
        assert!(ids.contains(exact.id.as_str()));
        assert!(ids.contains(earlier_open.id.as_str()));
        assert!(ids.contains(prerelease_open.id.as_str()));
        assert!(!ids.contains(earlier_done.id.as_str()));
        assert!(!ids.contains(earlier_archived.id.as_str()));
        assert!(!ids.contains(future.id.as_str()));
        assert!(!ids.contains(backlog.id.as_str()));

        let _ = fs::remove_dir_all(&dir);
    }
}
