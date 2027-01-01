use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use anyhow::{Context, Result};
use futures_util::{stream, StreamExt};
use serde::Serialize;
use tauri::{AppHandle, State};
use tokio::sync::watch;

use crate::changelog::{self, ModDiff};
use crate::curseforge;
use crate::export;
use crate::git;
use crate::jobs::{JobQueue, Jobs};
use crate::launch;
use crate::memory::{Memory, MemoryWarning, Process};
use crate::minecraft_auth::{Sessions, Slot};
use crate::allowlist::Allowlist;
use crate::links::Skew;
use crate::pack::{ModKey, Pack, PackConfig, Platform};
use crate::publish::{self, PublishContext, PublishOptions};
use crate::settings::Settings;
use crate::sides::{self, MetadataCache, ModSide};
use crate::modsync::{self, ModCounts};
use crate::testrun::{self, TestRun};

pub struct AppState {
    pub settings: Mutex<Settings>,
    pub settings_path: PathBuf,
    pub data_dir: PathBuf,
    pub jobs: Jobs,
    pub mod_changes: Arc<Mutex<JobQueue<crate::mod_commands::ModChange>>>,
    pub test: Arc<TestRun>,
    pub watcher: Mutex<Option<crate::watcher::PackWatcher>>,
    pub watch_error: Mutex<Option<String>>,
    pub history: Mutex<crate::history::History>,
    pub mod_list: Mutex<crate::mod_list::ModListState>,
    pub minecraft: Arc<crate::minecraft_auth::Sessions>,
    pub minecraft_sign_in: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    pub probejs: Arc<crate::probejs::ProbeCache>,
    pub datapack: Arc<crate::mcdoc::DatapackCache>,
    pub datapack_probe_stop: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
}

impl AppState {
    pub(crate) fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    pub(crate) fn rewatch(&self, app: &AppHandle) {
        self.update_presence();
        let settings = self.settings();
        let dir = settings.instance_dir;
        if crate::setup::has_hooks(&dir) {
            let _ = crate::setup::link_hooks(&dir);
        }
        let watched = (!dir.as_os_str().is_empty()).then(|| crate::watcher::watch(app.clone(), dir.clone()));
        *self.watch_error.lock().unwrap() = watched.as_ref().and_then(|w| w.as_ref().err()).map(|e| format!("{e:#}"));
        *self.watcher.lock().unwrap() = watched.and_then(Result::ok);
        if dir.is_dir() {
            crate::mcdoc::DatapackCache::spawn_warm(
                Arc::clone(&self.datapack),
                dir,
                settings.install_dir,
                Arc::clone(&self.probejs),
                Some(app.clone()),
            );
        }
    }

    pub(crate) fn update_presence(&self) {
        static PACK_ICONS: LazyLock<Mutex<HashMap<(PathBuf, u64, String), Option<String>>>> = LazyLock::new(Default::default);
        static ICON_GENERATION: AtomicU64 = AtomicU64::new(0);

        let settings = self.settings();
        crate::presence::set_settings(settings.discord_presence, settings.discord_shows_pack);
        let Some(pack) = Pack::open(&settings.instance_dir).ok() else {
            ICON_GENERATION.fetch_add(1, Ordering::SeqCst);
            crate::presence::set_pack(None);
            return;
        };
        let name = pack.name();
        let local_icon = crate::instance::Instance::read_shared(&pack.dir).ok().and_then(|instance| instance.thumbnail_url.clone());
        if local_icon.is_some() {
            ICON_GENERATION.fetch_add(1, Ordering::SeqCst);
            crate::presence::set_pack(Some(crate::presence::PackPresence { name, icon_url: local_icon }));
            return;
        }
        let key = (pack.dir.clone(), pack.config.curseforge.project_id, pack.config.modrinth.project_id.trim().to_string());
        if let Some(cached) = PACK_ICONS.lock().unwrap().get(&key).cloned() {
            ICON_GENERATION.fetch_add(1, Ordering::SeqCst);
            crate::presence::set_pack(Some(crate::presence::PackPresence { name, icon_url: cached }));
            return;
        }
        crate::presence::set_pack(Some(crate::presence::PackPresence { name: name.clone(), icon_url: None }));
        if !settings.discord_presence || !settings.discord_shows_pack || (!pack.config.targets_curseforge() && !pack.config.targets_modrinth()) {
            return;
        }
        let generation = ICON_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        tauri::async_runtime::spawn(async move {
            let icon = crate::discord::pack_project(&pack).await.logo;
            PACK_ICONS.lock().unwrap().insert(key, icon.clone());
            if ICON_GENERATION.load(Ordering::SeqCst) == generation {
                crate::presence::set_pack_icon(&name, icon);
            }
        });
    }

    pub(crate) fn data_dir(&self) -> PathBuf {
        self.data_dir.clone()
    }

    pub(crate) fn update_settings(&self, change: impl FnOnce(&mut Settings)) -> Result<()> {
        let mut settings = self.settings.lock().unwrap();
        change(&mut settings);
        settings.save(&self.settings_path)
    }

    pub(crate) fn pack(&self) -> Result<Pack> {
        Pack::open(&self.settings().instance_dir)
    }

    pub(crate) fn pack_data(&self) -> PathBuf {
        pack_data_dir(&self.data_dir, &self.settings().instance_dir)
    }

    pub(crate) fn curseforge_locks_path(&self) -> PathBuf {
        self.pack_data().join(CURSEFORGE_LOCKS)
    }

    pub(crate) fn cache_path(&self) -> PathBuf {
        self.data_dir.join("metadata-cache.json")
    }

    pub(crate) fn allowlist_path(&self) -> PathBuf {
        self.data_dir.join("curseforge-allowlist.json")
    }

    fn version(&self, pack: &Pack) -> String {
        pack.version().unwrap_or_else(|| "dev".into())
    }
}

pub const CURSEFORGE_LOCKS: &str = "curseforge-locks.json";

pub fn pack_data_dir(data_dir: &std::path::Path, instance_dir: &std::path::Path) -> PathBuf {
    let name = instance_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let slug: String = name.chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    data_dir.join("packs").join(slug)
}

type CmdResult<T> = Result<T, String>;

fn err(error: anyhow::Error) -> String {
    format!("{error:#}")
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings()
}

#[tauri::command]
pub fn save_settings(state: State<'_, AppState>, settings: Settings) -> CmdResult<()> {
    if let Some((major, java)) = settings.java_by_major.iter().find(|(_, java)| !java.is_file()) {
        return Err(format!("The Java {major} path, {}, isn't a file", java.display()));
    }
    settings.save(&state.settings_path).map_err(err)?;
    *state.settings.lock().unwrap() = settings;
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    name: String,
    version: Option<String>,
    bcc_installed: bool,
    kubejs_installed: bool,
    kubejs_logs: Vec<String>,
    minecraft: Option<String>,
    loader: Option<String>,
    lock_count: usize,
    addons: AddonCounts,
    /// Files neither platform hosts, which you need to add to git or remove.
    unhosted: Vec<String>,
    not_on_curseforge: Vec<OverrideCandidate>,
    not_on_modrinth: Vec<OverrideCandidate>,
    modrinth_error: Option<String>,
    releases_missing_modrinth: usize,
    releases_missing_server_pack: usize,
    mod_list_error: Option<String>,
    watch_error: Option<String>,
    curseforge_unlisted: bool,
    branch: Option<String>,
    ahead: u32,
    behind: u32,
    incoming: Option<ModCounts>,
    changed: Vec<String>,
    open_tasks: usize,
    last_tag: Option<String>,
    /// The version the last release tag belongs to, which isn't always the tag without its v.
    last_version: Option<String>,
    dev_jars: Vec<String>,
    project_id: u64,
    modrinth_project_id: String,
    running_jobs: Vec<String>,
    server_running: bool,
    client_running: bool,
    second_client_running: bool,
    hooks: crate::setup::HooksState,
}

