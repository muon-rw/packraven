use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::changelog;
use crate::commands::AppState;
use crate::tasks::{self, NewTask, Task, TaskBoard, TaskColumn, TaskPatch};

type CmdResult<T> = Result<T, String>;

fn err(error: anyhow::Error) -> String {
    format!("{error:#}")
}

fn notify(app: &AppHandle) {
    let _ = app.emit("tasks-changed", ());
}

#[tauri::command(async)]
pub fn tasks_load(state: State<'_, AppState>) -> CmdResult<TaskBoard> {
    let settings = state.settings();
    tasks::load_board(&settings.instance_dir, &settings.identity()).map_err(err)
}

#[tauri::command(async)]
pub fn tasks_sync(app: AppHandle, state: State<'_, AppState>, push: bool) -> CmdResult<TaskBoard> {
    let settings = state.settings();
    let board = tasks::sync_board(&settings.instance_dir, &settings.identity(), push).map_err(err)?;
    notify(&app);
    Ok(board)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedTask {
    task: Task,
    board: TaskBoard,
}

#[tauri::command(async)]
pub fn task_create(app: AppHandle, state: State<'_, AppState>, input: NewTask) -> CmdResult<CreatedTask> {
    let settings = state.settings();
    let (task, board) = tasks::create_task(&settings.instance_dir, &settings.identity(), input).map_err(err)?;
    notify(&app);
    Ok(CreatedTask { task, board })
}

#[tauri::command(async)]
pub fn task_update(app: AppHandle, state: State<'_, AppState>, id: String, patch: TaskPatch) -> CmdResult<TaskBoard> {
    let settings = state.settings();
    let board = tasks::update_task(&settings.instance_dir, &settings.identity(), &id, patch).map_err(err)?;
    notify(&app);
    Ok(board)
}

#[tauri::command(async)]
pub fn task_delete(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<TaskBoard> {
    let settings = state.settings();
    let board = tasks::delete_task(&settings.instance_dir, &settings.identity(), &id).map_err(err)?;
    notify(&app);
    Ok(board)
}

#[tauri::command(async)]
pub fn tasks_defer(app: AppHandle, state: State<'_, AppState>, ids: Vec<String>, target_version: Option<String>) -> CmdResult<TaskBoard> {
    let settings = state.settings();
    let board = tasks::defer_tasks(&settings.instance_dir, &settings.identity(), &ids, target_version).map_err(err)?;
    notify(&app);
    Ok(board)
}

#[tauri::command(async)]
pub fn tasks_archive(app: AppHandle, state: State<'_, AppState>, ids: Vec<String>, archived: bool) -> CmdResult<TaskBoard> {
    let settings = state.settings();
    let board = tasks::archive_tasks(&settings.instance_dir, &settings.identity(), &ids, archived).map_err(err)?;
    notify(&app);
    Ok(board)
}

#[tauri::command(async)]
pub fn tasks_set_columns(app: AppHandle, state: State<'_, AppState>, columns: Vec<TaskColumn>) -> CmdResult<TaskBoard> {
    let settings = state.settings();
    let board = tasks::set_columns(&settings.instance_dir, &settings.identity(), columns).map_err(err)?;
    notify(&app);
    Ok(board)
}

#[tauri::command(async)]
pub fn tasks_for_version(state: State<'_, AppState>, version: String) -> CmdResult<Vec<Task>> {
    let settings = state.settings();
    tasks::open_tasks_for_version(&settings.instance_dir, &version).map_err(err)
}

#[tauri::command(async)]
pub fn task_add_to_changelog(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<TaskBoard> {
    let settings = state.settings();
    let pack = state.pack().map_err(err)?;
    let board = tasks::load_board(&settings.instance_dir, &settings.identity()).map_err(err)?;
    let Some(task) = board.tasks.iter().find(|t| t.id == id) else {
        return Err(format!("Task {id} wasn't found."));
    };
    let mut notes = changelog::read_notes(&pack);
    let bullet = format!("- {}", task.title.trim());
    if !notes.lines().any(|line| line.trim() == bullet) {
        if !notes.is_empty() && !notes.ends_with('\n') {
            notes.push('\n');
        }
        notes.push_str(&bullet);
        notes.push('\n');
        changelog::write_notes(&pack, &notes).map_err(err)?;
    }
    let updated = tasks::update_task(
        &settings.instance_dir,
        &settings.identity(),
        &id,
        TaskPatch { changelogged: Some(true), ..Default::default() },
    )
    .map_err(err)?;
    notify(&app);
    Ok(updated)
}
