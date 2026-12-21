use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

use crate::git::{self, Identity};
use crate::jobs::Log;
use crate::modsync::{self, ModConflict, ModCounts, Prefer};
use crate::pack::LOCKFILE;
use crate::remote;

const MAX_DIFF_BYTES: usize = 400_000;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub path: String,
    pub orig_path: Option<String>,
    pub status: char,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub has_commits: bool,
    pub has_remote: bool,
    pub merging: bool,
    pub merge_message: Option<String>,
    pub staged: Vec<FileChange>,
    pub unstaged: Vec<FileChange>,
    pub conflicted: Vec<FileChange>,
    pub tracked_ignored: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub author: String,
    pub when: String,
    pub subject: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diff {
    pub text: String,
    pub binary: bool,
    pub truncated: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CommitFile {
    pub path: String,
    pub orig_path: Option<String>,
    pub status: char,
    pub patch: String,
    pub binary: bool,
    pub truncated: bool,
    pub omitted: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitDetail {
    pub hash: String,
    pub short: String,
    pub author: String,
    pub when: String,
    pub subject: String,
    pub body: String,
    pub files: Vec<CommitFile>,
    pub truncated: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteBranch {
    pub remote: String,
    pub name: String,
    pub full: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BranchList {
    pub has_git: bool,
    pub has_commits: bool,
    pub detached: bool,
    pub current: Option<String>,
    pub local: Vec<String>,
    pub upstreams: HashMap<String, String>,
    pub remote: Vec<RemoteBranch>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SwitchResult {
    pub branch: String,
    pub restored_mods: bool,
    pub stashed: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeleteBranchResult {
    pub deleted: bool,
    pub unmerged: bool,
    pub remote_deleted: bool,
    pub remote_warning: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StashEntry {
    #[serde(rename = "ref")]
    pub reference: String,
    pub message: String,
    pub when: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StashApplyResult {
    pub conflicts: Vec<String>,
    pub restored_mods: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergePreview {
    pub source: String,
    pub target: String,
    pub already_up_to_date: bool,
    pub fast_forward: bool,
    pub incoming: Option<ModCounts>,
    pub conflicts: Vec<ModConflict>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum MergeOutcome {
    UpToDate,
    FastForward,
    Merged,
    Conflicts,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MergeResult {
    pub outcome: MergeOutcome,
    pub conflicted_files: Vec<String>,
    pub restored_mods: bool,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ConflictChoice {
    Ours,
    Theirs,
}

pub(crate) type IndexStamp = (u64, Option<SystemTime>, Vec<u8>);

struct TrackedIgnoredCache {
    index_stamp: IndexStamp,
    tracked_dirs: Vec<String>,
    rules_hash: [u8; 20],
    files: Vec<String>,
}

struct ExcludesFiles {
    config_hash: [u8; 20],
    paths: Vec<PathBuf>,
}

static TRACKED_IGNORED_CACHE: OnceLock<Mutex<HashMap<PathBuf, TrackedIgnoredCache>>> = OnceLock::new();
static EXCLUDES_FILES: OnceLock<Mutex<HashMap<PathBuf, ExcludesFiles>>> = OnceLock::new();

fn tracked_ignored_cache() -> &'static Mutex<HashMap<PathBuf, TrackedIgnoredCache>> {
    TRACKED_IGNORED_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

// Git rewrites .git/index through a lock file and ends it with a checksum (all zeros under
// index.skipHash), so its length, mtime and last 32 bytes together change on every write.
pub(crate) fn index_stamp(git_dir: &Path) -> Option<IndexStamp> {
    let mut file = std::fs::File::open(git_dir.join("index")).ok()?;
    let meta = file.metadata().ok()?;
    let len = meta.len();
    let tail_len = len.min(32) as usize;
    file.seek(SeekFrom::End(-(tail_len as i64))).ok()?;
    let mut tail = vec![0u8; tail_len];
    file.read_exact(&mut tail).ok()?;
    Some((len, meta.modified().ok(), tail))
}

fn xdg_git_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| dirs::home_dir().map(|home| home.join(".config"))).map(|config| config.join("git"))
}

// We only ask git for core.excludesFile again when a config file that could set it changes.
fn excludes_files(dir: &Path) -> Vec<PathBuf> {
    let mut hasher = Sha1::new();
    let mut configs = vec![dir.join(".git/config")];
    configs.extend(dirs::home_dir().map(|home| home.join(".gitconfig")));
    configs.extend(xdg_git_dir().map(|git| git.join("config")));
    for path in &configs {
        hash_ignore_file(&mut hasher, &path.to_string_lossy(), path);
    }
    let config_hash: [u8; 20] = hasher.finalize().into();
    let cache = EXCLUDES_FILES.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(entry) = cache.lock().unwrap().get(dir)
        && entry.config_hash == config_hash
    {
        return entry.paths.clone();
    }
    let mut paths = Vec::new();
    if let Ok(out) = git::run(dir, &["config", "--path", "--get", "core.excludesfile"]) {
        let trimmed = out.trim();
        if !trimmed.is_empty() {
            paths.push(PathBuf::from(trimmed));
        }
    }
    paths.extend(xdg_git_dir().map(|git| git.join("ignore")));
    cache.lock().unwrap().insert(dir.to_path_buf(), ExcludesFiles { config_hash, paths: paths.clone() });
    paths
}

pub(crate) fn hash_ignore_file(hasher: &mut Sha1, label: &str, path: &Path) {
    hasher.update(label.as_bytes());
    hasher.update([0]);
    match std::fs::read(path) {
        Ok(bytes) => {
            hasher.update([1]);
            hasher.update((bytes.len() as u64).to_le_bytes());
            hasher.update(&bytes);
        }
        Err(_) => hasher.update([0]),
    }
}

/// Hashes the ignore rules that apply across the whole repository: info/exclude, the repository
/// config, and the global excludes file.
pub(crate) fn hash_repo_ignore_rules(hasher: &mut Sha1, dir: &Path) {
    let git_dir = dir.join(".git");
    hash_ignore_file(hasher, "info/exclude", &git_dir.join("info/exclude"));
    hash_ignore_file(hasher, "config", &git_dir.join("config"));
    for path in excludes_files(dir) {
        hash_ignore_file(hasher, &path.to_string_lossy(), &path);
    }
}

fn ignore_rules_hash(dir: &Path, tracked_dirs: &[String]) -> [u8; 20] {
    let mut hasher = Sha1::new();
    hash_repo_ignore_rules(&mut hasher, dir);
    for parent in tracked_dirs {
        let rel = if parent.is_empty() { ".gitignore".to_string() } else { format!("{parent}/.gitignore") };
        hash_ignore_file(&mut hasher, &rel, &dir.join(&rel));
    }
    hasher.finalize().into()
}

// A tracked file can only become ignored through a .gitignore in one of its folders, whether git
// tracks, ignores or doesn't know that .gitignore, so we watch every folder holding a tracked file.
fn tracked_dirs(dir: &Path) -> Result<Vec<String>> {
    let mut dirs = BTreeSet::from([String::new()]);
    for file in listed(dir, &["ls-files", "-z"])? {
        let mut end = file.len();
        while let Some(slash) = file[..end].rfind('/') {
            if !dirs.insert(file[..slash].to_string()) {
                break;
            }
            end = slash;
        }
    }
    Ok(dirs.into_iter().collect())
}

fn compute_tracked_ignored(dir: &Path) -> Result<Vec<String>> {
    Ok(tracked_ignored(dir, &[])?.into_iter().filter(|p| !modsync::is_binary(p)).collect())
}

fn cached_tracked_ignored(dir: &Path, stamp: &IndexStamp) -> Option<Vec<String>> {
    let tracked_dirs = {
        let guard = tracked_ignored_cache().lock().unwrap();
        guard.get(dir).filter(|entry| &entry.index_stamp == stamp)?.tracked_dirs.clone()
    };
    let hash = ignore_rules_hash(dir, &tracked_dirs);
    let guard = tracked_ignored_cache().lock().unwrap();
    guard.get(dir).filter(|entry| &entry.index_stamp == stamp && entry.rules_hash == hash).map(|entry| entry.files.clone())
}

fn refresh_tracked_ignored(dir: &Path, stamp: Option<IndexStamp>) -> Result<Vec<String>> {
    let Some(stamp) = stamp else { return compute_tracked_ignored(dir) };
    let (files, tracked_dirs) = std::thread::scope(|scope| {
        let tracked_dirs = scope.spawn(|| tracked_dirs(dir));
        (compute_tracked_ignored(dir), tracked_dirs.join().unwrap())
    });
    let files = files?;
    // If the index changed while git listed files, the listing may already be stale.
    if let Ok(tracked_dirs) = tracked_dirs
        && index_stamp(&dir.join(".git")).as_ref() == Some(&stamp)
    {
        let rules_hash = ignore_rules_hash(dir, &tracked_dirs);
        tracked_ignored_cache().lock().unwrap().insert(dir.to_path_buf(), TrackedIgnoredCache { index_stamp: stamp, tracked_dirs, rules_hash, files: files.clone() });
    }
    Ok(files)
}

pub fn status(dir: &Path) -> Result<Status> {
    let git_dir = dir.join(".git");
    let stamp = if git_dir.is_dir() { index_stamp(&git_dir) } else { None };

    let (out, remote, tracked_ignored) = std::thread::scope(|scope| {
        let status_run = scope.spawn(|| git::run(dir, &["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=all"]));
        let remote_run = scope.spawn(|| git::run(dir, &["remote"]));
        let tracked_ignored = match stamp.as_ref().and_then(|stamp| cached_tracked_ignored(dir, stamp)) {
            Some(files) => Ok(files),
            None => refresh_tracked_ignored(dir, stamp.clone()),
        };
        (status_run.join().unwrap(), remote_run.join().unwrap(), tracked_ignored)
    });

    let out = out?;
    let mut status = Status { has_remote: !remote?.trim().is_empty(), ..Default::default() };
    let mut records = out.split('\0').filter(|r| !r.is_empty());
    while let Some(record) = records.next() {
        if let Some(header) = record.strip_prefix("# ") {
            let (key, value) = header.split_once(' ').unwrap_or((header, ""));
            match key {
                "branch.oid" => status.has_commits = value != "(initial)",
                "branch.head" => status.branch = Some(value.to_string()).filter(|v| v != "(detached)"),
                "branch.upstream" => status.upstream = Some(value.to_string()),
                "branch.ab" => {
                    for part in value.split_whitespace() {
                        if let Some(n) = part.strip_prefix('+') {
                            status.ahead = n.parse().unwrap_or(0);
                        } else if let Some(n) = part.strip_prefix('-') {
                            status.behind = n.parse().unwrap_or(0);
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        let kind = record.chars().next().unwrap_or(' ');
        match kind {
            '?' => status.unstaged.push(FileChange { path: record[2..].to_string(), orig_path: None, status: '?' }),
            '1' | '2' => {
                let fields: Vec<&str> = record.splitn(if kind == '1' { 9 } else { 10 }, ' ').collect();
                let xy: Vec<char> = fields[1].chars().collect();
                let path = fields.last().copied().unwrap_or_default().to_string();
                let orig_path = if kind == '2' { records.next().map(String::from) } else { None };
                if xy[0] != '.' {
                    status.staged.push(FileChange { path: path.clone(), orig_path: orig_path.clone(), status: xy[0] });
                }
                if xy[1] != '.' {
                    status.unstaged.push(FileChange { path, orig_path, status: xy[1] });
                }
            }
            'u' => {
                let path = record.splitn(11, ' ').last().unwrap_or_default().to_string();
                status.conflicted.push(FileChange { path, orig_path: None, status: 'U' });
            }
            _ => {}
        }
    }

    status.tracked_ignored = tracked_ignored?;
    status.merging = is_merging(dir);
    if status.merging {
        status.merge_message = read_merge_message(dir);
    }
    Ok(status)
}

pub fn diff(dir: &Path, path: &str, staged: bool, untracked: bool) -> Result<Diff> {
    let text = if untracked {
        let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
        git::run_accepting(dir, &["diff", "--no-color", "--no-index", "--", null, path], &[0, 1])?
    } else if staged {
        git::run(dir, &["diff", "--no-color", "--cached", "--", path])?
    } else {
        git::run(dir, &["diff", "--no-color", "--", path])?
    };
    let binary = text.lines().any(|l| l.starts_with("Binary files "));
    let truncated = text.len() > MAX_DIFF_BYTES;
    let text = if truncated { text[..text.floor_char_boundary(MAX_DIFF_BYTES)].to_string() } else { text };
    Ok(Diff { text, binary, truncated })
}

const MAX_BLOB_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum Version {
    Head,
    Index,
}

/// Returns a file's bytes as HEAD or the index has them.
pub fn blob(dir: &Path, path: &str, version: Version) -> Result<Vec<u8>> {
    let object = match version {
        Version::Head => format!("HEAD:{path}"),
        Version::Index => format!(":{path}"),
    };
    let size: u64 = git::run(dir, &["cat-file", "-s", &object])?.trim().parse()?;
    if size > MAX_BLOB_BYTES {
        bail!("{path} is too large to show here");
    }
    git::run_bytes(dir, &["cat-file", "blob", &object])
}

#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum LineAction {
    Stage,
    Unstage,
    Discard,
}

/// Stages, unstages or discards the chosen lines of `diff`, which indexes `selected` by line.
/// We apply a patch built from the diff you saw, so if the file changed since, git refuses it
/// instead of applying lines you didn't pick.
pub fn apply_lines(dir: &Path, path: &str, diff: &str, selected: &[usize], action: LineAction) -> Result<()> {
    let Some(patch) = partial_patch(path, diff, &selected.iter().copied().collect(), action != LineAction::Stage) else {
        bail!("Select some added or removed lines first.");
    };
    let args: &[&str] = match action {
        LineAction::Stage => &["apply", "--cached", "--whitespace=nowarn", "-"],
        LineAction::Unstage => &["apply", "--cached", "--reverse", "--whitespace=nowarn", "-"],
        LineAction::Discard => &["apply", "--reverse", "--whitespace=nowarn", "-"],
    };
    git::run_with_input(dir, args, &patch).map(|_| ()).context("The file changed since packraven showed this diff, so it couldn't apply those lines. Pick them again.")
}

struct Hunk {
    old_start: usize,
    new_start: usize,
    body: Vec<String>,
    old_count: usize,
    new_count: usize,
}

fn hunk_starts(header: &str) -> Option<(usize, usize)> {
    let mut ranges = header.strip_prefix("@@ -")?.split_whitespace();
    let start = |range: &str| range.split(',').next()?.parse().ok();
    Some((start(ranges.next()?)?, start(ranges.next()?.strip_prefix('+')?)?))
}

// A count of zero puts a hunk's start on the line before it, so we convert to and from the first
// line the hunk touches when we move a start across sides.
fn first_line(start: usize, count: usize) -> usize {
    if count == 0 { start + 1 } else { start }
}

fn start_for(first: usize, count: usize) -> usize {
    if count == 0 { first.saturating_sub(1) } else { first }
}

fn quote_path(path: &str) -> String {
    let mut quoted = String::from("\"");
    for c in path.chars() {
        match c {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\t' => quoted.push_str("\\t"),
            '\n' => quoted.push_str("\\n"),
            _ => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// Builds a patch holding only the selected change lines. Forward patches apply to the diff's old
/// side, so unselected removals stay as context and unselected additions drop out. Reverse patches
/// apply backwards to the new side, so it's the other way around.
fn partial_patch(path: &str, diff: &str, selected: &HashSet<usize>, reverse: bool) -> Option<String> {
    let lines: Vec<&str> = diff.split('\n').collect();
    let mode_of = |prefix: &str| lines.iter().take_while(|l| !l.starts_with("@@")).find_map(|l| l.strip_prefix(prefix)).map(str::to_string);
    let (new_mode, deleted_mode) = (mode_of("new file mode "), mode_of("deleted file mode "));

    let mut hunks = Vec::new();
    let mut current: Option<(Hunk, bool)> = None;
    let mut kept_last = false;
    for (index, line) in lines.iter().enumerate() {
        if line.starts_with("@@") {
            hunks.extend(current.take().filter(|(_, picked)| *picked).map(|(hunk, _)| hunk));
            let (old_start, new_start) = hunk_starts(line)?;
            current = Some((Hunk { old_start, new_start, body: Vec::new(), old_count: 0, new_count: 0 }, false));
            continue;
        }
        let Some((hunk, picked)) = current.as_mut() else { continue };
        let chosen = selected.contains(&index);
        let kept = match line.chars().next() {
            Some('\\') => {
                if kept_last {
                    hunk.body.push(line.to_string());
                }
                continue;
            }
            Some('+') if chosen => Some(('+', true)),
            Some('-') if chosen => Some(('-', true)),
            Some('+') => reverse.then_some((' ', false)),
            Some('-') => (!reverse).then_some((' ', false)),
            Some(' ') => Some((' ', false)),
            _ => None,
        };
        kept_last = kept.is_some();
        if let Some((sign, change)) = kept {
            *picked |= change;
            hunk.body.push(format!("{sign}{}", &line[1..]));
            match sign {
                '+' => hunk.new_count += 1,
                '-' => hunk.old_count += 1,
                _ => {
                    hunk.old_count += 1;
                    hunk.new_count += 1;
                }
            }
        }
    }
    hunks.extend(current.take().filter(|(_, picked)| *picked).map(|(hunk, _)| hunk));
    if hunks.is_empty() {
        return None;
    }

    // The side the patch applies to keeps its line numbers, and we shift the other side by what
    // the hunks before it add or remove.
    let mut shift: isize = 0;
    for hunk in &mut hunks {
        if reverse {
            let first = first_line(hunk.new_start, hunk.new_count) as isize - shift;
            hunk.old_start = start_for(first.max(1) as usize, hunk.old_count);
        } else {
            let first = first_line(hunk.old_start, hunk.old_count) as isize + shift;
            hunk.new_start = start_for(first.max(1) as usize, hunk.new_count);
        }
        shift += hunk.new_count as isize - hunk.old_count as isize;
    }

    let old_empty = hunks.iter().all(|h| h.old_count == 0);
    let new_empty = hunks.iter().all(|h| h.new_count == 0);
    let (a, b) = (quote_path(&format!("a/{path}")), quote_path(&format!("b/{path}")));
    let mut patch = format!("diff --git {a} {b}\n");
    match (&new_mode, &deleted_mode) {
        (Some(mode), _) if old_empty => patch.push_str(&format!("new file mode {mode}\n--- /dev/null\n+++ {b}\n")),
        (_, Some(mode)) if new_empty => patch.push_str(&format!("deleted file mode {mode}\n--- {a}\n+++ /dev/null\n")),
        _ => patch.push_str(&format!("--- {a}\n+++ {b}\n")),
    }
    for hunk in hunks {
        patch.push_str(&format!("@@ -{},{} +{},{} @@\n", hunk.old_start, hunk.old_count, hunk.new_start, hunk.new_count));
        for line in hunk.body {
            patch.push_str(&line);
            patch.push('\n');
        }
    }
    Some(patch)
}

pub fn stage(dir: &Path, paths: &[String]) -> Result<()> {
    for chunk in paths.chunks(200) {
        let mut args = vec!["add", "-A", "--"];
        args.extend(chunk.iter().map(String::as_str));
        git::run(dir, &args)?;
    }
    Ok(())
}

pub fn unstage(dir: &Path, paths: &[String]) -> Result<()> {
    let has_head = git::run(dir, &["rev-parse", "-q", "--verify", "HEAD"]).is_ok();
    for chunk in paths.chunks(200) {
        let mut args = if has_head { vec!["restore", "--staged", "--"] } else { vec!["rm", "--cached", "-r", "--quiet", "--"] };
        args.extend(chunk.iter().map(String::as_str));
        git::run(dir, &args)?;
    }
    Ok(())
}

pub fn discard(dir: &Path, tracked: &[String], untracked: &[String]) -> Result<()> {
    for chunk in tracked.chunks(200) {
        let mut args = vec!["restore", "--worktree", "--"];
        args.extend(chunk.iter().map(String::as_str));
        git::run(dir, &args)?;
    }
    for chunk in untracked.chunks(200) {
        let mut args = vec!["clean", "-f", "-q", "--"];
        args.extend(chunk.iter().map(String::as_str));
        git::run(dir, &args)?;
    }
    Ok(())
}

fn escape_glob(text: &str) -> String {
    let mut escaped = String::new();
    for c in text.chars() {
        if matches!(c, '*' | '?' | '[' | '\\' | '!' | '#') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

// Git strips unescaped trailing spaces from .gitignore lines.
fn keep_trailing_space(mut line: String) -> String {
    if line.ends_with(' ') {
        line.insert(line.len() - 1, '\\');
    }
    line
}

fn ignore_pattern(path: &str, is_dir: bool) -> String {
    let pattern = keep_trailing_space(format!("/{}", escape_glob(path)));
    if is_dir { format!("{pattern}/") } else { pattern }
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct IgnoreOption {
    pub label: String,
    pub patterns: Vec<String>,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct IgnorePreview {
    pub untracked: Vec<String>,
    pub tracked: Vec<String>,
}

pub fn ignore_options(dir: &Path, paths: &[String]) -> Result<Vec<IgnoreOption>> {
    let dirs = paths.iter().map(|p| Ok(crate::files::resolve(dir, p)?.is_dir())).collect::<Result<Vec<_>>>()?;
    Ok(ignore_options_for(paths, &dirs))
}

// We list the exact match for your selection first, then wider patterns, from one folder's files
// of a type up to that type everywhere.
fn ignore_options_for(paths: &[String], dirs: &[bool]) -> Vec<IgnoreOption> {
    if paths.is_empty() {
        return Vec::new();
    }
    let noun = match (paths.len(), dirs.iter().all(|d| *d), dirs.iter().any(|d| *d)) {
        (1, true, _) => "this folder".to_string(),
        (1, ..) => "this file".to_string(),
        (n, true, _) => format!("these {n} folders"),
        (n, _, true) => format!("these {n} items"),
        (n, ..) => format!("these {n} files"),
    };
    let mut options = vec![IgnoreOption { label: format!("Only {noun}"), patterns: paths.iter().zip(dirs).map(|(p, d)| ignore_pattern(p, *d)).collect() }];
    let parent = |path: &str| path.rsplit_once('/').map_or("", |(dir, _)| dir).to_string();
    let extension = |path: &str| path.rsplit('/').next().and_then(|name| name.rsplit_once('.')).map(|(stem, ext)| (stem, ext.to_string())).filter(|(stem, ext)| !stem.is_empty() && !ext.is_empty()).map(|(_, ext)| ext);
    let files_only = !dirs.iter().any(|d| *d);
    let common_ext = files_only.then(|| extension(&paths[0])).flatten().filter(|ext| paths.iter().all(|p| extension(p).as_deref() == Some(ext)));
    let parents: Vec<String> = paths.iter().map(|p| parent(p)).collect();
    let same_parent = parents.iter().all(|p| *p == parents[0]).then(|| parents[0].clone()).filter(|p| !p.is_empty());
    let ancestor = parents.iter().skip(1).fold(parents[0].clone(), |common, p| common_dir(&common, p));
    let mut push = |label: String, pattern: String| {
        if !options.iter().any(|o| o.patterns == [pattern.as_str()]) {
            options.push(IgnoreOption { label, patterns: vec![pattern] });
        }
    };
    if let Some(ext) = &common_ext {
        match &same_parent {
            Some(dir) => push(format!("All .{ext} files in {dir}/"), keep_trailing_space(format!("/{}/*.{}", escape_glob(dir), escape_glob(ext)))),
            None if !ancestor.is_empty() => push(format!("All .{ext} files under {ancestor}/"), keep_trailing_space(format!("/{}/**/*.{}", escape_glob(&ancestor), escape_glob(ext)))),
            None => {}
        }
    }
    if !ancestor.is_empty() {
        push(format!("Everything in {ancestor}/"), ignore_pattern(&ancestor, true));
    }
    if let Some(ext) = &common_ext {
        push(format!("All .{ext} files anywhere"), keep_trailing_space(format!("*.{}", escape_glob(ext))));
    }
    options
}

fn common_dir(a: &str, b: &str) -> String {
    a.split('/').zip(b.split('/')).take_while(|(x, y)| x == y).map(|(x, _)| x).collect::<Vec<_>>().join("/")
}

fn exclude_args(patterns: &[String]) -> Vec<String> {
    patterns.iter().map(|p| p.trim_start()).filter(|p| !p.trim().is_empty() && !p.starts_with('#')).map(|p| format!("--exclude={p}")).collect()
}

fn listed(dir: &Path, args: &[&str]) -> Result<Vec<String>> {
    Ok(git::run(dir, args)?.split('\0').filter(|p| !p.is_empty()).map(String::from).collect())
}

fn tracked_matching(dir: &Path, excludes: &[String]) -> Result<Vec<String>> {
    let mut args = vec!["ls-files", "-z", "-c", "-i"];
    args.extend(excludes.iter().map(String::as_str));
    listed(dir, &args)
}

// We list the untracked files git shows before and after adding the patterns, so we can leave
// out files your .gitignore already covers.
pub fn ignore_preview(dir: &Path, patterns: &[String]) -> Result<IgnorePreview> {
    let excludes = exclude_args(patterns);
    if excludes.is_empty() {
        return Ok(IgnorePreview::default());
    }
    let before = listed(dir, &["ls-files", "-z", "-o", "--exclude-standard"])?;
    let mut args = vec!["ls-files", "-z", "-o", "--exclude-standard"];
    args.extend(excludes.iter().map(String::as_str));
    let after: HashSet<String> = listed(dir, &args)?.into_iter().collect();
    Ok(IgnorePreview { untracked: before.into_iter().filter(|p| !after.contains(p)).collect(), tracked: tracked_matching(dir, &excludes)? })
}

/// Returns the tracked files the new patterns match, since .gitignore doesn't affect those.
pub fn ignore(dir: &Path, patterns: &[String]) -> Result<Vec<String>> {
    let excludes = exclude_args(patterns);
    if excludes.is_empty() {
        bail!("Enter a pattern to add.");
    }
    let lines: Vec<&str> = patterns.iter().map(|p| p.trim_start()).filter(|p| !p.trim().is_empty()).collect();
    crate::setup::ensure_lines(&dir.join(".gitignore"), &lines)?;
    tracked_matching(dir, &excludes)
}

// Git keeps tracking a file after a .gitignore pattern starts to match it. We leave out the jars
// you commit directly, since mods/*.jar matches those on purpose.
fn tracked_ignored(dir: &Path, paths: &[String]) -> Result<Vec<String>> {
    let mut args = vec!["--literal-pathspecs", "ls-files", "-z", "-c", "-i", "--exclude-standard", "--"];
    args.extend(paths.iter().map(String::as_str));
    listed(dir, &args)
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UntrackPreview {
    pub ignored: Vec<String>,
    pub uncovered: Vec<String>,
}

/// Splits the tracked files under `paths` by whether .gitignore covers them, since an uncovered
/// file would show up again as a new file once you stop tracking it.
pub fn untrack_preview(dir: &Path, paths: &[String]) -> Result<UntrackPreview> {
    if paths.is_empty() {
        return Ok(UntrackPreview::default());
    }
    let mut args = vec!["--literal-pathspecs", "ls-files", "-z", "-c", "--"];
    args.extend(paths.iter().map(String::as_str));
    let ignored: HashSet<String> = tracked_ignored(dir, paths)?.into_iter().collect();
    let (ignored, uncovered) = listed(dir, &args)?.into_iter().partition(|p| ignored.contains(p));
    Ok(UntrackPreview { ignored, uncovered })
}

/// Returns the paths .gitignore still leaves out, since git can't re-include a file whose folder
/// a pattern excludes.
pub fn keep_tracking(dir: &Path, paths: &[String]) -> Result<Vec<String>> {
    let lines: Vec<String> = paths.iter().map(|p| format!("!{}", ignore_pattern(p, false))).collect();
    crate::setup::ensure_lines(&dir.join(".gitignore"), &lines.iter().map(String::as_str).collect::<Vec<_>>())?;
    tracked_ignored(dir, paths)
}

pub fn untrack(dir: &Path, paths: &[String]) -> Result<()> {
    for chunk in paths.chunks(200) {
        let mut args = vec!["rm", "-r", "--cached", "--quiet", "--"];
        args.extend(chunk.iter().map(String::as_str));
        git::run(dir, &args)?;
    }
    Ok(())
}

pub fn recent_commits(dir: &Path, count: usize) -> Vec<Commit> {
    let format = "--format=%H%x1f%h%x1f%an%x1f%ar%x1f%s%x1e";
    let Ok(out) = git::run(dir, &["log", &format!("-n{count}"), format]) else { return Vec::new() };
    out.split('\x1e')
        .filter_map(|record| {
            let mut fields = record.trim_start_matches('\n').split('\x1f');
            Some(Commit {
                hash: fields.next().filter(|h| !h.is_empty())?.to_string(),
                short: fields.next()?.to_string(),
                author: fields.next()?.to_string(),
                when: fields.next()?.to_string(),
                subject: fields.next()?.to_string(),
            })
        })
        .collect()
}

fn patch_target_path(section: &str) -> Option<String> {
    for line in section.lines().take(8) {
        if let Some(rest) = line.strip_prefix("+++ b/") {
            return Some(rest.trim_matches('"').to_string());
        }
        if let Some(rest) = line.strip_prefix("rename to ") {
            return Some(rest.trim_matches('"').to_string());
        }
        if let Some(rest) = line.strip_prefix("copy to ") {
            return Some(rest.trim_matches('"').to_string());
        }
    }
    let header = section.lines().next()?.strip_prefix("diff --git ")?;
    let (_, rhs) = header.rsplit_once(" b/")?;
    Some(rhs.trim_matches('"').to_string())
}

pub fn commit_detail(dir: &Path, hash: &str) -> Result<CommitDetail> {
    let hash = hash.trim();
    if hash.is_empty() {
        bail!("Choose a commit first.");
    }
    let meta = git::run(dir, &["show", "-s", "--format=%H%x1f%h%x1f%an%x1f%ar%x1f%s%x1f%b", hash])?;
    let mut parts = meta.splitn(6, '\x1f');
    let full_hash = parts.next().unwrap_or(hash).trim().to_string();
    let short = parts.next().unwrap_or_default().trim().to_string();
    let author = parts.next().unwrap_or_default().trim().to_string();
    let when = parts.next().unwrap_or_default().trim().to_string();
    let subject = parts.next().unwrap_or_default().trim().to_string();
    let body = parts.next().unwrap_or_default().trim().to_string();

    let status_out = git::run(dir, &["diff-tree", "--no-commit-id", "--name-status", "-r", "-M", "-m", "--first-parent", "--root", "-z", hash])?;
    let mut records = status_out.split('\0').filter(|s| !s.is_empty());
    let mut files = Vec::new();
    while let Some(code) = records.next() {
        let status = code.chars().next().unwrap_or('M');
        let (orig_path, path) = if status == 'R' || status == 'C' {
            let Some(from) = records.next() else { break };
            let Some(to) = records.next() else { break };
            (Some(from.to_string()), to.to_string())
        } else {
            let Some(p) = records.next() else { break };
            (None, p.to_string())
        };
        files.push(CommitFile { path, orig_path, status, patch: String::new(), binary: false, truncated: false, omitted: false });
    }

    let raw_patch = git::run(dir, &["diff-tree", "--no-commit-id", "-p", "-M", "-m", "--first-parent", "--root", "--no-color", hash])?;
    let mut patches_by_path: HashMap<String, String> = HashMap::new();
    let mut current = String::new();
    for line in raw_patch.split_inclusive('\n') {
        if line.starts_with("diff --git ") && !current.is_empty() {
            if let Some(target) = patch_target_path(&current) {
                patches_by_path.insert(target, std::mem::take(&mut current));
            } else {
                current.clear();
            }
        }
        current.push_str(line);
    }
    if !current.is_empty()
        && let Some(target) = patch_target_path(&current)
    {
        patches_by_path.insert(target, current);
    }

    let mut remaining = MAX_DIFF_BYTES;
    let mut any_truncated = false;
    for file in &mut files {
        let Some(patch) = patches_by_path.remove(&file.path) else { continue };
        file.binary = patch.lines().any(|l| l.starts_with("Binary files "));
        if file.binary {
            continue;
        }
        if remaining == 0 {
            file.omitted = true;
            any_truncated = true;
            continue;
        }
        if patch.len() > remaining {
            file.patch = patch[..patch.floor_char_boundary(remaining)].to_string();
            file.truncated = true;
            any_truncated = true;
            remaining = 0;
        } else {
            remaining -= patch.len();
            file.patch = patch;
        }
    }

    Ok(CommitDetail { hash: full_hash, short, author, when, subject, body, files, truncated: any_truncated })
}

async fn git_logged(dir: &Path, args: &[&str], log: &Log) -> Result<()> {
    log.info(format!("git {}", args.join(" ")));
    let mut command = crate::git::async_command();
    command.current_dir(dir).args(args).env("GIT_TERMINAL_PROMPT", "0");
    crate::process::run_logged(command, log).await
}

pub async fn commit(dir: &Path, message: &str, identity: &Identity, log: &Log) -> Result<String> {
    let message = message.trim();
    if message.is_empty() {
        bail!("Write a commit message first.");
    }
    let mut args = identity.config_args();
    args.extend(["commit", "-m", message].map(String::from));
    git_logged(dir, &args.iter().map(String::as_str).collect::<Vec<_>>(), log).await?;
    Ok(format!("Committed \"{}\"", message.lines().next().unwrap_or(message)))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullPreview {
    pub incoming: ModCounts,
    pub conflicts: Vec<ModConflict>,
    pub diverged: bool,
    pub dirty_files: usize,
}

// git status reports a file whose size changed as modified without comparing content, so a lockfile
// checked out with CRLF and rewritten with LF would count as changed. git diff compares content.
fn has_lock_changes(dir: &Path) -> bool {
    git::run(dir, &["diff", "--quiet", "HEAD", "--", LOCKFILE]).is_err()
}

pub async fn pull_preview(dir: &Path) -> Result<PullPreview> {
    if is_merging(dir) {
        bail!("A merge is already in progress. Finish or abort it in Git first.");
    }
    let fetch_dir = dir.to_path_buf();
    tauri::async_runtime::spawn_blocking(move || remote::run(&fetch_dir, &["fetch"])).await??;
    let head_oid = git::run(dir, &["rev-parse", "--verify", "HEAD"])?.trim().to_string();
    let upstream_oid = git::run(dir, &["rev-parse", "--verify", "@{upstream}"])
        .map_err(|_| anyhow!("This branch doesn't have an upstream branch to pull from."))?
        .trim()
        .to_string();
    let merge_base = git::run(dir, &["merge-base", "HEAD", "@{upstream}"])
        .map_err(|_| anyhow!("This branch and its upstream don't share commit history."))?
        .trim()
        .to_string();
    let diverged = upstream_oid != merge_base && head_oid != merge_base;
    let dirty_files = git::changed_files(dir).len();

    let base = modsync::lock_at(dir, &merge_base)?;
    let theirs = modsync::lock_at(dir, "@{upstream}")?;
    let mine = if diverged { modsync::lock_at(dir, "HEAD")? } else { modsync::folder_lock(dir).await? };
    let conflicts = if modsync::mod_counts(&base, &mine).is_empty() { Vec::new() } else { modsync::merge_locks(&base, &mine, &theirs, None).err().unwrap_or_default() };
    Ok(PullPreview { incoming: modsync::mod_counts(&base, &theirs), conflicts, diverged, dirty_files })
}

fn conflict_message(conflicts: &[ModConflict]) -> String {
    let names: Vec<&str> = conflicts.iter().map(|c| c.name.as_str()).collect();
    format!("You and the remote both changed {}. Choose whose versions to keep, then pull again.", names.join(", "))
}

// git's own merge would treat mods.lock.json as text and stop on any nearby edit, so we merge it by
// mod: fast-forward pulls set your uncommitted mod list aside and replay it, while diverged pulls
// merge @{upstream} through the same mod-aware merge flow as branch merges.
pub async fn pull(dir: &Path, prefer: Option<Prefer>, stash: bool, identity: &Identity, log: &Log) -> Result<String> {
    let _guard = modsync::MOD_LIST_GUARD.lock().await;
    if is_merging(dir) {
        bail!("A merge is already in progress. Finish or abort it in Git first.");
    }
    modsync::update_mod_list(dir).await.context("packraven can't pull until the mod list records every mod")?;
    remote::run_logged(dir, &["fetch"], log).await?;
    // Reading the pulled mod list here means a format we can't read stops the pull, not the restore after it.
    let upstream_lock = modsync::lock_at(dir, "@{upstream}")?;

    let head_oid = git::run(dir, &["rev-parse", "--verify", "HEAD"])?.trim().to_string();
    let upstream_oid = git::run(dir, &["rev-parse", "--verify", "@{upstream}"])
        .map_err(|_| anyhow!("This branch doesn't have an upstream branch to pull from."))?
        .trim()
        .to_string();
    let merge_base = git::run(dir, &["merge-base", "HEAD", "@{upstream}"])
        .map_err(|_| anyhow!("This branch and its upstream don't share commit history."))?
        .trim()
        .to_string();
    if upstream_oid == merge_base {
        return Ok("Already up to date".into());
    }
    let diverged = head_oid != merge_base;

    if diverged {
        let base_lock = modsync::lock_at(dir, &merge_base)?;
        let head_lock = modsync::lock_at(dir, "HEAD")?;
        if !modsync::mod_counts(&base_lock, &head_lock).is_empty() && !modsync::mod_counts(&base_lock, &upstream_lock).is_empty() {
            modsync::merge_locks(&base_lock, &head_lock, &upstream_lock, prefer)
                .map_err(|conflicts| anyhow!(conflict_message(&conflicts)))?;
        }
        if !stash && !git::changed_files(dir).is_empty() {
            bail!("You have uncommitted changes and this branch has diverged from the remote. Stash or commit your changes before pulling.");
        }
    }

    let mut stashed = false;
    if stash && !git::changed_files(dir).is_empty() {
        let from = git::branch(dir).unwrap_or_else(|| "HEAD".into());
        let msg = format!("WIP on {from} before pulling");
        let out = git::run(dir, &["stash", "push", "-u", "-m", &msg])?;
        stashed = !out.contains("No local changes to save");
        if stashed {
            log.info("Stashed your uncommitted changes before pulling");
        }
    }

    if diverged {
        let result = merge_ref_inner(dir, "@{upstream}", &merge_base, false, prefer, true, identity, log).await?;
        return match result.outcome {
            MergeOutcome::Conflicts => {
                log.info(format!("Merge stopped with {} conflicted file(s)", result.conflicted_files.len()));
                Ok(if stashed {
                    "Stashed your changes, then pulled with merge conflicts".into()
                } else {
                    "Pulled with merge conflicts".into()
                })
            }
            MergeOutcome::Merged | MergeOutcome::FastForward => Ok(if stashed {
                "Stashed your changes and merged upstream".into()
            } else {
                "Pulled and merged upstream".into()
            }),
            MergeOutcome::UpToDate => Ok("Already up to date".into()),
        };
    }

    let lock_path = dir.join(LOCKFILE);
    let mine_text = has_lock_changes(dir).then(|| std::fs::read_to_string(&lock_path)).transpose()?;
    let merged = match &mine_text {
        Some(text) => {
            let mine = crate::pack::Lockfile::parse(text)?;
            let merged = modsync::merge_locks(&modsync::lock_at(dir, "HEAD")?, &mine, &upstream_lock, prefer)
                .map_err(|conflicts| anyhow!(conflict_message(&conflicts)))?;
            git::run(dir, &["checkout", "HEAD", "--", LOCKFILE])?;
            Some(merged)
        }
        None => None,
    };

    // We restore the mods ourselves once the merged list is in place, so the post-merge hook must not
    // restore the pulled list first and set your new mods aside.
    let hooks_path = no_hooks_config(dir)?;
    if let Err(error) = remote::run_logged(dir, &["-c", &hooks_path, "pull", "--ff-only"], log).await {
        if let Some(text) = &mine_text {
            std::fs::write(&lock_path, text)?;
        }
        if remote::is_explained(&error) {
            return Err(error);
        }
        let text = format!("{error:#}");
        if text.contains("would be overwritten by merge") || text.contains("would be overwritten by checkout") {
            return Err(anyhow!("You have uncommitted changes that would be overwritten by pulling. Stash them, or commit or discard them first."));
        }
        return Err(error.context("git stopped the pull because you have conflicting local changes. Stash, commit, or discard your changes, then pull again."));
    }
    if let Some(mut merged) = merged {
        modsync::write_lock(dir, &mut merged)?;
        log.info("Replayed your mod changes onto the pulled mod list");
    }
    modsync::restore(dir, log).await?;
    Ok(if stashed {
        "Stashed your changes and pulled".into()
    } else if mine_text.is_some() {
        "Pulled and kept your mod changes".into()
    } else {
        "Pulled".into()
    })
}

pub async fn push(dir: &Path, log: &Log) -> Result<String> {
    let has_upstream = git::run(dir, &["rev-parse", "--abbrev-ref", "@{upstream}"]).is_ok();
    if has_upstream {
        remote::run_logged(dir, &["push", "--follow-tags"], log).await?;
    } else {
        remote::run_logged(dir, &["push", "--follow-tags", "-u", "origin", "HEAD"], log).await?;
    }
    Ok("Pushed".into())
}

pub async fn fetch(dir: &Path, log: &Log) -> Result<String> {
    remote::run_logged(dir, &["fetch", "--prune"], log).await?;
    Ok("Fetched".into())
}

// Point core.hooksPath at a regular file instead of a directory so git skips hooks and git-lfs
// can't auto-install hooks into it. We avoid /dev/null because git-lfs on Windows treats it as a
// relative path and creates a dev/null folder in the repo.
fn no_hooks_config(dir: &Path) -> Result<String> {
    let modsync_dir = PathBuf::from(git::run(dir, &["rev-parse", "--absolute-git-dir"])?.trim()).join("modsync");
    std::fs::create_dir_all(&modsync_dir)?;
    let disabled = modsync_dir.join("disabled-hooks");
    if !disabled.is_file() {
        std::fs::OpenOptions::new().create(true).append(true).open(&disabled)?;
    }
    Ok(format!("core.hooksPath={}", disabled.to_string_lossy()))
}

fn is_merging(dir: &Path) -> bool {
    git::run(dir, &["rev-parse", "-q", "--verify", "MERGE_HEAD"]).is_ok()
}

fn read_merge_message(dir: &Path) -> Option<String> {
    let git_dir = PathBuf::from(git::run(dir, &["rev-parse", "--absolute-git-dir"]).ok()?.trim());
    let raw = std::fs::read_to_string(git_dir.join("MERGE_MSG")).ok()?;
    let cleaned: Vec<&str> = raw.lines().filter(|line| !line.starts_with('#')).collect();
    let message = cleaned.join("\n").trim().to_string();
    (!message.is_empty()).then_some(message)
}

fn unmerged_files(dir: &Path) -> Result<Vec<String>> {
    Ok(git::run(dir, &["diff", "--name-only", "--diff-filter=U", "-z"])?
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect())
}

pub fn branches(dir: &Path) -> Result<BranchList> {
    if git::run(dir, &["rev-parse", "--git-dir"]).is_err() {
        return Ok(BranchList {
            has_git: false,
            has_commits: false,
            detached: false,
            current: None,
            local: Vec::new(),
            upstreams: HashMap::new(),
            remote: Vec::new(),
        });
    }
    let has_commits = git::run(dir, &["rev-parse", "-q", "--verify", "HEAD"]).is_ok();
    let current = git::run(dir, &["symbolic-ref", "--short", "HEAD"]).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let detached = has_commits && current.is_none();

    let mut local = Vec::new();
    let mut upstreams = HashMap::new();
    for line in git::run(dir, &["for-each-ref", "--sort=refname", "--sort=-committerdate", "--format=%(refname:short)\t%(upstream:short)", "refs/heads"])?.lines() {
        let (name, upstream) = line.split_once('\t').unwrap_or((line, ""));
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        let upstream = upstream.trim();
        if !upstream.is_empty() {
            upstreams.insert(name.to_string(), upstream.to_string());
        }
        local.push(name.to_string());
    }
    if let Some(ref active) = current
        && let Some(pos) = local.iter().position(|name| name == active)
    {
        let active = local.remove(pos);
        local.insert(0, active);
    }

    let local_set: HashSet<&str> = local.iter().map(String::as_str).collect();
    let remote = git::run(dir, &["for-each-ref", "--sort=refname", "--sort=-committerdate", "--format=%(refname:strip=2)\t%(symref)", "refs/remotes"])?
        .lines()
        .filter_map(|line| {
            let (full, symref) = line.split_once('\t').unwrap_or((line, ""));
            if !symref.trim().is_empty() {
                return None;
            }
            let (remote, name) = full.trim().split_once('/')?;
            if name.is_empty() || local_set.contains(name) {
                return None;
            }
            Some(RemoteBranch { remote: remote.to_string(), name: name.to_string(), full: full.trim().to_string() })
        })
        .collect();

    Ok(BranchList { has_git: true, has_commits, detached, current, local, upstreams, remote })
}

fn checkout_error(target: &str, error: anyhow::Error) -> anyhow::Error {
    let text = format!("{error:#}");
    if text.contains("would be overwritten by checkout") || text.contains("would be overwritten by switch") {
        return anyhow!("You have uncommitted changes that would be overwritten by switching to {target}. Stash them, or commit or discard them in Git first.");
    }
    if text.contains("needs merge") || text.contains("you need to resolve your current index first") {
        return anyhow!("Resolve your merge conflicts in Git before switching branches.");
    }
    error
}

fn validate_branch_name(dir: &Path, name: &str, allow_existing: Option<&str>) -> Result<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        bail!("Enter a branch name.");
    }
    if trimmed == "HEAD" {
        bail!("HEAD is reserved by git. Choose another name.");
    }
    if git::run(dir, &["check-ref-format", "--branch", trimmed]).is_err() {
        bail!("\"{trimmed}\" isn't a valid git branch name.");
    }
    let same_branch = allow_existing.is_some_and(|existing| existing.eq_ignore_ascii_case(trimmed));
    if !same_branch && git::run(dir, &["show-ref", "--verify", "--quiet", &format!("refs/heads/{trimmed}")]).is_ok() {
        bail!("A branch named \"{trimmed}\" already exists.");
    }
    Ok(trimmed.to_string())
}

pub fn create_branch(dir: &Path, name: &str) -> Result<String> {
    if git::run(dir, &["rev-parse", "-q", "--verify", "HEAD"]).is_err() {
        bail!("Make a first commit in Git before creating a branch.");
    }
    let branch = validate_branch_name(dir, name, None)?;
    let hooks = no_hooks_config(dir)?;
    git::run(dir, &["-c", &hooks, "checkout", "-q", "-b", &branch])?;
    Ok(branch)
}

pub fn rename_branch(dir: &Path, old_name: &str, new_name: &str) -> Result<String> {
    let old_name = old_name.trim();
    if old_name.is_empty() || git::run(dir, &["show-ref", "--verify", "--quiet", &format!("refs/heads/{old_name}")]).is_err() {
        bail!("Branch \"{old_name}\" doesn't exist.");
    }
    let next = validate_branch_name(dir, new_name, Some(old_name))?;
    if next == old_name {
        return Ok(next);
    }
    git::run(dir, &["branch", "-m", old_name, &next])?;
    Ok(next)
}

pub fn delete_branch(dir: &Path, name: &str, force: bool, delete_remote: bool) -> Result<DeleteBranchResult> {
    let name = name.trim();
    if name.is_empty() {
        bail!("Choose a branch to delete.");
    }
    let current = git::run(dir, &["symbolic-ref", "--short", "HEAD"]).ok().map(|s| s.trim().to_string());
    if current.as_deref() == Some(name) {
        bail!("Switch to another branch before deleting {name}.");
    }
    let upstream = if delete_remote {
        git::run(dir, &["rev-parse", "--abbrev-ref", &format!("{name}@{{upstream}}")])
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    } else {
        None
    };

    let flag = if force { "-D" } else { "-d" };
    if let Err(error) = git::run(dir, &["branch", flag, name]) {
        if !force && format!("{error:#}").contains("not fully merged") {
            return Ok(DeleteBranchResult { deleted: false, unmerged: true, remote_deleted: false, remote_warning: None });
        }
        return Err(error);
    }

    let mut remote_deleted = false;
    let mut remote_warning = None;
    if let Some(upstream_ref) = upstream
        && let Some((remote_name, remote_branch)) = upstream_ref.split_once('/')
    {
        match remote::run(dir, &["push", remote_name, "--delete", remote_branch]) {
            Ok(_) => remote_deleted = true,
            Err(error) => remote_warning = Some(format!("Deleted {name} locally, but couldn't delete {upstream_ref} on the remote: {error:#}")),
        }
    }

    Ok(DeleteBranchResult { deleted: true, unmerged: false, remote_deleted, remote_warning })
}

pub async fn switch_branch(dir: &Path, branch: &str, remote: bool, stash: bool, log: &Log) -> Result<SwitchResult> {
    let _guard = modsync::MOD_LIST_GUARD.lock().await;
    let target = branch.trim();
    if target.is_empty() {
        bail!("Choose a branch to switch to.");
    }
    if is_merging(dir) {
        bail!("Finish or abort the merge in Git before switching branches.");
    }

    let old_lock = git::run(dir, &["rev-parse", "-q", "--verify", &format!("HEAD:{LOCKFILE}")]).ok();
    let had_dirty_lock = has_lock_changes(dir);
    let mut stashed = false;
    if stash && !git::changed_files(dir).is_empty() {
        let from = git::branch(dir).unwrap_or_else(|| "HEAD".into());
        let msg = format!("WIP on {from} before switching to {target}");
        let out = git::run(dir, &["stash", "push", "-u", "-m", &msg])?;
        stashed = !out.contains("No local changes to save");
    }

    let hooks = no_hooks_config(dir)?;
    let args = if remote { vec!["-c", hooks.as_str(), "checkout", "-q", "--track", target] } else { vec!["-c", hooks.as_str(), "checkout", "-q", target] };
    git::run(dir, &args).map_err(|error| checkout_error(target, error))?;
    let active = git::run(dir, &["symbolic-ref", "--short", "HEAD"]).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| target.to_string());
    let new_lock = git::run(dir, &["rev-parse", "-q", "--verify", &format!("HEAD:{LOCKFILE}")]).ok();
    let restored_mods = (old_lock != new_lock || (stashed && had_dirty_lock)) && dir.join(LOCKFILE).exists();
    if restored_mods {
        modsync::restore(dir, log).await.with_context(|| format!("Switched to {active}, but couldn't restore its mods"))?;
    }
    Ok(SwitchResult { branch: active, restored_mods, stashed })
}

pub fn stashes(dir: &Path) -> Vec<StashEntry> {
    let Ok(out) = git::run(dir, &["stash", "list", "--format=%gd%x1f%gs%x1f%ar%x1e"]) else { return Vec::new() };
    out.split('\x1e')
        .filter_map(|record| {
            let mut fields = record.trim_start_matches('\n').split('\x1f');
            let reference = fields.next()?.trim();
            if reference.is_empty() {
                return None;
            }
            let message = fields.next()?.trim().to_string();
            let when = fields.next()?.trim().to_string();
            Some(StashEntry { reference: reference.to_string(), message, when })
        })
        .collect()
}

pub async fn stash_push(dir: &Path, message: Option<&str>, log: &Log) -> Result<bool> {
    let _guard = modsync::MOD_LIST_GUARD.lock().await;
    if git::changed_files(dir).is_empty() {
        bail!("There are no uncommitted changes to stash.");
    }
    let dirty_lock = has_lock_changes(dir);
    let trimmed = message.map(str::trim).filter(|m| !m.is_empty());
    let out = match trimmed {
        Some(msg) => git::run(dir, &["stash", "push", "-u", "-m", msg])?,
        None => {
            let branch = git::branch(dir).unwrap_or_else(|| "HEAD".into());
            let fallback = format!("Changes on {branch}");
            git::run(dir, &["stash", "push", "-u", "-m", &fallback])?
        }
    };
    if out.contains("No local changes to save") {
        bail!("There are no uncommitted changes to stash.");
    }
    let restored_mods = dirty_lock && dir.join(LOCKFILE).exists();
    if restored_mods {
        modsync::restore(dir, log).await.context("Stashed your changes, but couldn't restore mods to HEAD")?;
    }
    Ok(restored_mods)
}

pub async fn stash_apply(dir: &Path, reference: &str, pop: bool, log: &Log) -> Result<StashApplyResult> {
    let _guard = modsync::MOD_LIST_GUARD.lock().await;
    let reference = reference.trim();
    if reference.is_empty() {
        bail!("Choose a stash first.");
    }
    let before_lock = std::fs::read(dir.join(LOCKFILE)).ok();
    let action = if pop { "pop" } else { "apply" };
    // Exit 1 means git applied the stash with merge conflicts rather than failing to find the stash.
    git::run_accepting(dir, &["stash", action, reference], &[0, 1])?;
    let conflicts = unmerged_files(dir)?;
    let lock_changed = std::fs::read(dir.join(LOCKFILE)).ok() != before_lock;
    let restored_mods = conflicts.is_empty() && lock_changed && dir.join(LOCKFILE).exists();
    if restored_mods {
        modsync::restore(dir, log).await.context("Applied the stash, but couldn't restore its mods")?;
    }
    Ok(StashApplyResult { conflicts, restored_mods })
}

pub fn stash_drop(dir: &Path, reference: &str) -> Result<()> {
    let reference = reference.trim();
    if reference.is_empty() {
        bail!("Choose a stash to drop.");
    }
    git::run(dir, &["stash", "drop", reference])?;
    Ok(())
}

pub fn merge_preview(dir: &Path, source: &str) -> Result<MergePreview> {
    let source = source.trim();
    if source.is_empty() {
        bail!("Choose a branch to merge.");
    }
    if is_merging(dir) {
        bail!("A merge is already in progress. Finish or abort it in Git first.");
    }
    if !git::changed_files(dir).is_empty() {
        bail!("Commit or stash your uncommitted changes before merging {source}.");
    }
    let target = git::branch(dir).unwrap_or_else(|| "HEAD".into());
    if target == source {
        bail!("Can't merge {source} into itself.");
    }
    let head_oid = git::run(dir, &["rev-parse", "--verify", "HEAD"])?.trim().to_string();
    let source_oid = git::run(dir, &["rev-parse", "--verify", source])?.trim().to_string();
    let merge_base = git::run(dir, &["merge-base", "HEAD", source])?.trim().to_string();
    let already_up_to_date = source_oid == merge_base;
    let fast_forward = !already_up_to_date && head_oid == merge_base;

    let (incoming, conflicts) = if !already_up_to_date
        && let (Ok(base), Ok(mine), Ok(theirs)) = (modsync::lock_at(dir, &merge_base), modsync::lock_at(dir, "HEAD"), modsync::lock_at(dir, source))
    {
        let incoming = modsync::mod_counts(&base, &theirs);
        let conflicts = if modsync::mod_counts(&base, &mine).is_empty() {
            Vec::new()
        } else {
            modsync::merge_locks(&base, &mine, &theirs, None).err().unwrap_or_default()
        };
        (Some(incoming), conflicts)
    } else {
        (None, Vec::new())
    };

    Ok(MergePreview { source: source.to_string(), target, already_up_to_date, fast_forward, incoming, conflicts })
}

pub async fn merge_branch(dir: &Path, source: &str, prefer: Option<Prefer>, identity: &Identity, log: &Log) -> Result<MergeResult> {
    let _guard = modsync::MOD_LIST_GUARD.lock().await;
    let preview = merge_preview(dir, source)?;
    if preview.already_up_to_date {
        return Ok(MergeResult { outcome: MergeOutcome::UpToDate, conflicted_files: Vec::new(), restored_mods: false });
    }

    let merge_base = git::run(dir, &["merge-base", "HEAD", &preview.source])?.trim().to_string();
    merge_ref_inner(dir, &preview.source, &merge_base, preview.fast_forward, prefer, false, identity, log).await
}

async fn merge_ref_inner(
    dir: &Path,
    source: &str,
    merge_base: &str,
    fast_forward: bool,
    prefer: Option<Prefer>,
    is_pull: bool,
    identity: &Identity,
    log: &Log,
) -> Result<MergeResult> {
    let old_lock = git::run(dir, &["rev-parse", "-q", "--verify", &format!("HEAD:{LOCKFILE}")]).ok();

    let merged_lock = if let (Ok(base), Ok(mine), Ok(theirs)) = (modsync::lock_at(dir, merge_base), modsync::lock_at(dir, "HEAD"), modsync::lock_at(dir, source))
        && !modsync::mod_counts(&base, &mine).is_empty()
        && !modsync::mod_counts(&base, &theirs).is_empty()
    {
        let merged = modsync::merge_locks(&base, &mine, &theirs, prefer).map_err(|conflicts| {
            if is_pull {
                anyhow!(conflict_message(&conflicts))
            } else {
                anyhow!(
                    "Both branches changed {}. Choose whose versions to keep, then merge again.",
                    conflicts.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ")
                )
            }
        })?;
        Some(merged)
    } else {
        None
    };

    let hooks = no_hooks_config(dir)?;
    let mut args = identity.config_args();
    args.extend(["-c".into(), hooks, "merge".into(), "--no-edit".into(), source.to_string()]);
    git::run_accepting(dir, &args.iter().map(String::as_str).collect::<Vec<_>>(), &[0, 1])?;

    let mut unmerged = unmerged_files(dir)?;
    let mut wrote_merged_lock = false;
    if unmerged.iter().any(|path| path == LOCKFILE)
        && let Some(mut lock) = merged_lock
    {
        modsync::write_lock(dir, &mut lock)?;
        git::run(dir, &["add", "--", LOCKFILE])?;
        wrote_merged_lock = true;
        unmerged = unmerged_files(dir)?;
    }

    if unmerged.is_empty() && is_merging(dir) {
        let mut commit_args = identity.config_args();
        commit_args.extend(["commit".into(), "--no-edit".into()]);
        git::run(dir, &commit_args.iter().map(String::as_str).collect::<Vec<_>>())?;
    }

    if is_merging(dir) || !unmerged.is_empty() {
        return Ok(MergeResult { outcome: MergeOutcome::Conflicts, conflicted_files: unmerged, restored_mods: false });
    }

    let new_lock = git::run(dir, &["rev-parse", "-q", "--verify", &format!("HEAD:{LOCKFILE}")]).ok();
    let restored_mods = (old_lock != new_lock || wrote_merged_lock) && dir.join(LOCKFILE).exists();
    if restored_mods {
        modsync::restore(dir, log).await.with_context(|| format!("Merged {source}, but couldn't restore its mods"))?;
    }
    let outcome = if fast_forward { MergeOutcome::FastForward } else { MergeOutcome::Merged };
    Ok(MergeResult { outcome, conflicted_files: Vec::new(), restored_mods })
}

pub async fn resolve_conflict(dir: &Path, path: &str, choice: ConflictChoice, log: &Log) -> Result<bool> {
    let _guard = modsync::MOD_LIST_GUARD.lock().await;
    let stage_num = match choice {
        ConflictChoice::Ours => "2",
        ConflictChoice::Theirs => "3",
    };
    let stages = git::run(dir, &["ls-files", "-u", "--", path])?;
    let has_stage = stages.lines().any(|line| line.split_whitespace().nth(2) == Some(stage_num));
    if has_stage {
        let side = match choice {
            ConflictChoice::Ours => "--ours",
            ConflictChoice::Theirs => "--theirs",
        };
        git::run(dir, &["checkout", side, "--", path])?;
        git::run(dir, &["add", "--", path])?;
    } else {
        // The chosen side deleted the file.
        git::run(dir, &["rm", "-q", "-f", "--", path])?;
    }
    let restored_mods = path == LOCKFILE && dir.join(LOCKFILE).exists();
    if restored_mods {
        modsync::restore(dir, log).await.context("Resolved mods.lock.json, but couldn't restore mods")?;
    }
    Ok(restored_mods)
}

pub async fn abort_merge(dir: &Path, log: &Log) -> Result<bool> {
    let _guard = modsync::MOD_LIST_GUARD.lock().await;
    if !is_merging(dir) {
        bail!("There is no merge in progress to abort.");
    }
    let before_lock = std::fs::read(dir.join(LOCKFILE)).ok();
    let hooks = no_hooks_config(dir)?;
    git::run(dir, &["-c", &hooks, "merge", "--abort"])?;
    let restored_mods = std::fs::read(dir.join(LOCKFILE)).ok() != before_lock && dir.join(LOCKFILE).exists();
    if restored_mods {
        modsync::restore(dir, log).await.context("Aborted the merge, but couldn't restore mods")?;
    }
    Ok(restored_mods)
}

#[cfg(test)]
mod tests {
    use super::ignore_pattern;
    use super::*;
    use sha1::{Digest, Sha1};

    const ADDONS: [(&str, u64, u64); 5] = [("base", 1, 10), ("shared-1", 2, 20), ("shared-2", 2, 21), ("theirs", 3, 30), ("mine", 4, 40)];

    fn sha1(content: &str) -> String {
        hex::encode(Sha1::digest(content.as_bytes()))
    }

    fn git(dir: &Path, args: &[&str]) {
        let mut all = vec!["-c", "user.name=Test", "-c", "user.email=test@example.com"];
        all.extend(args);
        git::run(dir, &all).unwrap();
    }

    fn put_mod(dir: &Path, name: &str) {
        std::fs::write(dir.join("mods").join(format!("{name}.jar")), name).unwrap();
    }

    fn cache_mod(dir: &Path, name: &str) {
        let cache = dir.join(".git/modsync/cache");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join(sha1(name)), name).unwrap();
    }

    fn mod_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir.join("mods")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    fn write_instance(dir: &Path) {
        let addons: Vec<_> = ADDONS
            .iter()
            .map(|(name, project, file)| serde_json::json!({ "addonID": project, "installedFile": { "id": file, "fileName": format!("{name}.jar"), "downloadUrl": "http://127.0.0.1:9/unreachable", "hashes": [{ "type": 1, "value": sha1(name) }] } }))
            .collect();
        let instance = serde_json::json!({ "gameVersion": "1.21.1", "baseModLoader": { "name": "neoforge-21.1.1" }, "installedAddons": addons });
        std::fs::write(dir.join("minecraftinstance.json"), instance.to_string()).unwrap();
    }

    fn commit_mods(dir: &Path, runtime: &tokio::runtime::Runtime, message: &str) {
        runtime.block_on(modsync::update_mod_list(dir)).unwrap();
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-m", message]);
        git(dir, &["push", "-u", "origin", "HEAD"]);
    }

    // Two clones of one pack: "they" update a mod and add one, while "you" add a mod without committing.
    fn diverged_clones(name: &str) -> (PathBuf, PathBuf, tokio::runtime::Runtime) {
        let root = std::env::temp_dir().join(format!("packraven-pull-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        git(&root, &["init", "-q", "--bare", "origin.git"]);
        git(&root, &["clone", "-q", "origin.git", "theirs"]);
        let theirs = root.join("theirs");
        std::fs::create_dir_all(theirs.join("mods")).unwrap();
        std::fs::write(theirs.join(".gitignore"), "mods/*.jar\nminecraftinstance.json\n").unwrap();
        write_instance(&theirs);
        put_mod(&theirs, "base");
        put_mod(&theirs, "shared-1");
        commit_mods(&theirs, &runtime, "Initial");

        git(&root, &["clone", "-q", "origin.git", "mine"]);
        let mine = root.join("mine");
        std::fs::create_dir_all(mine.join("mods")).unwrap();
        write_instance(&mine);
        put_mod(&mine, "base");
        put_mod(&mine, "shared-1");

        std::fs::remove_file(theirs.join("mods/shared-1.jar")).unwrap();
        put_mod(&theirs, "shared-2");
        put_mod(&theirs, "theirs");
        commit_mods(&theirs, &runtime, "Update shared, add theirs");

        // packraven can't download in a test, so we place what the pull needs in the cache.
        cache_mod(&mine, "shared-2");
        cache_mod(&mine, "theirs");
        (theirs, mine, runtime)
    }

    fn test_identity() -> Identity {
        Identity { name: "Test".into(), email: "test@example.com".into() }
    }

    #[test]
    fn pull_keeps_your_uncommitted_mods() {
        let (_theirs, mine, runtime) = diverged_clones("keeps");
        put_mod(&mine, "mine");
        runtime.block_on(modsync::update_mod_list(&mine)).unwrap();

        let message = runtime.block_on(pull(&mine, None, false, &test_identity(), &Log::console("pull"))).unwrap();
        assert_eq!(message, "Pulled and kept your mod changes");
        assert_eq!(mod_names(&mine), ["base.jar", "mine.jar", "shared-2.jar", "theirs.jar"]);
        let lock = crate::pack::Lockfile::parse(&std::fs::read_to_string(mine.join(LOCKFILE)).unwrap()).unwrap();
        let mut paths: Vec<&str> = lock.files.iter().map(|e| e.path.as_str()).collect();
        paths.sort();
        assert_eq!(paths, ["mods/base.jar", "mods/mine.jar", "mods/shared-2.jar", "mods/theirs.jar"]);
        assert_eq!(git::ahead_behind(&mine), Some((0, 0)));
    }

    #[test]
    fn pull_without_local_mod_changes_restores_theirs() {
        let (_theirs, mine, runtime) = diverged_clones("plain");
        let message = runtime.block_on(pull(&mine, None, false, &test_identity(), &Log::console("pull"))).unwrap();
        assert_eq!(message, "Pulled");
        assert_eq!(mod_names(&mine), ["base.jar", "shared-2.jar", "theirs.jar"]);
        assert!(git::changed_files(&mine).is_empty());
    }

    #[test]
    fn pull_stops_on_a_mod_both_sides_changed() {
        let (_theirs, mine, runtime) = diverged_clones("conflict");
        std::fs::remove_file(mine.join("mods/shared-1.jar")).unwrap();
        runtime.block_on(modsync::update_mod_list(&mine)).unwrap();
        let before = std::fs::read_to_string(mine.join(LOCKFILE)).unwrap();

        let error = runtime.block_on(pull(&mine, None, false, &test_identity(), &Log::console("pull"))).unwrap_err();
        assert!(format!("{error:#}").contains("You and the remote both changed shared-1.jar"), "{error:#}");
        assert_eq!(std::fs::read_to_string(mine.join(LOCKFILE)).unwrap(), before);
        assert_eq!(git::ahead_behind(&mine), Some((0, 1)));

        runtime.block_on(pull(&mine, Some(Prefer::Theirs), false, &test_identity(), &Log::console("pull"))).unwrap();
        assert_eq!(mod_names(&mine), ["base.jar", "shared-2.jar", "theirs.jar"]);
    }

    #[test]
    fn pull_refuses_a_mod_list_from_a_newer_packraven() {
        let (theirs, mine, runtime) = diverged_clones("newer");
        std::fs::write(theirs.join(LOCKFILE), format!(r#"{{"formatVersion": {}, "entries": []}}"#, crate::pack::LOCK_FORMAT + 1)).unwrap();
        git(&theirs, &["commit", "-qam", "Newer format"]);
        git(&theirs, &["push", "-q"]);

        let error = runtime.block_on(pull(&mine, None, false, &test_identity(), &Log::console("pull"))).unwrap_err();
        assert!(format!("{error:#}").contains("A newer version of packraven"), "{error:#}");
        assert_eq!(git::ahead_behind(&mine), Some((0, 2)));
        assert_eq!(mod_names(&mine), ["base.jar", "shared-1.jar"]);
    }

    #[test]
    fn pull_merges_diverged_commits_cleanly() {
        let (_theirs, mine, runtime) = diverged_clones("diverged-clean");
        put_mod(&mine, "mine");
        runtime.block_on(modsync::update_mod_list(&mine)).unwrap();
        std::fs::write(mine.join("notes.txt"), "local change\n").unwrap();
        git(&mine, &["add", "-A"]);
        git(&mine, &["commit", "-m", "Local mod and notes"]);

        let preview = runtime.block_on(pull_preview(&mine)).unwrap();
        assert!(preview.diverged);
        assert_eq!(preview.dirty_files, 0);
        assert!(preview.conflicts.is_empty());

        let message = runtime.block_on(pull(&mine, None, false, &test_identity(), &Log::console("pull"))).unwrap();
        assert_eq!(message, "Pulled and merged upstream");
        assert!(!is_merging(&mine));
        assert_eq!(mod_names(&mine), ["base.jar", "mine.jar", "shared-2.jar", "theirs.jar"]);
        assert_eq!(std::fs::read_to_string(mine.join("notes.txt")).unwrap(), "local change\n");
        assert_eq!(git::ahead_behind(&mine), Some((2, 0)));
    }

    #[test]
    fn pull_enters_conflict_resolution_on_diverged_file_conflict() {
        let (theirs, mine, runtime) = diverged_clones("diverged-conflict");
        std::fs::write(theirs.join("config.toml"), "mode = \"remote\"\n").unwrap();
        git(&theirs, &["add", "config.toml"]);
        git(&theirs, &["commit", "-m", "Remote config"]);
        git(&theirs, &["push", "-q"]);

        std::fs::write(mine.join("config.toml"), "mode = \"local\"\n").unwrap();
        git(&mine, &["add", "config.toml"]);
        git(&mine, &["commit", "-m", "Local config"]);

        let message = runtime.block_on(pull(&mine, None, false, &test_identity(), &Log::console("pull"))).unwrap();
        assert_eq!(message, "Pulled with merge conflicts");
        assert!(is_merging(&mine));
        assert_eq!(unmerged_files(&mine).unwrap(), ["config.toml"]);

        runtime.block_on(resolve_conflict(&mine, "config.toml", ConflictChoice::Theirs, &Log::console("resolve"))).unwrap();
        assert!(unmerged_files(&mine).unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(mine.join("config.toml")).unwrap(), "mode = \"remote\"\n");
        runtime.block_on(commit(&mine, "Merge remote", &test_identity(), &Log::console("commit"))).unwrap();
        assert!(!is_merging(&mine));
    }

    #[test]
    fn pull_stashes_dirty_changes_before_merging_diverged_branch() {
        let (_theirs, mine, runtime) = diverged_clones("diverged-stash");
        std::fs::write(mine.join("committed.txt"), "local\n").unwrap();
        git(&mine, &["add", "committed.txt"]);
        git(&mine, &["commit", "-m", "Local commit"]);
        std::fs::write(mine.join("wip.txt"), "uncommitted\n").unwrap();

        let preview = runtime.block_on(pull_preview(&mine)).unwrap();
        assert!(preview.diverged);
        assert_eq!(preview.dirty_files, 1);

        let err = runtime.block_on(pull(&mine, None, false, &test_identity(), &Log::console("pull"))).unwrap_err();
        assert!(format!("{err:#}").contains("Stash or commit"), "{err:#}");

        let message = runtime.block_on(pull(&mine, None, true, &test_identity(), &Log::console("pull"))).unwrap();
        assert_eq!(message, "Stashed your changes and merged upstream");
        assert!(!is_merging(&mine));
        assert_eq!(stashes(&mine).len(), 1);
        assert!(!mine.join("wip.txt").exists());
    }

    fn option_patterns(paths: &[&str], dirs: &[bool]) -> Vec<(String, Vec<String>)> {
        let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
        ignore_options_for(&paths, dirs).into_iter().map(|o| (o.label, o.patterns)).collect()
    }

    #[test]
    fn suggests_wider_ignore_patterns() {
        assert_eq!(
            option_patterns(&["config/sub/a.json"], &[false]),
            [
                ("Only this file".to_string(), vec!["/config/sub/a.json".to_string()]),
                ("All .json files in config/sub/".to_string(), vec!["/config/sub/*.json".to_string()]),
                ("Everything in config/sub/".to_string(), vec!["/config/sub/".to_string()]),
                ("All .json files anywhere".to_string(), vec!["*.json".to_string()]),
            ]
        );
        let spread = option_patterns(&["config/a/x.toml", "config/b/y.toml"], &[false, false]);
        assert_eq!(spread[0].1, ["/config/a/x.toml", "/config/b/y.toml"]);
        assert_eq!(spread[1], ("All .toml files under config/".to_string(), vec!["/config/**/*.toml".to_string()]));
        assert_eq!(spread[2].1, ["/config/"]);
        let mixed = option_patterns(&["saves", "options.txt"], &[true, false]);
        assert_eq!(mixed, [("Only these 2 items".to_string(), vec!["/saves/".to_string(), "/options.txt".to_string()])]);
        assert_eq!(option_patterns(&[".env"], &[false]).len(), 1);
    }

    #[test]
    fn previews_only_files_the_patterns_newly_ignore() {
        let dir = std::env::temp_dir().join(format!("packraven-ignore-preview-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for file in ["config/a.json", "config/b.json", "logs/x.log", "top.json"] {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
        std::fs::write(dir.join(".gitignore"), "/logs/\n").unwrap();
        git::run(&dir, &["init", "-q"]).unwrap();
        git::run(&dir, &["add", "config/a.json"]).unwrap();

        let preview = ignore_preview(&dir, &["*.json".into(), "/logs/".into()]).unwrap();
        assert_eq!(preview.untracked, ["config/b.json", "top.json"]);
        assert_eq!(preview.tracked, ["config/a.json"]);
        assert!(ignore_preview(&dir, &["  ".into(), "# note".into()]).unwrap().untracked.is_empty());

        assert_eq!(ignore(&dir, &["/config/".into()]).unwrap(), ["config/a.json"]);
        untrack(&dir, &["config/a.json".into()]).unwrap();
        assert!(git::run(&dir, &["ls-files"]).unwrap().is_empty());
        assert!(dir.join("config/a.json").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn finds_tracked_files_gitignore_covers() {
        let dir = std::env::temp_dir().join(format!("packraven-tracked-ignored-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for file in ["config/jei/a.ini.bak.1", "config/jei/a.ini", "config/[x].toml", "mods/local.jar"] {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
        git::run(&dir, &["init", "-q"]).unwrap();
        git::run(&dir, &["add", "-A"]).unwrap();
        std::fs::write(dir.join(".gitignore"), "*.bak.*
mods/*.jar
/config/[[]x].toml
").unwrap();

        assert_eq!(status(&dir).unwrap().tracked_ignored, ["config/[x].toml", "config/jei/a.ini.bak.1"]);
        let preview = untrack_preview(&dir, &["config/jei".into()]).unwrap();
        assert_eq!((preview.ignored, preview.uncovered), (vec!["config/jei/a.ini.bak.1".to_string()], vec!["config/jei/a.ini".to_string()]));
        let literal = untrack_preview(&dir, &["config/[x].toml".into()]).unwrap();
        assert_eq!(literal.ignored, ["config/[x].toml"]);

        assert!(keep_tracking(&dir, &["config/[x].toml".into(), "config/jei/a.ini.bak.1".into()]).unwrap().is_empty());
        assert!(status(&dir).unwrap().tracked_ignored.is_empty());
        std::fs::write(dir.join(".gitignore"), "/config/jei/\n").unwrap();
        assert_eq!(keep_tracking(&dir, &["config/jei/a.ini".into()]).unwrap(), ["config/jei/a.ini"]);

        // An untracked nested .gitignore that covers an already-tracked file must invalidate the cache.
        std::fs::write(dir.join(".gitignore"), "").unwrap();
        assert!(status(&dir).unwrap().tracked_ignored.is_empty());
        std::fs::write(dir.join("config/jei/.gitignore"), "*.ini\n").unwrap();
        assert_eq!(status(&dir).unwrap().tracked_ignored, ["config/jei/a.ini"]);
        std::fs::write(dir.join("config/jei/.gitignore"), "").unwrap();
        assert!(status(&dir).unwrap().tracked_ignored.is_empty());

        // Git still reads a nested .gitignore that is itself ignored, though status never lists it.
        std::fs::write(dir.join(".gitignore"), ".gitignore\n!/.gitignore\n").unwrap();
        assert!(status(&dir).unwrap().tracked_ignored.is_empty());
        std::fs::write(dir.join("config/jei/.gitignore"), "*.ini\n").unwrap();
        assert_eq!(status(&dir).unwrap().tracked_ignored, ["config/jei/a.ini"]);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn line_repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("packraven-lines-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q"]);
        git(&dir, &["config", "core.autocrlf", "false"]);
        let text: String = (1..=20).map(|n| format!("line {n}\n")).collect();
        std::fs::write(dir.join("a b.txt"), text).unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "Initial"]);
        dir
    }

    fn picked(diff: &str, wanted: &[&str]) -> Vec<usize> {
        diff.split('\n').enumerate().filter(|(_, l)| wanted.contains(l)).map(|(i, _)| i).collect()
    }

    fn worktree_diff(dir: &Path, path: &str, staged: bool) -> String {
        diff(dir, path, staged, false).unwrap().text
    }

    #[test]
    fn stages_unstages_and_discards_single_lines() {
        let dir = line_repo("modify");
        let edited: String = (1..=20).map(|n| if n == 2 || n == 15 { format!("changed {n}\n") } else { format!("line {n}\n") }).collect();
        std::fs::write(dir.join("a b.txt"), format!("{edited}added\n")).unwrap();

        let unstaged = worktree_diff(&dir, "a b.txt", false);
        apply_lines(&dir, "a b.txt", &unstaged, &picked(&unstaged, &["-line 15", "+changed 15"]), LineAction::Stage).unwrap();
        let staged = worktree_diff(&dir, "a b.txt", true);
        assert!(staged.contains("+changed 15") && !staged.contains("changed 2") && !staged.contains("+added"), "{staged}");

        apply_lines(&dir, "a b.txt", &staged, &picked(&staged, &["+changed 15"]), LineAction::Unstage).unwrap();
        let index = String::from_utf8(blob(&dir, "a b.txt", Version::Index).unwrap()).unwrap();
        assert!(!index.contains(" 15\n") && index.contains("line 14\nline 16\n"), "{index}");

        let unstaged = worktree_diff(&dir, "a b.txt", false);
        apply_lines(&dir, "a b.txt", &unstaged, &picked(&unstaged, &["-line 2", "+changed 2", "+added"]), LineAction::Discard).unwrap();
        let worktree = std::fs::read_to_string(dir.join("a b.txt")).unwrap();
        assert!(worktree.contains("line 2\n") && worktree.contains("changed 15\n") && !worktree.contains("added"), "{worktree}");

        let stale = apply_lines(&dir, "a b.txt", &unstaged, &picked(&unstaged, &["+added"]), LineAction::Discard);
        assert!(stale.is_err());
        assert!(apply_lines(&dir, "a b.txt", &unstaged, &[0], LineAction::Stage).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stages_part_of_new_and_deleted_files() {
        let dir = line_repo("whole");
        std::fs::write(dir.join("new.txt"), "one\ntwo\nthree\n").unwrap();
        let untracked = diff(&dir, "new.txt", false, true).unwrap().text;
        apply_lines(&dir, "new.txt", &untracked, &picked(&untracked, &["+one", "+three"]), LineAction::Stage).unwrap();
        assert_eq!(String::from_utf8(blob(&dir, "new.txt", Version::Index).unwrap()).unwrap(), "one\nthree\n");

        let staged = worktree_diff(&dir, "new.txt", true);
        apply_lines(&dir, "new.txt", &staged, &picked(&staged, &["+one", "+three"]), LineAction::Unstage).unwrap();
        assert!(!git::run(&dir, &["ls-files", "--", "new.txt"]).unwrap().contains("new.txt"));

        std::fs::remove_file(dir.join("a b.txt")).unwrap();
        let deleted = worktree_diff(&dir, "a b.txt", false);
        apply_lines(&dir, "a b.txt", &deleted, &picked(&deleted, &["-line 1"]), LineAction::Stage).unwrap();
        let index = String::from_utf8(blob(&dir, "a b.txt", Version::Index).unwrap()).unwrap();
        assert!(index.starts_with("line 2\n") && index.ends_with("line 20\n"), "{index}");
        assert_eq!(blob(&dir, "a b.txt", Version::Head).unwrap().len(), (1..=20).map(|n| format!("line {n}\n").len()).sum::<usize>());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn anchors_and_escapes_ignore_patterns() {
        assert_eq!(ignore_pattern("config/a.json", false), "/config/a.json");
        assert_eq!(ignore_pattern("saves", true), "/saves/");
        assert_eq!(ignore_pattern("#notes [old]!.txt", false), r"/\#notes \[old]\!.txt");
        assert_eq!(ignore_pattern("trailing ", false), r"/trailing\ ");
    }

    #[test]
    fn lists_creates_and_switches_branches() {
        let root = std::env::temp_dir().join(format!("packraven-branches-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();

        // Non-git folder reports has_git = false.
        assert!(!branches(&root).unwrap().has_git);

        git(&root, &["init", "-q", "--bare", "origin.git"]);
        git(&root, &["clone", "-q", "origin.git", "work"]);
        let work = root.join("work");

        // Unborn repo cannot create a second branch until its first commit.
        let unborn = branches(&work).unwrap();
        assert!(unborn.has_git && !unborn.has_commits && !unborn.detached);
        assert!(create_branch(&work, "dev").is_err());

        std::fs::write(work.join("note.txt"), "base\n").unwrap();
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "-m", "Initial"]);
        let main_branch = git::branch(&work).unwrap();
        git(&work, &["push", "-q", "-u", "origin", &main_branch]);

        // Create a remote-only branch via a second clone.
        git(&root, &["clone", "-q", "origin.git", "other"]);
        let other = root.join("other");
        git(&other, &["checkout", "-q", "-b", "remote-only"]);
        std::fs::write(other.join("remote.txt"), "hi\n").unwrap();
        git(&other, &["add", "-A"]);
        git(&other, &["commit", "-q", "-m", "Remote branch"]);
        git(&other, &["push", "-q", "-u", "origin", "remote-only"]);
        git(&work, &["fetch", "-q", "--prune"]);

        // Create a local branch and validate rejections.
        assert!(create_branch(&work, "bad name").is_err());
        assert!(create_branch(&work, &main_branch).is_err());
        assert_eq!(create_branch(&work, "feature/test").unwrap(), "feature/test");

        let list = branches(&work).unwrap();
        assert!(list.has_git && list.has_commits && !list.detached);
        assert_eq!(list.current.as_deref(), Some("feature/test"));
        assert_eq!(list.local[0], "feature/test");
        assert!(list.local.contains(&main_branch));
        assert_eq!(list.remote.len(), 1);
        assert_eq!(list.remote[0].name, "remote-only");
        assert_eq!(list.remote[0].full, "origin/remote-only");

        // Switch to the remote-only branch, creating a local tracking branch.
        let switched = runtime.block_on(switch_branch(&work, "origin/remote-only", true, false, &Log::console("switch"))).unwrap();
        assert_eq!(switched.branch, "remote-only");
        assert!(!switched.restored_mods);
        assert!(!switched.stashed);
        assert!(work.join("remote.txt").exists());
        let after_remote = branches(&work).unwrap();
        assert_eq!(after_remote.current.as_deref(), Some("remote-only"));
        assert!(after_remote.remote.is_empty());
        assert_eq!(after_remote.upstreams.get("remote-only").map(String::as_str), Some("origin/remote-only"));

        // Dirty conflicting change stops checkout cleanly, and stash = true stashes and switches.
        std::fs::write(work.join("note.txt"), "branch edit\n").unwrap();
        git(&work, &["commit", "-qam", "Edit note"]);
        std::fs::write(work.join("note.txt"), "uncommitted\n").unwrap();
        let conflict = runtime.block_on(switch_branch(&work, &main_branch, false, false, &Log::console("switch"))).unwrap_err();
        assert!(format!("{conflict:#}").contains("uncommitted changes"), "{conflict:#}");

        let stashed_switch = runtime.block_on(switch_branch(&work, &main_branch, false, true, &Log::console("switch"))).unwrap();
        assert!(stashed_switch.stashed);
        assert_eq!(stashed_switch.branch, main_branch);
        let stash_list = stashes(&work);
        assert_eq!(stash_list.len(), 1);
        assert!(stash_list[0].message.contains("WIP on remote-only"));
        stash_drop(&work, &stash_list[0].reference).unwrap();
        assert!(stashes(&work).is_empty());

        // Rename and delete branches (including unmerged guard).
        assert_eq!(rename_branch(&work, "feature/test", "feature/renamed").unwrap(), "feature/renamed");
        let unmerged = delete_branch(&work, "remote-only", false, false).unwrap();
        assert!(!unmerged.deleted && unmerged.unmerged);
        let forced = delete_branch(&work, "remote-only", true, false).unwrap();
        assert!(forced.deleted && !forced.unmerged);

        // Merge with text conflict, resolve with theirs, and commit; plus abort test.
        let ident = Identity { name: "Test".into(), email: "test@example.com".into() };
        runtime.block_on(switch_branch(&work, "feature/renamed", false, false, &Log::console("switch"))).unwrap();
        std::fs::write(work.join("note.txt"), "feature side\n").unwrap();
        git(&work, &["commit", "-qam", "Feature edit"]);
        runtime.block_on(switch_branch(&work, &main_branch, false, false, &Log::console("switch"))).unwrap();
        std::fs::write(work.join("note.txt"), "main side\n").unwrap();
        git(&work, &["commit", "-qam", "Main edit"]);

        let merged = runtime.block_on(merge_branch(&work, "feature/renamed", None, &ident, &Log::console("merge"))).unwrap();
        assert_eq!(merged.outcome, MergeOutcome::Conflicts);
        assert_eq!(merged.conflicted_files, ["note.txt"]);
        assert!(status(&work).unwrap().merging);
        runtime.block_on(abort_merge(&work, &Log::console("abort"))).unwrap();
        assert!(!status(&work).unwrap().merging);

        let merged_again = runtime.block_on(merge_branch(&work, "feature/renamed", None, &ident, &Log::console("merge"))).unwrap();
        assert_eq!(merged_again.outcome, MergeOutcome::Conflicts);
        runtime.block_on(resolve_conflict(&work, "note.txt", ConflictChoice::Theirs, &Log::console("resolve"))).unwrap();
        assert_eq!(std::fs::read_to_string(work.join("note.txt")).unwrap(), "feature side\n");
        assert!(status(&work).unwrap().conflicted.is_empty());
        git(&work, &["commit", "--no-edit"]);
        assert!(!status(&work).unwrap().merging);

        // Commit detail returns changed files and capped patch text.
        let head = git::run(&work, &["rev-parse", "HEAD"]).unwrap();
        let detail = commit_detail(&work, head.trim()).unwrap();
        assert!(!detail.files.is_empty());
        assert!(!detail.truncated);

        // Stash push & pop roundtrip.
        std::fs::write(work.join("note.txt"), "stashed edit\n").unwrap();
        runtime.block_on(stash_push(&work, Some("Quick save"), &Log::console("stash"))).unwrap();
        assert_eq!(std::fs::read_to_string(work.join("note.txt")).unwrap(), "feature side\n");
        let popped = runtime.block_on(stash_apply(&work, "stash@{0}", true, &Log::console("pop"))).unwrap();
        assert!(popped.conflicts.is_empty());
        assert_eq!(std::fs::read_to_string(work.join("note.txt")).unwrap(), "stashed edit\n");

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn no_hooks_config_uses_a_regular_file_and_skips_repo_hooks() {
        let root = std::env::temp_dir().join(format!("packraven-no-hooks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "-q"]);
        std::fs::write(root.join("note.txt"), "initial\n").unwrap();
        git(&root, &["add", "note.txt"]);
        git(&root, &["commit", "-q", "-m", "Initial"]);
        git(&root, &["checkout", "-q", "-b", "other"]);

        let hooks_dir = root.join(".githooks");
        std::fs::create_dir_all(&hooks_dir).unwrap();
        let hook_script = hooks_dir.join("post-checkout");
        std::fs::write(&hook_script, "#!/bin/sh\nexit 1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&hook_script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        git(&root, &["config", "core.hooksPath", ".githooks"]);

        let cfg = no_hooks_config(&root).unwrap();
        let path = Path::new(cfg.strip_prefix("core.hooksPath=").unwrap());
        assert!(path.is_file(), "expected regular file, got {}", path.display());

        let main = git::run(&root, &["branch", "--list", "main", "master"]).unwrap();
        let default_branch = main.trim().trim_start_matches("* ").trim();
        git::run(&root, &["-c", &cfg, "checkout", "-q", default_branch]).unwrap();
        assert!(path.is_file());

        std::fs::remove_dir_all(&root).unwrap();
    }
}