/// A file a platform doesn't host, with the mod it belongs to when we know it, so you can decide whether you may share it there.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverrideCandidate {
    path: String,
    name: Option<String>,
    url: Option<String>,
    authors: Vec<String>,
    license: Option<String>,
    open_license: bool,
    /// CurseForge's list of mods it allows in packs includes this one.
    allowlisted: bool,
    /// We have the project's authors and license, or the file isn't from a project we can ask about.
    known: bool,
    /// What Modrinth has of the mod, for a CurseForge file Modrinth doesn't host.
    skew: Option<Skew>,
    /// We've looked for the mod's other versions, or there's nothing to look for.
    versions_known: bool,
    /// You locked the mod's version in Mods.
    locked: bool,
    /// A pattern for this file's other versions, so one choice covers its updates.
    any_version: Option<String>,
    /// What you decided about another version of this file, which is usually one it replaced.
    earlier: Option<EarlierChoice>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EarlierChoice {
    path: String,
    choice: OverrideChoice,
}

fn earlier_choice(pack: &Pack, platform: Platform, path: &str, any_version: Option<&str>) -> Option<EarlierChoice> {
    let any_version = any_version?;
    let (shipped, kept_off) = pack.config.override_choices(platform);
    let earlier = |list: &[String], choice| list.iter().find(|entry| *entry != path && !entry.contains('*') && export::choice_covers(any_version, entry)).map(|entry| EarlierChoice { path: entry.clone(), choice });
    earlier(shipped, OverrideChoice::Ship).or_else(|| earlier(kept_off, OverrideChoice::LeaveOut))
}

// We build the overview after every file, git and job change, so we only read the allowlist when
// there's a file to describe.
fn override_candidates(pack: &Pack, state: &AppState, cache: &MetadataCache, platform: Platform) -> Vec<OverrideCandidate> {
    if !pack.config.targets(platform) {
        return Vec::new();
    }
    let paths = export::not_on(pack, cache, platform).unwrap_or_default();
    let allowlist = if platform == Platform::Curseforge && !paths.is_empty() { Allowlist::load(&state.allowlist_path()) } else { Allowlist::default() };
    paths
        .into_iter()
        .map(|path| {
            let entry = pack.lock.files.iter().find(|e| e.path == path);
            let project = export::project_of(pack, cache, &path);
            let license = project.and_then(|p| p.license.clone()).filter(|l| !l.is_empty());
            let authors = project.and_then(|p| p.authors.clone()).unwrap_or_default();
            let skew = entry.filter(|e| platform == Platform::Modrinth && e.curseforge.is_some()).map(|e| cache.skew(&publish::skew_key(pack, e)));
            let any_version = export::any_version_pattern(&path);
            OverrideCandidate {
                earlier: earlier_choice(pack, platform, &path, any_version.as_deref()),
                any_version,
                name: project.map(|p| p.name.clone()),
                url: project.and_then(|p| p.url.clone()),
                allowlisted: platform == Platform::Curseforge && project.is_some_and(|p| allowlist.find(&p.name, &authors).is_some()),
                open_license: license.as_deref().is_some_and(export::is_open_license),
                known: entry.and_then(|e| e.key()).is_none() || project.is_some_and(|p| p.authors.is_some() && p.license.is_some()),
                versions_known: skew.is_none_or(|checked| checked.is_some()),
                locked: entry.is_some_and(|e| pack.config.updates.locked.iter().any(|key| e.has_key(key))),
                skew: skew.flatten().flatten().cloned(),
                authors,
                license,
                path,
            }
        })
        .collect()
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AddonCounts {
    mods: usize,
    resource_packs: usize,
    shader_packs: usize,
    data_packs: usize,
    other: usize,
}

fn addon_counts(pack: &Pack) -> AddonCounts {
    let mut counts = AddonCounts::default();
    for entry in &pack.lock.files {
        let slot = match entry.path.split('/').next().unwrap_or_default() {
            "mods" => &mut counts.mods,
            "resourcepacks" => &mut counts.resource_packs,
            "shaderpacks" => &mut counts.shader_packs,
            _ if entry.path.contains("datapacks/") => &mut counts.data_packs,
            _ => &mut counts.other,
        };
        *slot += 1;
    }
    counts
}

fn incoming_mods(dir: &std::path::Path) -> Option<ModCounts> {
    Some(modsync::mod_counts(&modsync::lock_at(dir, "HEAD").ok()?, &modsync::lock_at(dir, "@{upstream}").ok()?))
}

fn kubejs_logs(root: &std::path::Path) -> Vec<String> {
    let dir = root.join("logs/kubejs");
    let mut logs: Vec<String> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_file()))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| {
            let lower = name.to_lowercase();
            lower.ends_with(".log") || lower.ends_with(".txt")
        })
        .map(|name| format!("logs/kubejs/{name}"))
        .collect();
    let order = |path: &str| {
        let lower = path.to_lowercase();
        if lower.contains("/startup.") { 0 } else if lower.contains("/server.") { 1 } else if lower.contains("/client.") { 2 } else { 3 }
    };
    logs.sort_by(|a, b| order(a).cmp(&order(b)).then_with(|| a.to_lowercase().cmp(&b.to_lowercase())));
    logs
}

// We call this after file, git and job changes, and it runs git, so we keep it off the main thread.
#[tauri::command(async)]
pub fn overview(state: State<'_, AppState>) -> CmdResult<Overview> {
    let pack = state.pack().map_err(err)?;
    let mod_list = state.mod_list.lock().unwrap().clone();
    let mod_list = if crate::setup::same_dir(&mod_list.dir, &pack.dir) { mod_list } else { Default::default() };
    let pack_data = state.pack_data();
    let ((ahead, behind), last_tag, branch, changed, open_tasks) = std::thread::scope(|scope| {
        let ab = scope.spawn(|| git::ahead_behind(&pack.dir).unwrap_or((0, 0)));
        let tag = scope.spawn(|| git::last_release_tag(&pack.dir));
        let branch = scope.spawn(|| git::branch(&pack.dir));
        let changed = scope.spawn(|| git::changed_files(&pack.dir));
        let open_tasks = scope.spawn(|| crate::tasks::open_count(&pack.dir));
        (
            ab.join().unwrap_or((0, 0)),
            tag.join().unwrap_or(None),
            branch.join().unwrap_or(None),
            changed.join().unwrap_or_default(),
            open_tasks.join().unwrap_or(0),
        )
    });
    let cache = (pack.config.targets_curseforge() || pack.config.targets_modrinth()).then(|| MetadataCache::load_shared(&state.cache_path()));
    let empty_cache = MetadataCache::default();
    let cache = cache.as_deref().unwrap_or(&empty_cache);
    let releases = publish::load_releases(&pack_data.join("releases.json"));
    Ok(Overview {
        name: pack.name(),
        version: pack.version(),
        bcc_installed: pack.has_bcc(),
        kubejs_installed: pack.has_kubejs(),
        kubejs_logs: kubejs_logs(&pack.dir),
        minecraft: pack.lock.minecraft.clone(),
        loader: pack.lock.loader.as_ref().map(ToString::to_string),
        lock_count: pack.lock.files.len(),
        addons: addon_counts(&pack),
        unhosted: mod_list.unhosted,
        not_on_curseforge: override_candidates(&pack, &state, cache, Platform::Curseforge),
        not_on_modrinth: override_candidates(&pack, &state, cache, Platform::Modrinth),
        releases_missing_modrinth: if pack.config.targets_modrinth() {
            releases.iter().filter(|r| publish::awaiting_modrinth(&pack, &pack_data, r).is_some()).count()
        } else {
            0
        },
        releases_missing_server_pack: releases.iter().filter(|r| r.curseforge.as_ref().is_some_and(|c| c.awaits_server_pack())).count(),
        modrinth_error: mod_list.modrinth_error.filter(|_| pack.config.targets_modrinth()),
        mod_list_error: mod_list.error,
        watch_error: state.watch_error.lock().unwrap().clone(),
        curseforge_unlisted: crate::curseforge_app::is_unlisted(&pack.dir, &crate::curseforge_app::instance_database()),
        branch,
        ahead,
        behind,
        incoming: if behind > 0 { incoming_mods(&pack.dir) } else { None },
        changed,
        open_tasks,
        last_version: last_tag.as_deref().map(|tag| publish::version_of_tag(tag, &releases)),
        last_tag,
        dev_jars: export::local_dev_jars(&pack),
        project_id: pack.config.curseforge.project_id,
        modrinth_project_id: pack.config.modrinth.project_id.trim().to_string(),
        running_jobs: state.jobs.running(),
        server_running: state.test.server.lock().unwrap().is_some(),
        client_running: state.test.client_running(Slot::First),
        second_client_running: state.test.client_running(Slot::Second),
        hooks: crate::setup::hooks_state(&pack.dir),
    })
}

