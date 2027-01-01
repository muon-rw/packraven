use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::{AppHandle, State};

use crate::commands::{pack_data_dir, AppState, CURSEFORGE_LOCKS};
use crate::export::ServerReadme;
use crate::join;
use crate::pack::{Pack, DEFAULT_SERVER_README, SERVER_ICON, SERVER_README};
use crate::server_icon;
use crate::settings::RunArgs;
use crate::setup::{self, InstanceInfo, PackSummary, SetupOptions};

type CmdResult<T> = Result<T, String>;

fn err(error: anyhow::Error) -> String {
    format!("{error:#}")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackList {
    active: Option<PathBuf>,
    packs: Vec<PackSummary>,
    instances_root: PathBuf,
}

#[tauri::command]
pub async fn list_packs(state: State<'_, AppState>) -> CmdResult<PackList> {
    let settings = state.settings();
    tauri::async_runtime::spawn_blocking(move || {
        let packs = settings.packs.iter().filter_map(|dir| setup::summarize(dir).ok()).collect();
        let active = settings.packs.iter().find(|p| setup::same_dir(p, &settings.instance_dir)).cloned();
        PackList { active, packs, instances_root: settings.instances_root() }
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn discover_instances(state: State<'_, AppState>, root: Option<PathBuf>) -> CmdResult<Vec<InstanceInfo>> {
    let settings = state.settings();
    tauri::async_runtime::spawn_blocking(move || setup::discover(&root.unwrap_or_else(|| settings.instances_root()), &settings.packs))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn inspect_instance(state: State<'_, AppState>, dir: PathBuf) -> CmdResult<InstanceInfo> {
    let packs = state.settings().packs;
    tauri::async_runtime::spawn_blocking(move || setup::inspect(&dir, &packs))
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)
}

fn activate(app: &AppHandle, dir: &Path) -> anyhow::Result<()> {
    use tauri::Manager;
    let state = app.state::<AppState>();
    state.update_settings(|s| s.activate(dir))?;
    state.rewatch(app);
    Ok(())
}

#[tauri::command]
pub fn setup_instance(app: AppHandle, state: State<'_, AppState>, dir: PathBuf, options: SetupOptions) -> CmdResult<()> {
    let finished = app.clone();
    let identity = state.settings().identity();
    state.jobs.start(&app, "setup", move |log| async move {
        // Setup can download missing mods, whose future the compiler can't prove Send, so we drive it on a
        // blocking thread as pull does.
        let setup_dir = dir.clone();
        let message = tauri::async_runtime::spawn_blocking(move || tauri::async_runtime::block_on(setup::setup(setup_dir, options, &identity, log))).await??;
        activate(&finished, &dir)?;
        Ok(message)
    })
}

// We run joins as the setup job, since both happen on the Add pack page and share its log.
#[tauri::command]
pub fn join_pack(app: AppHandle, state: State<'_, AppState>, dir: PathBuf, remote: String) -> CmdResult<()> {
    let finished = app.clone();
    state.jobs.start(&app, "setup", move |log| async move {
        let join_dir = dir.clone();
        let message = tauri::async_runtime::spawn_blocking(move || tauri::async_runtime::block_on(join::join(&join_dir, &remote, &log))).await??;
        activate(&finished, &dir)?;
        Ok(message)
    })
}

#[tauri::command]
pub async fn switch_pack(app: AppHandle, state: State<'_, AppState>, dir: PathBuf, kill_tests: bool) -> CmdResult<()> {
    if kill_tests {
        state.test.kill_all().await;
    }
    if state.test.running() {
        return Err("Stop the test server and client before switching packs.".into());
    }
    state.update_settings(|s| s.activate(&dir)).map_err(err)?;
    state.rewatch(&app);
    Ok(())
}

// We carry a pack's webhook and launch settings to its new folder, so the folder has to hold the same pack.
fn check_new_folder(from: &Path, to: &Path, packs: &[PathBuf]) -> anyhow::Result<()> {
    use anyhow::{bail, Context};
    if setup::same_dir(from, to) {
        bail!("packraven already uses that folder for this pack.");
    }
    if packs.iter().any(|p| setup::same_dir(p, to)) {
        bail!("You already added the pack in that folder. Switch to it from the pack menu instead.");
    }
    crate::instance::Instance::read_shared(to)?;
    if !to.join(crate::pack::LOCKFILE).is_file() {
        bail!("That folder has no mods.lock.json, so it isn't a copy of this pack that packraven can open. Move the pack there first, or use Add pack to set that folder up as a separate pack.");
    }
    let new_id = Pack::open(to).context("couldn't open the pack in that folder")?.config.curseforge.project_id;
    let old_id = Pack::open(from).map_or(0, |pack| pack.config.curseforge.project_id);
    if old_id != 0 && new_id != 0 && old_id != new_id {
        bail!("That folder holds a different CurseForge project. Use Add pack to add it as a separate pack.");
    }
    Ok(())
}

// A pack's data folder is named after its instance folder, so a new name needs the data moved along.
fn move_pack_data(data_dir: &Path, from: &Path, to: &Path, packs: &[PathBuf]) -> anyhow::Result<()> {
    let (old, new) = (pack_data_dir(data_dir, from), pack_data_dir(data_dir, to));
    let shared = packs.iter().any(|p| !setup::same_dir(p, from) && pack_data_dir(data_dir, p) == old);
    if old != new && old.is_dir() && !new.exists() && !shared {
        std::fs::rename(&old, &new)?;
    }
    // These are the locks we last saw in the old folder's instance. Compared with another instance,
    // every difference would look like a mod you unlocked in the CurseForge app.
    match std::fs::remove_file(new.join(CURSEFORGE_LOCKS)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

#[tauri::command]
pub async fn change_pack_folder(app: AppHandle, state: State<'_, AppState>, dir: PathBuf, kill_tests: bool) -> CmdResult<()> {
    let settings = state.settings();
    check_new_folder(&settings.instance_dir, &dir, &settings.packs).map_err(err)?;
    if kill_tests {
        state.test.kill_all().await;
    }
    if state.test.running() {
        return Err("Stop the test server and client before changing the pack's folder.".into());
    }
    move_pack_data(&state.data_dir(), &settings.instance_dir, &dir, &settings.packs).map_err(err)?;
    state.update_settings(|s| s.relocate(&settings.instance_dir, &dir)).map_err(err)?;
    state.rewatch(&app);
    Ok(())
}

#[tauri::command]
pub fn remove_pack(app: AppHandle, state: State<'_, AppState>, dir: PathBuf) -> CmdResult<()> {
    state.update_settings(|s| s.remove(&dir)).map_err(err)?;
    state.rewatch(&app);
    Ok(())
}

#[tauri::command]
pub fn update_hooks(state: State<'_, AppState>) -> CmdResult<()> {
    setup::install_hooks(&state.settings().instance_dir).map_err(err)
}

#[tauri::command]
pub fn get_pack_java(state: State<'_, AppState>) -> Option<PathBuf> {
    let settings = state.settings();
    settings.pack_java(&settings.instance_dir).cloned()
}

#[tauri::command]
pub fn set_pack_java(state: State<'_, AppState>, java: Option<PathBuf>) -> CmdResult<()> {
    if let Some(java) = java.as_ref().filter(|java| !java.is_file()) {
        return Err(format!("{} isn't a file", java.display()));
    }
    state
        .update_settings(|s| {
            let pack = s.instance_dir.clone();
            s.set_pack_java(&pack, java);
        })
        .map_err(err)
}

#[tauri::command]
pub fn get_run_args(state: State<'_, AppState>) -> RunArgs {
    let settings = state.settings();
    settings.pack_run_args(&settings.instance_dir)
}

#[tauri::command]
pub fn set_run_args(state: State<'_, AppState>, args: RunArgs) -> CmdResult<()> {
    state
        .update_settings(|s| {
            let pack = s.instance_dir.clone();
            s.set_pack_run_args(&pack, args);
        })
        .map_err(err)
}

// The instance only has a thumbnail when you installed it from a published pack, which can be older than the project's icon.
#[tauri::command]
pub async fn pack_icon(state: State<'_, AppState>) -> CmdResult<Option<String>> {
    let pack = state.pack().map_err(err)?;
    let published = pack.config.targets_curseforge() || pack.config.targets_modrinth();
    let icon = if published { crate::discord::pack_project(&pack).await.logo } else { None };
    Ok(icon.or_else(|| crate::instance::Instance::read_shared(&pack.dir).ok().and_then(|instance| instance.thumbnail_url.clone())))
}

#[tauri::command]
pub fn get_server_icon(state: State<'_, AppState>) -> CmdResult<Option<String>> {
    Ok(server_icon::data_url(&state.pack().map_err(err)?))
}

#[tauri::command]
pub fn set_server_icon(state: State<'_, AppState>, image: PathBuf) -> CmdResult<Option<String>> {
    let pack = state.pack().map_err(err)?;
    let bytes = std::fs::read(&image).map_err(|e| format!("Couldn't read {}: {e}", image.display()))?;
    server_icon::save(&pack, &bytes).map_err(err)?;
    Ok(server_icon::data_url(&pack))
}

#[tauri::command]
pub async fn use_project_logo_as_server_icon(state: State<'_, AppState>) -> CmdResult<Option<String>> {
    let pack = state.pack().map_err(err)?;
    let logo = server_icon::project_logo(pack.config.curseforge.project_id).await.map_err(err)?;
    server_icon::save(&pack, &logo).map_err(err)?;
    Ok(server_icon::data_url(&pack))
}

#[tauri::command]
pub fn remove_server_icon(state: State<'_, AppState>) -> CmdResult<()> {
    match std::fs::remove_file(state.pack().map_err(err)?.dir.join(SERVER_ICON)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!("Couldn't remove server-icon.png: {error}")),
        _ => Ok(()),
    }
}

// We start your copy from the default template, so you edit the README you'd otherwise ship.
#[tauri::command]
pub fn customize_server_readme(state: State<'_, AppState>) -> CmdResult<()> {
    let path = state.pack().map_err(err)?.dir.join(SERVER_README);
    if path.exists() {
        return Ok(());
    }
    std::fs::write(&path, DEFAULT_SERVER_README).map_err(|e| format!("Couldn't create {SERVER_README}: {e}"))
}

// We preview the README a published server pack would get, since that's the one hosts download.
#[tauri::command]
pub fn server_readme(state: State<'_, AppState>) -> CmdResult<ServerReadme> {
    let pack = state.pack().map_err(err)?;
    let version = pack.version().unwrap_or_else(|| "{version}".into());
    crate::export::server_readme(&pack, &version).map_err(err)
}

#[derive(Serialize)]
pub struct ServerLaunch {
    windows: String,
    unix: String,
}

#[tauri::command]
pub fn server_launch(state: State<'_, AppState>) -> CmdResult<ServerLaunch> {
    let pack = state.pack().map_err(err)?;
    let launch = |windows| crate::export::loader_launch(&pack, windows).map_err(err);
    Ok(ServerLaunch { windows: launch(true)?, unix: launch(false)? })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack_folder(root: &Path, name: &str, project_id: u64) -> PathBuf {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("minecraftinstance.json"), "{}").unwrap();
        std::fs::write(dir.join(crate::pack::LOCKFILE), r#"{"files": []}"#).unwrap();
        std::fs::write(dir.join("packraven.toml"), format!("[curseforge]\nproject_id = {project_id}\n")).unwrap();
        dir
    }

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("packraven-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn a_pack_only_moves_to_another_copy_of_itself() {
        let root = temp_root("new-folder");
        let (old, copy, different) = (pack_folder(&root, "old", 7), pack_folder(&root, "copy", 7), pack_folder(&root, "different", 8));
        let plain = root.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        let problem = |to: &Path, packs: &[PathBuf]| check_new_folder(&old, to, packs).unwrap_err().to_string();

        check_new_folder(&old, &copy, std::slice::from_ref(&old)).unwrap();
        assert!(problem(&old, &[]).contains("already uses"));
        assert!(problem(&copy, std::slice::from_ref(&copy)).contains("already added"));
        assert!(problem(&different, &[]).contains("different CurseForge project"));
        assert!(problem(&plain, &[]).contains("not a CurseForge instance"));
        std::fs::write(plain.join("minecraftinstance.json"), "{}").unwrap();
        assert!(problem(&plain, &[]).contains("no mods.lock.json"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn moving_a_pack_keeps_its_releases_and_forgets_the_old_locks() {
        let root = temp_root("move-data");
        let (from, to) = (Path::new("/a/Old Name"), Path::new("/b/New"));
        let old = pack_data_dir(&root, from);
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("releases.json"), "[]").unwrap();
        std::fs::write(old.join(CURSEFORGE_LOCKS), "[1]").unwrap();

        move_pack_data(&root, from, to, &[from.into()]).unwrap();
        let new = pack_data_dir(&root, to);
        assert!(new.join("releases.json").exists() && !old.exists());
        assert!(!new.join(CURSEFORGE_LOCKS).exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
