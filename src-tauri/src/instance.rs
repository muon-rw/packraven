use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Deserializer};

use crate::modsync;
use crate::pack::{CurseforgeFile, Loader};

const CURSEFORGE_INSTANCE: &str = "minecraftinstance.json";

#[derive(Clone)]
pub struct Instance {
    pub name: Option<String>,
    pub minecraft: Option<String>,
    pub loader: Option<Loader>,
    /// The launcher's name for the loader's version profile, which launching reads.
    pub version_id: Option<String>,
    pub thumbnail_url: Option<String>,
    pub addon_count: usize,
    /// Names of the files the launcher installed, including their disabled forms.
    pub installed_names: HashSet<String>,
    pub sources_by_sha1: HashMap<String, CurseforgeFile>,
}

// The launcher rewrites these as you add and remove content, so a change to one can change the mod list.
pub fn is_metadata_file(relative: &str) -> bool {
    relative == CURSEFORGE_INSTANCE
}

fn null_as_default<'de, D, T>(deserializer: D) -> std::result::Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

fn positive_id(id: Option<i64>) -> Option<u64> {
    id.and_then(|id| u64::try_from(id).ok()).filter(|&id| id > 0)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawInstance {
    name: Option<String>,
    game_version: Option<String>,
    base_mod_loader: Option<RawModLoader>,
    installed_modpack: Option<RawInstalledModpack>,
    #[serde(default, deserialize_with = "null_as_default")]
    installed_addons: Vec<RawAddon>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawInstalledModpack {
    thumbnail_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawModLoader {
    name: Option<String>,
    version_json: Option<String>,
}

#[derive(Deserialize)]
struct RawProfile {
    id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawAddon {
    #[serde(rename = "addonID")]
    addon_id: Option<i64>,
    file_name_on_disk: Option<String>,
    installed_file: Option<RawInstalledFile>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawInstalledFile {
    id: Option<i64>,
    file_name_on_disk: Option<String>,
    file_name: Option<String>,
    download_url: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    hashes: Vec<RawHash>,
}

#[derive(Deserialize)]
struct RawHash {
    #[serde(rename = "type")]
    kind: Option<i64>,
    value: Option<String>,
}

type FileStamp = (u64, Option<SystemTime>);

struct CachedInstance {
    stamp: FileStamp,
    instance: Arc<Instance>,
}

static INSTANCE_CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedInstance>>> = OnceLock::new();

fn file_stamp(path: &Path) -> std::io::Result<FileStamp> {
    let meta = std::fs::metadata(path)?;
    Ok((meta.len(), meta.modified().ok()))
}

impl Instance {
    pub fn read(dir: &Path) -> Result<Self> {
        Self::read_shared(dir).map(|instance| (*instance).clone())
    }

    pub fn read_shared(dir: &Path) -> Result<Arc<Self>> {
        let path = dir.join(CURSEFORGE_INSTANCE);
        let stamp = match file_stamp(&path) {
            Ok(stamp) => stamp,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                bail!("{} is not a CurseForge instance (no {CURSEFORGE_INSTANCE})", dir.display());
            }
            Err(error) => {
                return Err(error).with_context(|| format!("couldn't read {CURSEFORGE_INSTANCE} in {}", dir.display()));
            }
        };
        let cache = INSTANCE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Some(entry) = cache.lock().unwrap().get(&path)
            && entry.stamp == stamp
        {
            return Ok(Arc::clone(&entry.instance));
        }
        let text = std::fs::read_to_string(&path).with_context(|| format!("couldn't read {CURSEFORGE_INSTANCE} in {}", dir.display()))?;
        let raw: RawInstance = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .with_context(|| format!("couldn't parse {CURSEFORGE_INSTANCE} in {}", dir.display()))?;
        let mut addon_count = 0;
        let mut installed_names = HashSet::new();
        let mut sources_by_sha1 = HashMap::new();
        for addon in &raw.installed_addons {
            // CurseForge writes addonID -1 for jars in mods/ that it couldn't match to a project.
            let Some(project_id) = positive_id(addon.addon_id) else { continue };
            addon_count += 1;
            let file = addon.installed_file.as_ref();
            for name in [
                addon.file_name_on_disk.as_deref(),
                file.and_then(|f| f.file_name_on_disk.as_deref()),
                file.and_then(|f| f.file_name.as_deref()),
            ]
            .into_iter()
            .flatten()
            {
                installed_names.insert(name.to_string());
                installed_names.insert(format!("{name}.disabled"));
            }
            let Some(file) = file else { continue };
            let sha1 = file.hashes.iter().find(|h| h.kind == Some(1)).and_then(|h| h.value.as_deref());
            let (Some(sha1), Some(file_id)) = (sha1, positive_id(file.id)) else { continue };
            let url = match file.download_url.as_deref().filter(|u| !u.is_empty()) {
                Some(url) => url.to_string(),
                None => modsync::cdn_url(file_id, file.file_name.as_deref().unwrap_or_default()),
            };
            sources_by_sha1.insert(sha1.to_string(), CurseforgeFile { project_id, file_id, url });
        }
        let loader_name = raw.base_mod_loader.as_ref().and_then(|l| l.name.as_deref());
        // CurseForge names Fabric loaders fabric-<version>-<minecraft> but installs their profile as
        // fabric-loader-<version>-<minecraft>, so we take the id from the profile CurseForge installed.
        let profile_id = raw
            .base_mod_loader
            .as_ref()
            .and_then(|l| l.version_json.as_deref())
            .and_then(|json| serde_json::from_str::<RawProfile>(json).ok())
            .and_then(|profile| profile.id);
        let thumbnail_url = raw
            .installed_modpack
            .and_then(|modpack| modpack.thumbnail_url)
            .map(|u| u.trim().to_string())
            .filter(|u| u.starts_with("https://") || u.starts_with("http://"));
        let parsed = Arc::new(Self {
            name: raw.name,
            minecraft: raw.game_version,
            loader: loader_name.and_then(Loader::from_curseforge),
            version_id: profile_id.or(loader_name.map(String::from)),
            thumbnail_url,
            addon_count,
            installed_names,
            sources_by_sha1,
        });
        cache.lock().unwrap().insert(path, CachedInstance { stamp, instance: Arc::clone(&parsed) });
        Ok(parsed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("packraven-instance-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_installed_modpack_thumbnail_url() {
        let dir = temp_dir("thumbnail");
        let raw = serde_json::json!({
            "name": "Demo Pack",
            "gameVersion": "1.21.1",
            "installedModpack": {
                "thumbnailUrl": "https://media.forgecdn.net/avatars/thumbnails/1/2/256/256/pack.png"
            },
            "installedAddons": []
        });
        std::fs::write(dir.join(CURSEFORGE_INSTANCE), raw.to_string()).unwrap();
        let instance = Instance::read(&dir).unwrap();
        assert_eq!(instance.thumbnail_url.as_deref(), Some("https://media.forgecdn.net/avatars/thumbnails/1/2/256/256/pack.png"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn skips_unmatched_local_addons_and_null_lists() {
        let dir = temp_dir("unmatched");
        let raw = serde_json::json!({
            "name": "Custom Pack",
            "gameVersion": "1.21.1",
            "installedAddons": [
                {
                    "addonID": -1,
                    "fileNameOnDisk": "local-dev.jar",
                    "installedFile": {
                        "id": 0,
                        "fileName": "local-dev.jar",
                        "hashes": null
                    }
                },
                {
                    "addonID": 42,
                    "fileNameOnDisk": "mod.jar",
                    "installedFile": {
                        "id": 100,
                        "fileName": "mod.jar",
                        "downloadUrl": "https://example.invalid/mod.jar",
                        "hashes": [{ "type": 1, "value": "abc123" }]
                    }
                }
            ]
        });
        std::fs::write(dir.join(CURSEFORGE_INSTANCE), raw.to_string()).unwrap();
        let instance = Instance::read(&dir).unwrap();
        assert_eq!(instance.addon_count, 1);
        assert!(!instance.installed_names.contains("local-dev.jar"));
        assert!(instance.installed_names.contains("mod.jar"));
        assert_eq!(instance.sources_by_sha1.get("abc123").map(|f| (f.project_id, f.file_id)), Some((42, 100)));

        std::fs::write(dir.join(CURSEFORGE_INSTANCE), r#"{"name":"Null Addons","installedAddons":null}"#).unwrap();
        let null_addons = Instance::read(&dir).unwrap();
        assert_eq!(null_addons.addon_count, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reports_parse_error_separately_from_missing_file() {
        let dir = temp_dir("errors");
        let missing = Instance::read(&dir).err().unwrap().to_string();
        assert!(missing.contains("no minecraftinstance.json"), "unexpected error: {missing}");

        std::fs::write(dir.join(CURSEFORGE_INSTANCE), "{not json").unwrap();
        let invalid = format!("{:#}", Instance::read(&dir).err().unwrap());
        assert!(invalid.contains("couldn't parse minecraftinstance.json"), "unexpected error: {invalid}");
        assert!(!invalid.contains("no minecraftinstance.json"), "unexpected error: {invalid}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
