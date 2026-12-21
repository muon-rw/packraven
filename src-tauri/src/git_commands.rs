use serde::Serialize;
use tauri::{AppHandle, State};

use crate::commands::AppState;
use crate::gitops::{
    self, BranchList, Commit, CommitDetail, ConflictChoice, DeleteBranchResult, Diff, IgnoreOption, IgnorePreview, LineAction, MergePreview, MergeResult, PullPreview, StashApplyResult,
    StashEntry, Status, SwitchResult, UntrackPreview, Version,
};
use crate::jobs::Log;
use crate::modsync::Prefer;

type CmdResult<T> = Result<T, String>;

fn err(error: anyhow::Error) -> String {
    format!("{error:#}")
}

#[derive(Serialize)]
pub struct GitOverview {
    status: Status,
    commits: Vec<Commit>,
    stashes: Vec<StashEntry>,
}

// These run git, which can take a while on a big instance, so we keep them off the main thread.
#[tauri::command(async)]
pub fn git_overview(state: State<'_, AppState>) -> CmdResult<GitOverview> {
    let dir = state.settings().instance_dir;
    let (status, commits, stashes) = std::thread::scope(|scope| {
        let commits = scope.spawn(|| gitops::recent_commits(&dir, 30));
        let stashes = scope.spawn(|| gitops::stashes(&dir));
        let status = gitops::status(&dir);
        (status, commits.join().unwrap_or_default(), stashes.join().unwrap_or_default())
    });
    Ok(GitOverview { status: status.map_err(err)?, commits, stashes })
}

#[tauri::command(async)]
pub fn git_status(state: State<'_, AppState>) -> CmdResult<Status> {
    gitops::status(&state.settings().instance_dir).map_err(err)
}

#[tauri::command(async)]
pub fn git_diff(state: State<'_, AppState>, path: String, staged: bool, untracked: bool) -> CmdResult<Diff> {
    gitops::diff(&state.settings().instance_dir, &path, staged, untracked).map_err(err)
}

#[tauri::command(async)]
pub fn git_commit_detail(state: State<'_, AppState>, hash: String) -> CmdResult<CommitDetail> {
    gitops::commit_detail(&state.settings().instance_dir, &hash).map_err(err)
}

#[tauri::command(async)]
pub fn git_blob(state: State<'_, AppState>, path: String, version: Version) -> CmdResult<tauri::ipc::Response> {
    gitops::blob(&state.settings().instance_dir, &path, version).map(tauri::ipc::Response::new).map_err(err)
}

#[tauri::command(async)]
pub fn git_apply_lines(state: State<'_, AppState>, path: String, diff: String, selected: Vec<usize>, action: LineAction) -> CmdResult<()> {
    gitops::apply_lines(&state.settings().instance_dir, &path, &diff, &selected, action).map_err(err)
}

#[tauri::command(async)]
pub fn git_stage(state: State<'_, AppState>, paths: Vec<String>) -> CmdResult<()> {
    gitops::stage(&state.settings().instance_dir, &paths).map_err(err)
}

#[tauri::command(async)]
pub fn git_unstage(state: State<'_, AppState>, paths: Vec<String>) -> CmdResult<()> {
    gitops::unstage(&state.settings().instance_dir, &paths).map_err(err)
}

#[tauri::command(async)]
pub fn git_discard(state: State<'_, AppState>, tracked: Vec<String>, untracked: Vec<String>) -> CmdResult<()> {
    gitops::discard(&state.settings().instance_dir, &tracked, &untracked).map_err(err)
}

#[tauri::command(async)]
pub fn git_ignore_options(state: State<'_, AppState>, paths: Vec<String>) -> CmdResult<Vec<IgnoreOption>> {
    gitops::ignore_options(&state.settings().instance_dir, &paths).map_err(err)
}

#[tauri::command(async)]
pub fn git_ignore_preview(state: State<'_, AppState>, patterns: Vec<String>) -> CmdResult<IgnorePreview> {
    gitops::ignore_preview(&state.settings().instance_dir, &patterns).map_err(err)
}

#[tauri::command(async)]
pub fn git_ignore(state: State<'_, AppState>, patterns: Vec<String>) -> CmdResult<Vec<String>> {
    gitops::ignore(&state.settings().instance_dir, &patterns).map_err(err)
}

#[tauri::command(async)]
pub fn git_untrack_preview(state: State<'_, AppState>, paths: Vec<String>) -> CmdResult<UntrackPreview> {
    gitops::untrack_preview(&state.settings().instance_dir, &paths).map_err(err)
}