#[tauri::command]
pub fn get_pack_config(state: State<'_, AppState>) -> CmdResult<PackConfig> {
    Ok(state.pack().map_err(err)?.config)
}

#[tauri::command]
pub fn save_pack_config(state: State<'_, AppState>, config: PackConfig) -> CmdResult<()> {
    let mut pack = state.pack().map_err(err)?;
    pack.config = config;
    pack.save_config().map_err(err)?;
    state.update_presence();
    Ok(())
}

// We name the pack, because you can switch packs while this is on its way.
#[tauri::command]
pub fn set_condense_mod_updates(dir: PathBuf, condense: bool) -> CmdResult<()> {
    let mut pack = Pack::open(&dir).map_err(err)?;
    pack.config.discord.condense_mod_updates = condense;
    pack.save_config().map_err(err)
}

// Publish commits whatever is on disk after its uploads, so a version changed mid-publish would
// land in the commit for the old tag.
#[tauri::command]
pub fn set_version(state: State<'_, AppState>, version: String) -> CmdResult<()> {
    if state.jobs.running().iter().any(|job| job == "publish") {
        return Err("packraven is publishing. Change the version once it finishes.".into());
    }
    state.pack().map_err(err)?.set_version(version.trim()).map_err(err)
}

#[tauri::command]
pub fn version_problem(version: String) -> Option<String> {
    crate::pack::version_problem(&version)
}

#[tauri::command]
pub fn get_notes(state: State<'_, AppState>) -> CmdResult<String> {
    Ok(changelog::read_notes(&state.pack().map_err(err)?))
}

