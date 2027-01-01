use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use serde::Deserialize;

use crate::setup::same_dir;

#[derive(Deserialize)]
struct ListedInstance {
    #[serde(rename = "installPath")]
    install_path: Option<PathBuf>,
}

type FileStamp = (u64, Option<SystemTime>);
type InstanceDirs = Option<Arc<Vec<PathBuf>>>;

static INSTANCE_DIRS_CACHE: OnceLock<Mutex<HashMap<PathBuf, (FileStamp, InstanceDirs)>>> = OnceLock::new();

pub fn instance_database() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("CurseForge").join("agent").join("GameInstances").join("MinecraftGameInstance.json")
}

// The database holds every instance's full mod list and the overview asks often, so we only parse it
// again after CurseForge has changed it.
fn instance_dirs(database: &Path) -> InstanceDirs {
    let meta = std::fs::metadata(database).ok()?;
    let stamp = (meta.len(), meta.modified().ok());
    let cache = INSTANCE_DIRS_CACHE.get_or_init(Mutex::default);
    if let Some((cached, dirs)) = cache.lock().unwrap().get(database)
        && *cached == stamp
    {
        return dirs.clone();
    }
    let text = std::fs::read_to_string(database).ok()?;
    let dirs = serde_json::from_str::<Vec<ListedInstance>>(text.trim_start_matches('\u{feff}'))
        .ok()
        .map(|instances| Arc::new(instances.into_iter().filter_map(|i| i.install_path).collect()));
    cache.lock().unwrap().insert(database.to_path_buf(), (stamp, dirs.clone()));
    dirs
}

/// Whether the CurseForge app lists instances but not this one. False when we can't read its list,
/// since the app may not be installed.
pub fn is_unlisted(dir: &Path, database: &Path) -> bool {
    let Some(listed) = instance_dirs(database) else { return false };
    let resolved = dir.canonicalize().ok();
    !listed.iter().any(|path| same_dir(path, dir) || (resolved.is_some() && path.canonicalize().ok() == resolved))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_packs_the_curseforge_app_does_not_list() {
        let dir = std::env::temp_dir().join(format!("packraven-curseforge-app-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (listed, moved) = (dir.join("Instances/Listed"), dir.join("minecraft/Instances/Moved"));
        std::fs::create_dir_all(&listed).unwrap();
        std::fs::create_dir_all(&moved).unwrap();
        let database = dir.join("MinecraftGameInstance.json");
        assert!(!is_unlisted(&moved, &database), "without the app there is nothing to warn about");

        let list = |paths: &[&Path]| {
            let instances: Vec<_> = paths.iter().map(|p| serde_json::json!({ "installPath": format!("{}/", p.display()), "installedAddons": [] })).collect();
            std::fs::write(&database, format!("\u{feff}{}", serde_json::json!(instances))).unwrap();
        };
        list(&[&listed]);
        assert!(!is_unlisted(&listed, &database));
        assert!(is_unlisted(&moved, &database));

        list(&[&listed, &moved]);
        assert!(!is_unlisted(&moved, &database), "the warning goes away once the app lists the pack");

        std::fs::write(&database, "[{").unwrap();
        assert!(!is_unlisted(&moved, &database), "an unreadable list isn't evidence");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