#[tauri::command(async)]
pub fn git_keep_tracking(state: State<'_, AppState>, paths: Vec<String>) -> CmdResult<Vec<String>> {
    gitops::keep_tracking(&state.settings().instance_dir, &paths).map_err(err)
}

#[tauri::command(async)]
pub fn git_untrack(state: State<'_, AppState>, paths: Vec<String>) -> CmdResult<()> {
    gitops::untrack(&state.settings().instance_dir, &paths).map_err(err)
}

#[tauri::command]
pub fn git_commit(app: AppHandle, state: State<'_, AppState>, message: String) -> CmdResult<()> {
    let settings = state.settings();
    let (dir, identity) = (settings.instance_dir.clone(), settings.identity());
    state.jobs.start(&app, "git", move |log| async move { gitops::commit(&dir, &message, &identity, &log).await })
}

#[tauri::command]
pub async fn git_pull_preview(state: State<'_, AppState>) -> CmdResult<PullPreview> {
    gitops::pull_preview(&state.settings().instance_dir).await.map_err(err)
}

#[tauri::command]
pub fn git_sync(app: AppHandle, state: State<'_, AppState>, action: String, prefer: Option<Prefer>, stash: Option<bool>) -> CmdResult<()> {
    let settings = state.settings();
    let (dir, identity) = (settings.instance_dir.clone(), settings.identity());
    let app_for_refresh = app.clone();
    state.jobs.start(&app, "git", move |log| async move {
        match action.as_str() {
            // Pull restores mods, whose future the compiler can't prove Send, so we drive it on a
            // blocking thread as revert_mods does.
            "pull" => {
                let pull_dir = dir.clone();
                let result = tauri::async_runtime::spawn_blocking(move || {
                    tauri::async_runtime::block_on(gitops::pull(&pull_dir, prefer, stash.unwrap_or(false), &identity, &log))
                })
                .await?;
                if result.is_ok() {
                    crate::mod_list::refresh_now(&app_for_refresh, &dir, crate::modsync::Lookup::Cached).await;
                }
                result
            }
            "push" => gitops::push(&dir, &log).await,
            _ => gitops::fetch(&dir, &log).await,
        }
    })
}

fn check_branch_busy(state: &AppState, switching: bool) -> CmdResult<()> {
    if switching {
        let server = state.test.server.lock().unwrap().is_some();
        let clients = state.test.client_running(crate::minecraft_auth::Slot::First) || state.test.client_running(crate::minecraft_auth::Slot::Second);
        if server || clients {
            return Err("Stop the test server and client before switching branches.".into());
        }
    }
    let running = state.jobs.running();
    let jobs: &[(&str, &str)] = if switching {
        &[
            ("publish", "publish"),
            ("mods", "mod change"),
            ("git", "Git sync"),
            ("restore", "mod restore"),
            ("test", "test run"),
            ("server-pack", "server pack build"),
            ("client-export", "client export"),
            ("modrinth-export", "Modrinth export"),
        ]
    } else {
        &[("publish", "publish"), ("mods", "mod change"), ("git", "Git sync"), ("restore", "mod restore")]
    };
    for (job, label) in jobs {
        if running.iter().any(|name| name == job) {
            return Err(format!("Wait for the current {label} to finish before {} branches.", if switching { "switching" } else { "creating" }));
        }
    }
    Ok(())
}

#[tauri::command(async)]
pub fn git_branches(state: State<'_, AppState>) -> CmdResult<BranchList> {
    gitops::branches(&state.settings().instance_dir).map_err(err)
}

#[tauri::command]
pub async fn git_switch_branch(app: AppHandle, state: State<'_, AppState>, branch: String, remote: bool, stash: Option<bool>) -> CmdResult<SwitchResult> {
    check_branch_busy(&state, true)?;
    let dir = state.settings().instance_dir;
    let log = Log::new(&app, "restore");
    let switch_dir = dir.clone();
    let result = tauri::async_runtime::spawn_blocking(move || tauri::async_runtime::block_on(gitops::switch_branch(&switch_dir, &branch, remote, stash.unwrap_or(false), &log)))
        .await
        .map_err(|e| err(e.into()))?
        .map_err(err)?;
    if result.restored_mods {
        crate::mod_list::refresh_now(&app, &dir, crate::modsync::Lookup::Cached).await;
    }
    Ok(result)
}

#[tauri::command(async)]
pub fn git_create_branch(state: State<'_, AppState>, name: String) -> CmdResult<String> {
    check_branch_busy(&state, false)?;
    gitops::create_branch(&state.settings().instance_dir, &name).map_err(err)
}