#[tauri::command]
pub fn save_notes(state: State<'_, AppState>, text: String) -> CmdResult<()> {
    changelog::write_notes(&state.pack().map_err(err)?, &text).map_err(err)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangelogPreview {
    diff: ModDiff,
    markdown: String,
    /// The part we add below your notes, so the editor can preview notes you haven't saved yet.
    mod_changes: String,
}

#[tauri::command]
pub async fn changelog_preview(state: State<'_, AppState>) -> CmdResult<ChangelogPreview> {
    let pack = state.pack().map_err(err)?;
    let baseline_path = state.pack_data().join(changelog::BASELINE_FILE);
    let prev_dir = pack.dir.clone();
    let (folder, previous) = tokio::join!(
        modsync::folder_lock(&pack.dir),
        tauri::async_runtime::spawn_blocking(move || changelog::previous_lock(&prev_dir, &baseline_path)),
    );
    // We diff the mods folder rather than the mod list, so the preview already shows changes you
    // haven't recorded yet. If the folder can't be read as a lock, we fall back to the list.
    let folder = folder.unwrap_or_else(|_| pack.lock.clone());
    let diff = match previous.map_err(|e| e.to_string())?.map_err(err)? {
        Some(previous) => changelog::mod_diff_cached(&pack, &folder, previous, &state.cache_path()).await.map_err(err)?,
        None => changelog::ModDiff::default(),
    };
    let markdown = changelog::render(&changelog::read_notes(&pack), &diff);
    let mod_changes = changelog::render("", &diff);
    Ok(ChangelogPreview { diff, markdown, mod_changes })
}

// `fresh` asks CurseForge again about every jar it didn't recognize, which you want when you check
// for updates right after uploading one.
#[tauri::command]
pub async fn resync_mod_list(app: AppHandle, state: State<'_, AppState>, fresh: bool) -> CmdResult<()> {
    let dir = state.settings().instance_dir;
    if !dir.as_os_str().is_empty() {
        crate::mod_list::resync(&app, &dir, if fresh { modsync::Lookup::Fresh } else { modsync::Lookup::Cached }).await;
    }
    Ok(())
}

#[tauri::command]
pub async fn track_directly(app: AppHandle, state: State<'_, AppState>, paths: Vec<String>) -> CmdResult<()> {
    let dir = state.settings().instance_dir;
    modsync::track_directly(&dir, &paths).map_err(err)?;
    crate::mod_list::refresh_now(&app, &dir, modsync::Lookup::Cached).await;
    Ok(())
}

#[tauri::command]
pub fn revert_mods(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let dir = state.settings().instance_dir;
    // The restore future borrows lock entries across its download stream, which the compiler can't
    // prove Send, so we drive it on a blocking thread the way the git hook's CLI does.
    state.jobs.start(&app, "restore", move |log| async move {
        tauri::async_runtime::spawn_blocking(move || {
            let _guard = modsync::MOD_LIST_GUARD.blocking_lock();
            git::run(&dir, &["checkout", "HEAD", "--", crate::pack::LOCKFILE])?;
            tauri::async_runtime::block_on(modsync::restore(&dir, &log))
        })
        .await??;
        Ok("Your mods match the last commit again.".into())
    })
}

#[tauri::command]
pub fn set_compare_baseline(state: State<'_, AppState>, zip: String) -> CmdResult<()> {
    let baseline = changelog::baseline_from_zip(std::path::Path::new(&zip)).map_err(err)?;
    changelog::save_baseline(&state.pack_data().join(changelog::BASELINE_FILE), &baseline).map_err(err)
}

#[tauri::command]
pub fn clear_compare_baseline(state: State<'_, AppState>) -> CmdResult<()> {
    changelog::clear_baseline(&state.pack_data().join(changelog::BASELINE_FILE)).map_err(err)
}

#[tauri::command]
pub async fn server_sides(state: State<'_, AppState>) -> CmdResult<Vec<ModSide>> {
    let pack = state.pack().map_err(err)?;
    classify_cached(&state.cache_path(), &pack).await.map_err(err)
}

#[tauri::command]
pub fn set_side_override(state: State<'_, AppState>, key: String, mode: String) -> CmdResult<()> {
    let key: ModKey = key.parse()?;
    let mut pack = state.pack().map_err(err)?;
    let server = &mut pack.config.server;
    server.client_only.retain(|k| *k != key);
    server.keep.retain(|k| *k != key);
    match mode.as_str() {
        "client" => server.client_only.push(key),
        "keep" => server.keep.push(key),
        _ => {}
    }
    server.client_only.sort_unstable();
    server.keep.sort_unstable();
    pack.save_config().map_err(err)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preflight {
    problems: Vec<String>,
    warnings: Vec<String>,
    untested: Option<testrun::Untested>,
    tag_taken: bool,
    client: publish::UploadNames,
    server: publish::UploadNames,
    modrinth_file: String,
    curseforge_shipped: Vec<OverrideFileView>,
    curseforge_left_out: Vec<OverrideFileView>,
    modrinth_shipped: Vec<OverrideFileView>,
    modrinth_left_out: Vec<OverrideFileView>,
}

#[tauri::command(async)]
pub fn publish_preflight(state: State<'_, AppState>, version: String) -> CmdResult<Preflight> {
    let mod_list = state.mod_list.lock().unwrap().clone();
    let pack = state.pack().map_err(err)?;
    let version = version.trim();
    let mut cache = MetadataCache::load(&state.cache_path());
    let warnings = publish::preflight_warnings(&pack, &mut cache);
    if cache.read_new_manifests() {
        let _ = cache.save(&state.cache_path());
    }
    let allowlist = Allowlist::load(&state.allowlist_path());
    let decided = |platform| -> CmdResult<(Vec<OverrideFileView>, Vec<OverrideFileView>)> {
        if !pack.config.targets(platform) {
            return Ok((Vec::new(), Vec::new()));
        }
        let files = export::override_files_for(&pack, &cache, platform).map_err(err)?;
        let view = |path, author| file_view(&pack, &cache, &allowlist, path, author);
        Ok((files.shipped.into_iter().map(|(path, author)| view(path, author)).collect(), files.left_out.into_iter().map(|path| view(path, None)).collect()))
    };
    let (curseforge_shipped, curseforge_left_out) = decided(Platform::Curseforge)?;
    let (modrinth_shipped, modrinth_left_out) = decided(Platform::Modrinth)?;
    Ok(Preflight {
        problems: {
            let mut problems = publish::preflight(&pack, &cache, version, &mod_list.unhosted, mod_list.modrinth_error.as_deref(), &state.settings().identity());
            let pack_data = state.pack_data();
            let finished = |r: &publish::Release| r.version == version && unfinished(Some(&pack), &pack_data, r.clone()).is_none();
            // A finished release almost always has its tag, and preflight already reports that.
            if !publish::tag_exists(&pack, version) && publish::load_releases(&pack_data.join("releases.json")).iter().any(finished) {
                problems.push(format!("You already published {version}. Change the version to publish again."));
            }
            problems
        },
        warnings,
        untested: testrun::untested(&state.pack_data(), &pack),
        tag_taken: !version.is_empty() && publish::tag_exists(&pack, version),
        client: publish::default_client_names(&pack),
        server: publish::default_server_names(&pack),
        modrinth_file: pack.modrinth_pack_name("{version}"),
        curseforge_shipped,
        curseforge_left_out,
        modrinth_shipped,
        modrinth_left_out,
    })
}

#[tauri::command]
pub fn build_client_export(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let pack = state.pack().map_err(err)?;
    let out_dir = state.pack_data().join("builds").join(state.version(&pack));
    let cache_path = state.cache_path();
    state.jobs.start(&app, "client-export", move |log| async move {
        let path = export::client_export(&pack, &MetadataCache::load(&cache_path), &pack.version().unwrap_or_else(|| "dev".into()), &out_dir, &log)?;
        Ok(path.to_string_lossy().into_owned())
    })
}

#[tauri::command]
pub fn build_modrinth_export(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let pack = state.pack().map_err(err)?;
    let out_dir = state.pack_data().join("builds").join(state.version(&pack));
    let cache_path = state.cache_path();
    state.jobs.start(&app, "modrinth-export", move |log| async move {
        let sides = classify_cached(&cache_path, &pack).await?;
        let path = export::modrinth_export(&pack, &sides, &MetadataCache::load(&cache_path), &pack.version().unwrap_or_else(|| "dev".into()), &out_dir, &log)?;
        Ok(path.to_string_lossy().into_owned())
    })
}

#[tauri::command]
pub fn upload_release_server_pack(app: AppHandle, state: State<'_, AppState>, version: String) -> CmdResult<()> {
    let pack = state.pack().map_err(err)?;
    let paths = release_paths(&state);
    state.jobs.start(&app, "publish", move |log| async move { Ok(publish::upload_release_server_pack(&pack, &paths, &version, false, &log).await?.summary(&version)) })
}

#[tauri::command]
pub fn replace_curseforge_file(app: AppHandle, state: State<'_, AppState>, version: String, file: publish::PackFile) -> CmdResult<()> {
    let pack = state.pack().map_err(err)?;
    let paths = release_paths(&state);
    state.jobs.start(&app, "publish", move |log| async move { publish::replace_curseforge_file(&pack, &paths, &version, file, &log).await })
}

#[tauri::command]
pub fn mark_server_pack_uploaded(state: State<'_, AppState>, version: String, link: Option<String>) -> CmdResult<Option<u64>> {
    let file_id = publish::mark_server_pack_uploaded(&state.pack_data(), &version, link.as_deref()).map_err(err)?;
    crate::announcer::check_soon();
    Ok(file_id)
}

#[tauri::command]
pub fn finish_release(app: AppHandle, state: State<'_, AppState>, version: String) -> CmdResult<()> {
    let pack = state.pack().map_err(err)?;
    let paths = release_paths(&state);
    let identity = state.settings().identity();
    state.jobs.start(&app, "publish", move |log| async move { publish::finish_release(&pack, &identity, &paths, &version, &log).await })
}

fn release_paths(state: &AppState) -> publish::ReleasePaths {
    publish::ReleasePaths { data_dir: state.data_dir.clone(), pack_data: state.pack_data(), cache_path: state.cache_path() }
}

#[tauri::command]
pub fn upload_release_to_modrinth(app: AppHandle, state: State<'_, AppState>, version: String) -> CmdResult<()> {
    let pack = state.pack().map_err(err)?;
    let pack_data = state.pack_data();
    state.jobs.start(&app, "publish", move |log| async move { publish::upload_release_to_modrinth(&pack, &pack_data, &version, &log).await })
}

#[derive(serde::Deserialize, Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum OverrideChoice {
    Ship,
    LeaveOut,
}

// Platforms ask for permission to share each file they don't host, so we record choices by path. The
// one pattern we write is for every version of one file, which you ask for in Publish once you've
// looked at a version. It replaces the choices about the versions it covers. Without a choice, the
// file is undecided again.
#[tauri::command]
pub fn set_override_choice(state: State<'_, AppState>, platform: Platform, paths: Vec<String>, choice: Option<OverrideChoice>) -> CmdResult<()> {
    let mut pack = state.pack().map_err(err)?;
    let (shipped, kept_off) = pack.config.override_choices_mut(platform);
    for (list, kind) in [(shipped, OverrideChoice::Ship), (kept_off, OverrideChoice::LeaveOut)] {
        list.retain(|entry| !paths.iter().any(|path| export::choice_covers(path, entry)));
        if choice == Some(kind) {
            list.extend(paths.iter().cloned());
            list.sort();
        }
    }
    pack.save_config().map_err(err)
}

/// A file a platform doesn't host, with what you'd want to know when you decide about it or review it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverrideFileView {
    path: String,
    name: Option<String>,
    license: Option<String>,
    open_license: bool,
    allowlisted: bool,
    /// The author whose permission ships it, when that's why the pack carries it.
    author: Option<String>,
    /// For a choice about every version of a file, the versions in the pack now.
    matches: Vec<String>,
    /// A pattern for this file's other versions, when the choice is for one file.
    any_version: Option<String>,
}

fn file_view(pack: &Pack, cache: &MetadataCache, allowlist: &Allowlist, path: String, author: Option<String>) -> OverrideFileView {
    let project = export::project_of(pack, cache, &path);
    let license = project.and_then(|p| p.license.clone()).filter(|l| !l.is_empty());
    let allowlisted = project.is_some_and(|p| allowlist.find(&p.name, p.authors.as_deref().unwrap_or_default()).is_some());
    let any_version = (!path.contains('*')).then(|| export::any_version_pattern(&path)).flatten();
    OverrideFileView { name: project.map(|p| p.name.clone()), open_license: license.as_deref().is_some_and(export::is_open_license), allowlisted, license, author, path, matches: Vec::new(), any_version }
}

// We describe a pattern by the first version it matches, since every version is the same project.
fn choice_view(pack: &Pack, cache: &MetadataCache, allowlist: &Allowlist, files: &export::OverrideFiles, choice: &str) -> OverrideFileView {
    if !choice.contains('*') {
        return file_view(pack, cache, allowlist, choice.to_string(), None);
    }
    let all = files.undecided.iter().chain(files.shipped.iter().map(|(path, _)| path)).chain(&files.left_out);
    let mut matches: Vec<String> = all.filter(|path| export::choice_covers(choice, path)).cloned().collect();
    matches.sort();
    let mut view = file_view(pack, cache, allowlist, matches.first().cloned().unwrap_or_default(), None);
    view.path = choice.to_string();
    view.matches = matches;
    view.any_version = None;
    view
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorPermission {
    author: String,
    files: Vec<OverrideFileView>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverrideChoices {
    shipped: Vec<OverrideFileView>,
    by_author: Vec<AuthorPermission>,
    kept_off: Vec<OverrideFileView>,
}

#[tauri::command(async)]
pub fn override_choices(state: State<'_, AppState>, platform: Platform) -> CmdResult<OverrideChoices> {
    let pack = state.pack().map_err(err)?;
    let cache = MetadataCache::load(&state.cache_path());
    let allowlist = if platform == Platform::Curseforge { Allowlist::load(&state.allowlist_path()) } else { Allowlist::default() };
    let files = export::override_files_for(&pack, &cache, platform).map_err(err)?;
    let view = |path: &String, author: Option<String>| file_view(&pack, &cache, &allowlist, path.clone(), author);
    let by_author = pack
        .config
        .allowed_authors(platform)
        .iter()
        .map(|author| AuthorPermission {
            author: author.clone(),
            files: files.shipped.iter().filter(|(_, by)| by.as_ref().is_some_and(|by| by.eq_ignore_ascii_case(author))).map(|(path, by)| view(path, by.clone())).collect(),
        })
        .collect();
    let (shipped, kept_off) = pack.config.override_choices(platform);
    let choice = |entry: &String| choice_view(&pack, &cache, &allowlist, &files, entry);
    Ok(OverrideChoices { shipped: shipped.iter().map(choice).collect(), by_author, kept_off: kept_off.iter().map(choice).collect() })
}

/// Looks up the authors, licenses and other versions of the files a platform doesn't host, and
/// CurseForge's list of the mods it allows in packs.
#[tauri::command]
pub async fn look_up_override_candidates(state: State<'_, AppState>) -> CmdResult<()> {
    let pack = state.pack().map_err(err)?;
    let cache_path = state.cache_path();
    let mut cache = MetadataCache::load(&cache_path);
    publish::look_up_override_candidates(&pack, &mut cache).await.map_err(err)?;
    cache.save(&cache_path).map_err(err)?;
    let skews = publish::look_up_modrinth_skews(&pack, &mut cache).await;
    cache.save(&cache_path).map_err(err)?;
    if pack.config.targets_curseforge() {
        Allowlist::refresh(&state.allowlist_path()).await.map_err(err)?;
    }
    let found_twins = skews.map_err(err)?;
    if !found_twins.is_empty() {
        modsync::set_modrinth_files(&pack.dir, &found_twins).await.map_err(err)?;
    }
    Ok(())
}

#[tauri::command]
pub fn set_modrinth_author(state: State<'_, AppState>, author: String, allowed: bool) -> CmdResult<()> {
    let mut pack = state.pack().map_err(err)?;
    let authors = &mut pack.config.modrinth.allowed_authors;
    authors.retain(|a| !a.eq_ignore_ascii_case(&author));
    if allowed {
        authors.push(author);
        authors.sort_by_key(|a| a.to_lowercase());
    }
    pack.save_config().map_err(err)
}

/// Lists Modrinth's own build of a file's version in the Modrinth pack, or stops listing it. Your mods
/// folder and the CurseForge pack keep CurseForge's build either way.
#[tauri::command]
pub async fn use_modrinth_build(state: State<'_, AppState>, path: String, using: bool) -> CmdResult<()> {
    let pack = state.pack().map_err(err)?;
    let build = if using {
        let entry = pack.lock.files.iter().find(|e| e.path == path).ok_or("That file isn't in the mod list any more.")?;
        let cache = MetadataCache::load(&state.cache_path());
        let skew = cache.skew(&publish::skew_key(&pack, entry)).flatten();
        Some(skew.and_then(|s| s.modrinth_build.clone()).ok_or("packraven no longer knows Modrinth's build of it. Reopen Publish to check again.")?.file)
    } else {
        None
    };
    modsync::set_modrinth_files(&pack.dir, &[(path, build)]).await.map_err(err)
}

#[tauri::command]
pub async fn modrinth_project_title(id: String) -> CmdResult<Option<String>> {
    Ok(crate::modrinth::project(id.trim()).await.map_err(err)?.map(|p| p.title))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishedTo {
    curseforge: bool,
    modrinth: bool,
    server_pack_missing: Option<publish::ServerPackUpload>,
    server_pack_page: Option<String>,
    modrinth_error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnfinishedRelease {
    version: String,
    display_name: Option<String>,
    server_pack_missing: Option<publish::ServerPackUpload>,
    /// The Modrinth pack packraven built but couldn't upload.
    modrinth_missing: Option<String>,
    modrinth_error: Option<String>,
    pending: Vec<publish::PendingStep>,
    /// Whether the mods changed since the release shipped, so tagging it now would record a different mod list.
    pack_changed: bool,
}

// Reads only releases.json and the builds folder, so Publish can call it on every visit without waiting on CurseForge.
#[tauri::command(async)]
pub fn unfinished_releases(state: State<'_, AppState>) -> Vec<UnfinishedRelease> {
    let pack_data = state.pack_data();
    let pack = state.pack().ok();
    publish::load_releases(&pack_data.join("releases.json")).into_iter().rev().filter_map(|release| unfinished(pack.as_ref(), &pack_data, release)).collect()
}

fn unfinished(pack: Option<&Pack>, pack_data: &std::path::Path, release: publish::Release) -> Option<UnfinishedRelease> {
    let server_pack_missing = publish::awaiting_server_pack(pack, pack_data, &release);
    let modrinth_missing = pack.and_then(|pack| publish::awaiting_modrinth(pack, pack_data, &release)).and_then(|path| path.file_name().map(|n| n.to_string_lossy().into_owned()));
    (server_pack_missing.is_some() || modrinth_missing.is_some() || !release.pending.is_empty()).then(|| UnfinishedRelease {
        pack_changed: pack.is_some_and(|pack| publish::changed_since(pack, &release)),
        version: release.version,
        display_name: release.display_name,
        modrinth_error: release.modrinth_error.filter(|_| modrinth_missing.is_some()),
        server_pack_missing,
        modrinth_missing,
        pending: release.pending,
    })
}

#[tauri::command]
pub fn published_to(state: State<'_, AppState>, version: String) -> Option<PublishedTo> {
    let pack_data = state.pack_data();
    let releases = publish::load_releases(&pack_data.join("releases.json"));
    let release = releases.iter().find(|r| r.version == version)?;
    Some(PublishedTo {
        curseforge: release.curseforge.is_some(),
        modrinth: release.modrinth.is_some(),
        server_pack_missing: publish::awaiting_server_pack(state.pack().ok().as_ref(), &pack_data, release),
        server_pack_page: release.curseforge.as_ref().and_then(|c| c.server_file_id.map(|id| curseforge::file_page(c.project_id, id))),
        modrinth_error: release.modrinth.is_none().then(|| release.modrinth_error.clone()).flatten(),
    })
}

async fn classify_cached(cache_path: &std::path::Path, pack: &Pack) -> Result<Vec<ModSide>> {
    let shared = MetadataCache::load_shared(cache_path);
    if shared.has_all_classification(pack) {
        return Ok(sides::classify_from_cache(pack, &shared));
    }
    let mut cache = (*shared).clone();
    let sides = sides::classify(pack, &mut cache).await?;
    if cache.is_dirty() {
        cache.save(cache_path)?;
    }
    Ok(sides)
}

async fn build_server(state_data: (PathBuf, PathBuf, PathBuf), pack: &Pack, log: &crate::jobs::Log) -> Result<PathBuf> {
    let (data_dir, pack_data, cache_path) = state_data;
    let version = pack.version().unwrap_or_else(|| "dev".into());
    let sides = classify_cached(&cache_path, pack).await?;
    export::server_pack(pack, &sides, &version, &pack_data.join("builds").join(&version), &data_dir, log).await
}

#[tauri::command]
pub fn build_server_pack(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let pack = state.pack().map_err(err)?;
    let data = (state.data_dir.clone(), state.pack_data(), state.cache_path());
    state.jobs.start(&app, "server-pack", move |log| async move {
        let dir = build_server(data, &pack, &log).await?;
        let version = pack.version().unwrap_or_else(|| "dev".into());
        let out_dir = dir.parent().context("server pack folder has no parent")?;
        Ok(export::zip_server_pack(&pack, &version, out_dir, &log).await?.to_string_lossy().into_owned())
    })
}

const MODS_CHANGING: &str = "packraven is changing this pack's mods. Wait for it to finish, then try again.";

fn mods_changing(state: &AppState) -> bool {
    state.jobs.running().iter().any(|job| job == "mods")
}

#[tauri::command]
pub fn start_test(app: AppHandle, state: State<'_, AppState>, recopy_all: bool, connect: bool, second_client: bool) -> CmdResult<Option<MemoryWarning>> {
    if state.test.server.lock().unwrap().is_some() {
        return Err("the test server is already running".into());
    }
    if mods_changing(&state) {
        return Err(MODS_CHANGING.into());
    }
    let settings = state.settings();
    // We write eula=true into the test server folder, so you must accept the EULA yourself first.
    if !settings.minecraft_eula_accepted {
        return Err("Accept the Minecraft EULA before you start a test server.".into());
    }
    let clients: &[Slot] = match (connect, second_client) {
        (false, _) => &[],
        (true, false) => &[Slot::First],
        (true, true) => &[Slot::First, Slot::Second],
    };
    if let Some(slot) = clients.iter().find(|slot| crate::minecraft_auth::account(**slot).is_none()) {
        return Err(slot.sign_in_first().into());
    }
    if let Some(slot) = clients.iter().find(|slot| state.test.client_running(**slot)) {
        return Err(already_running(*slot).into());
    }
    let pack = state.pack().map_err(err)?;
    let java = launch::java(&settings).map_err(err)?;
    let warning = memory_warning(&settings, &pack, true, clients);
    let (data_dir, cache_path) = (state.data_dir.clone(), state.cache_path());
    let test_dir = state.pack_data().join("test-server");
    let tested = testrun::JoinRecord::new(&state.pack_data(), &pack).map_err(err)?;
    let run_args = settings.combined_run_args(&settings.instance_dir);
    let jobs = state.jobs.clone();
    let run = state.test.clone();
    let minecraft = state.minecraft.clone();
    let datapack_cache = state.datapack.clone();
    let launcher = ClientLauncher::new(&app, &state);
    let job_app = app.clone();
    let logged_warning = warning.clone();
    state.jobs.start(&app, "test", move |log| async move {
        if let Some(warning) = &logged_warning {
            warning.log(&log);
        }
        // We check the sign-ins before building anything, so a lapsed one fails fast.
        for &slot in clients {
            let player = crate::minecraft_commands::signed_in_player(&minecraft, slot).await?;
            testrun::announce_player(&job_app, slot, &player);
        }
        let (ready_tx, ready_rx) = watch::channel(false);
        // Copying the instance for the second client can take minutes the first time, so it copies while the server starts.
        if clients.contains(&Slot::Second) {
            launcher.start(Slot::Second, true, Some(ready_rx.clone()), None).map_err(anyhow::Error::msg)?;
        }
        let version = pack.version().unwrap_or_else(|| "dev".into());
        let sides = classify_cached(&cache_path, &pack).await?;
        let mut plan = export::test_server_plan(&pack, &sides, &version, &java, &data_dir, &log).await?;
        let proberaven_hook = crate::mcdoc::proberaven::resolve_bundled_jar(&job_app, &pack).map(|(jar_name, jar_path)| {
            plan.insert(format!("mods/{jar_name}"), crate::mirror::Planned::Copy(jar_path));
            (crate::mcdoc::proberaven::dump_output_path(&pack.dir), datapack_cache.clone())
        });
        log.info(if recopy_all { "Recopying every file in the test server folder" } else { "Syncing changed files to the test server folder" });
        let report = testrun::sync_server_dir(plan, &pack, &test_dir, recopy_all, &log)?;
        let online = testrun::online_mode(&test_dir);
        testrun::announce_server_online(&job_app, online);
        if !online {
            log.info("This pack's server.properties turns online mode off, so the test server won't check accounts");
        }
        log.info(report.to_string());
        let server_pack = Pack::open(&pack.dir)?;
        let (server_app, server_run) = (job_app.clone(), run.clone());
        jobs.start(&job_app, "server", move |server_log| async move {
            testrun::run_server(server_app, server_run, &server_pack, java, test_dir, run_args, ready_tx, tested, proberaven_hook, server_log).await
        })
        .map_err(anyhow::Error::msg)?;
        if !clients.contains(&Slot::First) {
            return Ok("Server starting".into());
        }
        log.info("Waiting for the server to finish starting");
        wait_until_ready(ready_rx).await?;
        launcher.start(Slot::First, true, None, None).map_err(anyhow::Error::msg)?;
        Ok(if clients.len() > 1 { "Server ready, clients launching" } else { "Server ready, client launching" }.into())
    })
    .map(|()| warning)
}

#[tauri::command]
pub fn datapack_probe(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let settings = state.settings();
    if !settings.minecraft_eula_accepted {
        return Err("Accept the Minecraft EULA in Test Server before running a headless registry dump.".into());
    }
    let pack = state.pack().map_err(err)?;
    let java = launch::java(&settings).map_err(err)?;
    let (data_dir, cache_path) = (state.data_dir.clone(), state.cache_path());
    let pack_data = state.pack_data();
    let run_args = settings.combined_run_args(&settings.instance_dir);
    let datapack_cache = state.datapack.clone();
    let job_app = app.clone();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
    state.jobs.start(&app, "datapack-probe", move |log| async move {
        let sides = classify_cached(&cache_path, &pack).await?;
        crate::mcdoc::proberaven::run_headless_dump(job_app, pack, sides, java, data_dir, pack_data, run_args, datapack_cache, stop_rx, log).await
    })?;
    *state.datapack_probe_stop.lock().unwrap() = Some(stop_tx);
    Ok(())
}

#[tauri::command]
pub fn datapack_probe_stop(state: State<'_, AppState>) {
    if let Some(stop) = state.datapack_probe_stop.lock().unwrap().take() {
        let _ = stop.send(());
    }
}

fn already_running(slot: Slot) -> &'static str {
    match slot {
        Slot::First => "The client is already running.",
        Slot::Second => "The second client is already running.",
    }
}

fn memory_warning(settings: &Settings, pack: &Pack, server: bool, clients: &[Slot]) -> Option<MemoryWarning> {
    let memory = Memory::now()?;
    let mut launches = Vec::new();
    if server {
        let extra_jvm = settings.combined_run_args(&settings.instance_dir).server_jvm();
        launches.push(memory.launch(Process::Server, &export::server_heap_args(pack, &extra_jvm)));
    }
    let client_args = launch::client_heap_args(settings, pack);
    for slot in clients {
        launches.push(memory.launch(if *slot == Slot::First { Process::Client } else { Process::SecondClient }, &client_args));
    }
    memory.check(launches)
}

async fn wait_until_ready(mut ready: watch::Receiver<bool>) -> Result<()> {
    while !*ready.borrow_and_update() {
        if ready.changed().await.is_err() {
            anyhow::bail!("the test server stopped before it finished starting");
        }
    }
    Ok(())
}

#[derive(Clone)]
struct ClientLauncher {
    app: AppHandle,
    jobs: Jobs,
    run: Arc<TestRun>,
    sessions: Arc<Sessions>,
    settings: Settings,
    pack_data: PathBuf,
}

impl ClientLauncher {
    fn new(app: &AppHandle, state: &AppState) -> Self {
        Self { app: app.clone(), jobs: state.jobs.clone(), run: state.test.clone(), sessions: state.minecraft.clone(), settings: state.settings(), pack_data: state.pack_data() }
    }

    fn start(&self, slot: Slot, join: bool, server_ready: Option<watch::Receiver<bool>>, warning: Option<MemoryWarning>) -> Result<(), String> {
        let this = self.clone();
        self.jobs.start(&self.app, testrun::client_job(slot), move |log| async move {
            if let Some(warning) = warning {
                warning.log(&log);
            }
            let player = crate::minecraft_commands::signed_in_player(&this.sessions, slot).await?;
            testrun::announce_player(&this.app, slot, &player);
            let dirs = testrun::client_dirs(slot, &this.settings.instance_dir, &this.pack_data);
            if slot == Slot::Second {
                let (instance, game, sync_log) = (this.settings.instance_dir.clone(), dirs.game.clone(), log.clone());
                tokio::task::spawn_blocking(move || testrun::sync_second_client(&instance, &game, &sync_log)).await??;
            }
            if let Some(ready) = server_ready {
                log.info("Waiting for the test server to finish starting");
                wait_until_ready(ready).await?;
            }
            let pack = Pack::open(&this.settings.instance_dir)?;
            testrun::run_client(this.app, this.run, &this.settings, &pack, slot, dirs, join, player, log).await
        })
    }
}

#[tauri::command]
pub fn start_client(app: AppHandle, state: State<'_, AppState>, join: bool, slot: Slot) -> CmdResult<Option<MemoryWarning>> {
    if mods_changing(&state) {
        return Err(MODS_CHANGING.into());
    }
    if crate::minecraft_auth::account(slot).is_none() {
        return Err(slot.sign_in_first().into());
    }
    if state.test.client_running(slot) {
        return Err(already_running(slot).into());
    }
    let settings = state.settings();
    let warning = memory_warning(&settings, &state.pack().map_err(err)?, false, &[slot]);
    ClientLauncher::new(&app, &state).start(slot, join, None, warning.clone())?;
    Ok(warning)
}

#[tauri::command]
pub async fn server_command(state: State<'_, AppState>, line: String) -> CmdResult<()> {
    let server = state.test.server.lock().unwrap().clone().ok_or("the server is not running")?;
    server.send(&line).await.map_err(err)
}

#[tauri::command]
pub async fn reload_kubejs_server(app: AppHandle, state: State<'_, AppState>) -> CmdResult<testrun::KubejsSyncReport> {
    let server = state.test.server.lock().unwrap().clone().ok_or("the server is not running")?;
    let pack = state.pack().map_err(err)?;
    let test_dir = state.pack_data().join("test-server");
    let client_started = state.test.client.lock().unwrap().as_ref().map(|client| client.started);
    let report = tauri::async_runtime::spawn_blocking(move || testrun::sync_kubejs_to_server(&pack, &test_dir, client_started))
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)?;
    server.send(testrun::KUBEJS_RELOAD_COMMAND).await.map_err(err)?;
    let summary = format!(
        "Synced KubeJS server files ({} updated, {} removed) and sent /{}",
        report.updated, report.removed, testrun::KUBEJS_RELOAD_COMMAND
    );
    crate::jobs::Log::new(&app, "server").info(summary);
    Ok(report)
}

#[tauri::command]
pub fn kill_process(state: State<'_, AppState>, which: String) -> CmdResult<()> {
    let slot = match which.as_str() {
        "server" => &state.test.server,
        "second-client" => &state.test.second_client,
        _ => &state.test.client,
    };
    if let Some(process) = slot.lock().unwrap().as_ref() {
        process.kill();
    }
    Ok(())
}

#[tauri::command]
pub fn publish(app: AppHandle, state: State<'_, AppState>, options: PublishOptions) -> CmdResult<()> {
    let pack = state.pack().map_err(err)?;
    let announce = pack.config.discord.announce_on_approval && state.settings().webhook(&pack.dir).is_some();
    let context = PublishContext {
        announce,
        pack,
        identity: state.settings().identity(),
        data_dir: state.data_dir.clone(),
        pack_data: state.pack_data(),
        cache_path: state.cache_path(),
    };
    state.jobs.start(&app, "publish", move |log| publish::publish(context, options, log))
}

#[tauri::command]
pub fn update_checker_setup(state: State<'_, AppState>) -> CmdResult<Option<crate::update_checker::Setup>> {
    Ok(crate::update_checker::setup(&state.pack().map_err(err)?))
}

#[tauri::command]
pub async fn update_checker_problem(state: State<'_, AppState>) -> CmdResult<Option<String>> {
    Ok(crate::update_checker::problem(&state.pack().map_err(err)?).await)
}

#[tauri::command]
pub async fn add_to_update_checker(state: State<'_, AppState>, version: String) -> CmdResult<String> {
    let pack = state.pack().map_err(err)?;
    crate::update_checker::add_release(&pack, &state.pack_data().join("releases.json"), &version).await.map_err(err)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseStatus {
    version: String,
    published_at: String,
    announce: bool,
    announced_at: Option<String>,
    announcement_images: Vec<String>,
    display_name: Option<String>,
    release_type: Option<String>,
    curseforge: Option<CurseforgeStatus>,
    modrinth: Option<ModrinthStatus>,
    /// The Modrinth pack packraven would upload, when the pack is on Modrinth but this release isn't yet.
    modrinth_missing: Option<String>,
    server_pack_missing: Option<publish::ServerPackUpload>,
    /// Whether the mods changed since the release shipped, so a server pack built now wouldn't match it.
    pack_changed: bool,
    /// Whether packraven still has the client pack it published, which replacing the client pack reuses.
    client_zip_present: bool,
    update_checker: Option<crate::update_checker::Entry>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurseforgeStatus {
    project_id: u64,
    file_id: u64,
    status: String,
    server_status: String,
    server_pack_linked: Option<bool>,
    /// What each file's status means for you; None when CurseForge returned no file.
    state: Option<curseforge::FileState>,
    server_state: Option<curseforge::FileState>,
    /// When each file went up to CurseForge, so you can tell how long a review has taken.
    uploaded: Option<String>,
    server_uploaded: Option<String>,
    /// Each file's page in CurseForge's author dashboard, where you read its review and can delete it.
    page: String,
    server_page: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModrinthStatus {
    status: String,
    url: String,
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attention {
    file: &'static str,
    state: curseforge::FileState,
}

/// Returns the first of a release's CurseForge files that waits on you, so Publish can point you at Releases.
#[tauri::command]
pub async fn release_attention(state: State<'_, AppState>, version: String) -> CmdResult<Option<Attention>> {
    let Some(release) = publish::load_releases(&state.pack_data().join("releases.json")).into_iter().find(|r| r.version == version) else { return Ok(None) };
    let recent = release.uploaded_to_curseforge_recently();
    let Some(published) = release.curseforge else { return Ok(None) };
    for (file, id, approved) in [("client", Some(published.file_id), published.client_approved), ("server", published.server_file_id, published.server_approved)] {
        let Some(id) = id else { continue };
        let (_, found) = describe_file(&curseforge::release_file(published.project_id, id, false, approved).await, recent);
        if let Some(found) = found.filter(|s| s.needs_you()) {
            return Ok(Some(Attention { file, state: found }));
        }
    }
    Ok(None)
}

#[tauri::command]
pub async fn abort_release(state: State<'_, AppState>, version: String) -> CmdResult<publish::AbortReleaseResult> {
    let pack = state.pack().map_err(err)?;
    let pack_data = state.pack_data();
    publish::abort_release(&pack, &pack_data, &version).await.map_err(err)
}

// CurseForge's API answers for files under review too, so a missing file was deleted, unless it went
// up minutes ago and CurseForge is still processing it. A failed lookup tells us nothing either way.
fn describe_file(lookup: &Result<Option<curseforge::CfFile>>, recent: bool) -> (String, Option<curseforge::FileState>) {
    match lookup {
        Ok(Some(file)) => (curseforge::file_status_name(file.file_status).into(), Some(curseforge::file_state(file.file_status))),
        Ok(None) if recent => ("Processing".into(), Some(curseforge::FileState::Processing)),
        Ok(None) => ("Gone from CurseForge".into(), Some(curseforge::FileState::Deleted)),
        Err(_) => ("Couldn't check".into(), None),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleasesPage {
    releases: Vec<ReleaseStatus>,
    total: usize,
}

struct ReleaseUpdates {
    version: String,
    adopted_server_id: Option<u64>,
    client_approved: bool,
    server_approved: bool,
}

async fn release_status(pack: Option<&Pack>, pack_data: &std::path::Path, mut release: publish::Release, fresh: bool) -> (ReleaseStatus, Option<ReleaseUpdates>) {
    let cf_release = release.curseforge.clone();
    let mr_release = release.modrinth.clone();
    let recent = release.uploaded_to_curseforge_recently();

    let cf_fut = async {
        let Some(published) = cf_release else { return (None, None, false, false) };
        let client_fut = curseforge::release_file(published.project_id, published.file_id, fresh, published.client_approved);
        let (file_lookup, pre_server_lookup) = match published.server_file_id {
            Some(id) => {
                let (client, server) = tokio::join!(client_fut, curseforge::release_file(published.project_id, id, fresh, published.server_approved));
                (client, Some(server))
            }
            None => (client_fut.await, None),
        };
        let file = file_lookup.as_ref().ok().cloned().flatten();
        let mut linked_server = file.as_ref().and_then(|f| f.server_pack_file_id);
        let mut adopted_id = None;
        let mut server_file_id = published.server_file_id;
        let mut server_lookup = pre_server_lookup;
        if server_file_id.is_none()
            && linked_server.is_none()
            && published.server_pack_uploaded_by_you
            && file.as_ref().is_some_and(|f| curseforge::file_state(f.file_status) == curseforge::FileState::Approved)
        {
            linked_server = curseforge::web_server_pack_id(published.project_id, published.file_id).await;
        }
        // A server pack you uploaded yourself shows up as the client pack's server pack once CurseForge makes the client pack public.
        if let (None, Some(id)) = (server_file_id, linked_server) {
            adopted_id = Some(id);
            server_file_id = Some(id);
            server_lookup = Some(curseforge::release_file(published.project_id, id, fresh, false).await);
        }
        let (status, state) = describe_file(&file_lookup, recent);
        let (server_status, server_state) = match (&server_lookup, published.server_pack_uploaded_by_you) {
            (Some(lookup), _) => describe_file(lookup, recent),
            (None, true) => ("Uploaded by you".into(), None),
            (None, false) => ("Not uploaded".into(), None),
        };
        let client_newly_approved = !published.client_approved && state == Some(curseforge::FileState::Approved);
        let server_newly_approved = !published.server_approved && server_state == Some(curseforge::FileState::Approved);
        let server_file = server_lookup.as_ref().and_then(|l| l.as_ref().ok()).and_then(Option::as_ref);
        let uploaded = |lookup: Option<&Result<Option<curseforge::CfFile>>>| lookup.and_then(|l| l.as_ref().ok()).and_then(Option::as_ref).map(|f| f.file_date.clone()).filter(|d| !d.is_empty());
        let cf_status = CurseforgeStatus {
            project_id: published.project_id,
            file_id: published.file_id,
            status,
            server_status,
            server_pack_linked: server_file_id.and_then(|server_id| {
                linked_server.map(|id| id == server_id).or_else(|| server_file.and_then(|f| f.is_server_pack))
            }),
            state,
            server_state,
            uploaded: uploaded(Some(&file_lookup)),
            server_uploaded: uploaded(server_lookup.as_ref()),
            page: curseforge::file_page(published.project_id, published.file_id),
            server_page: server_file_id.map(|id| curseforge::file_page(published.project_id, id)),
        };
        (Some(cf_status), adopted_id, client_newly_approved, server_newly_approved)
    };

    let mr_fut = async {
        let Some(published) = mr_release else { return None };
        let status = match crate::modrinth::version(&published.version_id).await {
            Ok(Some(version)) => version.status.as_deref().map_or_else(|| "Listed".to_string(), capitalized),
            Ok(None) => "Deleted".into(),
            Err(_) => "Unknown".into(),
        };
        Some(ModrinthStatus { status, url: format!("https://modrinth.com/project/{}/version/{}", published.project_id, published.version_id) })
    };

    let ((curseforge, adopted_id, client_approved, server_approved), modrinth) = tokio::join!(cf_fut, mr_fut);
    if let Some(id) = adopted_id {
        publish::adopt_server_pack(&mut release, id);
    }
    let updates = (adopted_id.is_some() || client_approved || server_approved).then(|| ReleaseUpdates {
        version: release.version.clone(),
        adopted_server_id: adopted_id,
        client_approved,
        server_approved,
    });

    let status = ReleaseStatus {
        modrinth_missing: pack.and_then(|pack| publish::awaiting_modrinth(pack, pack_data, &release)).and_then(|path| path.file_name().map(|n| n.to_string_lossy().into_owned())),
        server_pack_missing: publish::awaiting_server_pack(pack, pack_data, &release),
        pack_changed: pack.is_some_and(|pack| publish::changed_since(pack, &release)),
        client_zip_present: pack.is_some_and(|pack| pack_data.join("builds").join(&release.version).join(pack.client_zip_name(&release.version)).exists()),
        display_name: release.display_name,
        release_type: release.release_type,
        version: release.version,
        published_at: release.published_at,
        announce: release.announce,
        announced_at: release.announced_at,
        announcement_images: release.announcement_images,
        update_checker: release.update_checker,
        curseforge,
        modrinth,
    };
    (status, updates)
}

#[tauri::command]
pub async fn releases(state: State<'_, AppState>, offset: Option<usize>, limit: Option<usize>, fresh: Option<bool>) -> CmdResult<ReleasesPage> {
    let settings = state.settings();
    let has_webhook = settings.webhook(&settings.instance_dir).is_some();
    let pack = state.pack().ok();
    let pack_data = state.pack_data();
    let fresh = fresh.unwrap_or(false);
    let releases_path = pack_data.join("releases.json");
    let stored = publish::load_releases(&releases_path);
    let total = stored.len();
    let slice: Vec<publish::Release> = stored.into_iter().rev().skip(offset.unwrap_or(0)).take(limit.unwrap_or(total)).collect();
    let outcomes: Vec<_> = stream::iter(slice).map(|release| release_status(pack.as_ref(), &pack_data, release, fresh)).buffered(8).collect().await;
    let mut result = Vec::with_capacity(outcomes.len());
    let mut updates = Vec::new();
    let mut wake_announcer = false;
    for (status, maybe_updates) in outcomes {
        let awaits_action = (has_webhook && status.announce && status.announced_at.is_none())
            || status.update_checker.as_ref().is_some_and(|e| e.added_at.is_none() && e.error.is_none());
        let cf_ready = status.curseforge.as_ref().is_none_or(|c| {
            c.state == Some(curseforge::FileState::Approved) && (c.server_page.is_none() || c.server_state == Some(curseforge::FileState::Approved))
        });
        if awaits_action && (fresh || (status.server_pack_missing.is_none() && status.modrinth_missing.is_none() && cf_ready)) {
            wake_announcer = true;
        }
        result.push(status);
        if let Some(update) = maybe_updates {
            if update.adopted_server_id.is_some() {
                wake_announcer = true;
            }
            updates.push(update);
        }
    }
    if !updates.is_empty() {
        let mut current = publish::load_releases(&releases_path);
        for update in updates {
            if let Some(release) = current.iter_mut().find(|r| r.version == update.version) {
                if let Some(id) = update.adopted_server_id {
                    publish::adopt_server_pack(release, id);
                }
                if let Some(cf) = release.curseforge.as_mut() {
                    cf.client_approved |= update.client_approved;
                    cf.server_approved |= update.server_approved;
                }
            }
        }
        publish::save_releases(&releases_path, &current).map_err(err)?;
    }
    if wake_announcer {
        crate::announcer::check_soon();
    }
    Ok(ReleasesPage { releases: result, total })
}

#[tauri::command]
pub fn output_dir(state: State<'_, AppState>) -> String {
    state.pack_data().join("builds").to_string_lossy().into_owned()
}