#[tauri::command(async)]
pub fn git_rename_branch(state: State<'_, AppState>, old_name: String, new_name: String) -> CmdResult<String> {
    check_branch_busy(&state, false)?;
    gitops::rename_branch(&state.settings().instance_dir, &old_name, &new_name).map_err(err)
}

#[tauri::command(async)]
pub fn git_delete_branch(state: State<'_, AppState>, name: String, force: bool, delete_remote: bool) -> CmdResult<DeleteBranchResult> {
    check_branch_busy(&state, false)?;
    gitops::delete_branch(&state.settings().instance_dir, &name, force, delete_remote).map_err(err)
}

#[tauri::command(async)]
pub fn git_merge_preview(state: State<'_, AppState>, branch: String) -> CmdResult<MergePreview> {
    gitops::merge_preview(&state.settings().instance_dir, &branch).map_err(err)
}

#[tauri::command]
pub async fn git_merge_branch(app: AppHandle, state: State<'_, AppState>, branch: String, prefer: Option<Prefer>) -> CmdResult<MergeResult> {
    check_branch_busy(&state, true)?;
    let settings = state.settings();
    let (dir, identity) = (settings.instance_dir.clone(), settings.identity());
    let log = Log::new(&app, "restore");
    let merge_dir = dir.clone();
    let result = tauri::async_runtime::spawn_blocking(move || tauri::async_runtime::block_on(gitops::merge_branch(&merge_dir, &branch, prefer, &identity, &log)))
        .await
        .map_err(|e| err(e.into()))?
        .map_err(err)?;
    if result.restored_mods {
        crate::mod_list::refresh_now(&app, &dir, crate::modsync::Lookup::Cached).await;
    }
    Ok(result)
}

#[tauri::command]
pub async fn git_resolve_conflict(app: AppHandle, state: State<'_, AppState>, path: String, choice: ConflictChoice) -> CmdResult<bool> {
    let dir = state.settings().instance_dir;
    let log = Log::new(&app, "restore");
    let work_dir = dir.clone();
    let restored = tauri::async_runtime::spawn_blocking(move || tauri::async_runtime::block_on(gitops::resolve_conflict(&work_dir, &path, choice, &log)))
        .await
        .map_err(|e| err(e.into()))?
        .map_err(err)?;
    if restored {
        crate::mod_list::refresh_now(&app, &dir, crate::modsync::Lookup::Cached).await;
    }
    Ok(restored)
}

#[tauri::command]
pub async fn git_abort_merge(app: AppHandle, state: State<'_, AppState>) -> CmdResult<bool> {
    let dir = state.settings().instance_dir;
    let log = Log::new(&app, "restore");
    let work_dir = dir.clone();
    let restored = tauri::async_runtime::spawn_blocking(move || tauri::async_runtime::block_on(gitops::abort_merge(&work_dir, &log)))
        .await
        .map_err(|e| err(e.into()))?
        .map_err(err)?;
    if restored {
        crate::mod_list::refresh_now(&app, &dir, crate::modsync::Lookup::Cached).await;
    }
    Ok(restored)
}

#[tauri::command]
pub async fn git_stash_push(app: AppHandle, state: State<'_, AppState>, message: Option<String>) -> CmdResult<bool> {
    check_branch_busy(&state, true)?;
    let dir = state.settings().instance_dir;
    let log = Log::new(&app, "restore");
    let work_dir = dir.clone();
    let restored = tauri::async_runtime::spawn_blocking(move || tauri::async_runtime::block_on(gitops::stash_push(&work_dir, message.as_deref(), &log)))
        .await
        .map_err(|e| err(e.into()))?
        .map_err(err)?;
    if restored {
        crate::mod_list::refresh_now(&app, &dir, crate::modsync::Lookup::Cached).await;
    }
    Ok(restored)
}

#[tauri::command]
pub async fn git_stash_apply(app: AppHandle, state: State<'_, AppState>, reference: String, pop: bool) -> CmdResult<StashApplyResult> {
    check_branch_busy(&state, true)?;
    let dir = state.settings().instance_dir;
    let log = Log::new(&app, "restore");
    let work_dir = dir.clone();
    let result = tauri::async_runtime::spawn_blocking(move || tauri::async_runtime::block_on(gitops::stash_apply(&work_dir, &reference, pop, &log)))
        .await
        .map_err(|e| err(e.into()))?
        .map_err(err)?;
    if result.restored_mods {
        crate::mod_list::refresh_now(&app, &dir, crate::modsync::Lookup::Cached).await;
    }
    Ok(result)
}

#[tauri::command(async)]
pub fn git_stash_drop(state: State<'_, AppState>, reference: String) -> CmdResult<()> {
    gitops::stash_drop(&state.settings().instance_dir, &reference).map_err(err)
}
