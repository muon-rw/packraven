use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::credentials::{self, Credential};
use crate::http::{CLIENT, USER_AGENT};
use crate::jobs::Log;
use crate::pack::ModLoader;

const CORE_API: &str = "https://api.curseforge.com/v1";
const WEB_API: &str = "https://www.curseforge.com/api/v1";
const UPLOAD_API: &str = "https://minecraft.curseforge.com/api";
const MINECRAFT_GAME_ID: u64 = 432;

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CfMod {
    pub id: u64,
    pub name: String,
    pub slug: String,
    #[serde(default)]
    pub links: CfLinks,
    #[serde(default)]
    pub logo: Option<CfLogo>,
    #[serde(default)]
    pub authors: Vec<CfAuthor>,
    #[serde(default)]
    pub class_id: Option<u64>,
    #[serde(default)]
    pub latest_files_indexes: Vec<CfFileIndex>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub download_count: u64,
    #[serde(default)]
    pub categories: Vec<CfCategory>,
    #[serde(default)]
    pub date_modified: String,
    #[serde(default)]
    pub license_type: Option<String>,
    #[serde(default)]
    pub screenshots: Vec<CfScreenshot>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CfScreenshot {
    pub id: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub thumbnail_url: String,
    #[serde(default)]
    pub url: String,
}

impl CfScreenshot {
    pub fn thumbnail(&self) -> Option<&str> {
        [self.thumbnail_url.as_str(), self.url.as_str()].into_iter().find(|u| !u.is_empty())
    }

    pub fn full(&self) -> Option<&str> {
        [self.url.as_str(), self.thumbnail_url.as_str()].into_iter().find(|u| !u.is_empty())
    }
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CfCategory {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub parent_category_id: Option<u64>,
}

pub struct SearchQuery<'a> {
    pub text: &'a str,
    pub class_id: u64,
    pub category_id: Option<u64>,
    pub minecraft: &'a str,
    pub loader_type: Option<u32>,
    pub sort_field: u32,
    pub index: u32,
    pub page_size: u32,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CfFileIndex {
    pub game_version: String,
    pub file_id: u64,
    pub filename: String,
    pub release_type: u8,
    pub mod_loader: Option<u32>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CfAuthor {
    pub name: String,
    pub url: String,
    pub avatar_url: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CfLogo {
    pub thumbnail_url: String,
    #[serde(default)]
    pub url: String,
}

impl CfLogo {
    // CurseForge generates no thumbnail for an animated WebP logo and leaves thumbnailUrl empty.
    pub fn url(&self) -> Option<String> {
        [&self.thumbnail_url, &self.url].into_iter().find(|u| !u.is_empty()).cloned()
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct CfLinks {
    pub website_url: Option<String>,
    #[serde(default)]
    pub wiki_url: Option<String>,
    #[serde(default)]
    pub issues_url: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CfFile {
    pub id: u64,
    pub mod_id: u64,
    pub display_name: String,
    pub file_name: String,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub file_status: u32,
    #[serde(default)]
    pub is_server_pack: Option<bool>,
    #[serde(default)]
    pub server_pack_file_id: Option<u64>,
    #[serde(default)]
    pub release_type: u8,
    #[serde(default)]
    pub file_date: String,
    #[serde(default)]
    pub file_length: u64,
    #[serde(default)]
    pub download_url: Option<String>,
    #[serde(default)]
    pub hashes: Vec<CfHash>,
    #[serde(default)]
    pub dependencies: Vec<CfDependency>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct CfHash {
    pub value: String,
    pub algo: u32,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CfDependency {
    pub mod_id: u64,
    pub relation_type: u32,
}

const SHA1_ALGO: u32 = 1;
const REQUIRED_DEPENDENCY: u32 = 3;

impl CfFile {
    pub fn sha1(&self) -> Option<&str> {
        self.hashes.iter().find(|h| h.algo == SHA1_ALGO).map(|h| h.value.as_str())
    }

    pub fn required_projects(&self) -> impl Iterator<Item = u64> + '_ {
        self.dependencies.iter().filter(|d| d.relation_type == REQUIRED_DEPENDENCY).map(|d| d.mod_id)
    }
}

// CurseForge's ModLoaderType enum.
pub fn loader_type(loader: &ModLoader) -> u32 {
    match loader {
        ModLoader::Forge(_) => 1,
        ModLoader::Fabric(_) => 4,
        ModLoader::NeoForge(_) => 6,
    }
}

pub const NO_CORE_KEY: &str = "this packraven build has no CurseForge API key; build it with PACKRAVEN_CF_API_KEY set";
const NO_UPLOAD_TOKEN: &str = "no CurseForge upload token is set; add one in App settings";

// We mask the key in build.rs (embed_curseforge_key).
static CORE_KEY: LazyLock<Option<String>> = LazyLock::new(|| {
    let masked = hex::decode(option_env!("PACKRAVEN_CF_KEY_MASKED")?).ok()?;
    let mask = hex::decode(option_env!("PACKRAVEN_CF_KEY_MASK")?).ok()?;
    String::from_utf8(masked.iter().zip(&mask).map(|(k, m)| k ^ m).collect()).ok()
});

pub fn core_key() -> Option<&'static str> {
    CORE_KEY.as_deref()
}

pub fn upload_token() -> Option<String> {
    credentials::get(Credential::Upload)
}

async fn core_post(path: &str, body: Value) -> Result<Value> {
    let key = core_key().context(NO_CORE_KEY)?;
    let response = CLIENT.post(format!("{CORE_API}{path}")).header("x-api-key", key).json(&body).send().await?;
    Ok(response.error_for_status()?.json::<Value>().await?["data"].take())
}

async fn core_get(path: &str) -> Result<Value> {
    let key = core_key().context(NO_CORE_KEY)?;
    let response = CLIENT.get(format!("{CORE_API}{path}")).header("x-api-key", key).send().await?;
    Ok(response.error_for_status()?.json::<Value>().await?["data"].take())
}

/// Finds a project by its slug, which is unique only within one class, like mods or resource packs.
pub async fn mods_with_slug(slug: &str) -> Result<Vec<CfMod>> {
    let data = core_get(&format!("/mods/search?gameId={MINECRAFT_GAME_ID}&slug={}", slug_characters(slug))).await?;
    Ok(serde_json::from_value(data)?)
}

// Slugs are lowercase letters, digits and hyphens, so anything else can't match one.
fn slug_characters(slug: &str) -> String {
    slug.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect()
}

pub async fn mods(ids: &[u64]) -> Result<HashMap<u64, CfMod>> {
    let mut result = HashMap::new();
    for chunk in ids.chunks(500) {
        let data = core_post("/mods", json!({ "modIds": chunk, "filterPcOnly": true })).await?;
        for m in serde_json::from_value::<Vec<CfMod>>(data)? {
            result.insert(m.id, m);
        }
    }
    Ok(result)
}

pub async fn files(ids: &[u64]) -> Result<HashMap<u64, CfFile>> {
    let mut result = HashMap::new();
    for chunk in ids.chunks(500) {
        let data = core_post("/mods/files", json!({ "fileIds": chunk })).await?;
        for f in serde_json::from_value::<Vec<CfFile>>(data)? {
            result.insert(f.id, f);
        }
    }
    Ok(result)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FingerprintFile {
    pub id: u64,
    pub file_name: String,
    pub file_fingerprint: u32,
    pub download_url: Option<String>,
}

#[derive(Deserialize)]
pub struct FingerprintMatch {
    pub id: u64,
    pub file: FingerprintFile,
}

pub async fn fingerprint_matches(fingerprints: &[u32]) -> Result<Vec<FingerprintMatch>> {
    let mut data = core_post(&format!("/fingerprints/{MINECRAFT_GAME_ID}"), json!({ "fingerprints": fingerprints })).await?;
    Ok(serde_json::from_value(data["exactMatches"].take())?)
}

// CloudFront caches api.curseforge.com responses per User-Agent and ignores query strings and
// Cache-Control, so the status packraven saw right after an upload kept coming back for many minutes.
// We change the User-Agent every 30 seconds for background checks, and use a unique User-Agent when
// you ask to refresh so a manual refresh never gets a cached response from a recent poll.
const FILE_STATUS_FRESHNESS_SECS: i64 = 30;
const APPROVED_STATUS: u32 = 4;
static REFRESH_COUNTER: AtomicU64 = AtomicU64::new(0);
// CurseForge's Core API origin nodes hold independent caches, so once a file is approved a later
// poll can still hit a stale node returning Processing or ScanningForMalware.
static APPROVED_FILES: LazyLock<Mutex<HashSet<(u64, u64)>>> = LazyLock::new(Mutex::default);

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WebFile {
    pub id: u64,
    pub status: u32,
    #[serde(default)]
    pub date_created: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub has_server_pack: bool,
    #[serde(default)]
    pub additional_server_pack_files_count: u32,
}

async fn file_lookup(project_id: u64, file_id: u64, fresh: bool) -> Result<Option<CfFile>> {
    let key = core_key().context(NO_CORE_KEY)?;
    let user_agent = if fresh {
        format!("{USER_AGENT} (refresh {} {})", chrono::Utc::now().timestamp(), REFRESH_COUNTER.fetch_add(1, Ordering::Relaxed))
    } else {
        format!("{USER_AGENT} (status {})", chrono::Utc::now().timestamp() / FILE_STATUS_FRESHNESS_SECS)
    };
    let request = CLIENT.get(format!("{CORE_API}/mods/{project_id}/files/{file_id}")).header("x-api-key", key).header(reqwest::header::USER_AGENT, user_agent);
    let response = async { anyhow::Ok(request.send().await?.error_for_status()?.json::<Value>().await?["data"].take()) };
    match response.await {
        Ok(data) => Ok(Some(serde_json::from_value(data)?)),
        Err(error) if error.downcast_ref::<reqwest::Error>().and_then(|e| e.status()).is_some_and(|s| s.as_u16() == 404) => Ok(None),
        Err(error) => Err(error),
    }
}

pub async fn file_fresh(project_id: u64, file_id: u64) -> Result<Option<CfFile>> {
    file_lookup(project_id, file_id, true).await
}

async fn web_file(project_id: u64, file_id: u64) -> Result<Option<WebFile>> {
    let response = CLIENT.get(format!("{WEB_API}/mods/{project_id}/files/{file_id}")).send().await?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let mut body: Value = response.error_for_status()?.json().await?;
    let data = body["data"].take();
    if data.is_null() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_value(data)?))
}

async fn web_additional_files(project_id: u64, parent_file_id: u64) -> Result<Vec<WebFile>> {
    let mut body: Value = CLIENT.get(format!("{WEB_API}/mods/{project_id}/files/{parent_file_id}/additional-files")).send().await?.error_for_status()?.json().await?;
    let data = body["data"].take();
    if data.is_null() {
        return Ok(Vec::new());
    }
    Ok(serde_json::from_value(data)?)
}

fn is_pre_approval(status: u32) -> bool {
    matches!(file_state(status), FileState::Processing | FileState::InReview | FileState::Other)
}

fn should_check_web(core: &Result<Option<CfFile>>, already_approved: bool) -> bool {
    match core {
        // Once we already know the file was approved, a pre-approval stage from Core API is just a
        // stale origin node, so we clamp it without making an extra request to www.curseforge.com.
        Ok(Some(file)) => !already_approved && is_pre_approval(file.file_status),
        Ok(None) | Err(_) => true,
    }
}

fn merge_web_file(project_id: u64, core: Result<Option<CfFile>>, web: Option<WebFile>) -> Result<Option<CfFile>> {
    let Some(web) = web else { return core };
    match core {
        Ok(Some(mut file)) => {
            let web_state = file_state(web.status);
            if web_state == FileState::Approved || (is_pre_approval(file.file_status) && !matches!(web_state, FileState::Processing | FileState::Other)) {
                file.file_status = web.status;
                if file.file_date.is_empty() && !web.date_created.is_empty() {
                    file.file_date = web.date_created;
                }
            }
            Ok(Some(file))
        }
        Ok(None) | Err(_) => Ok(Some(CfFile {
            id: web.id,
            mod_id: project_id,
            display_name: web.display_name,
            file_name: web.file_name,
            game_versions: Vec::new(),
            file_status: web.status,
            is_server_pack: None,
            server_pack_file_id: None,
            release_type: 0,
            file_date: web.date_created,
            file_length: 0,
            download_url: None,
            hashes: Vec::new(),
            dependencies: Vec::new(),
        })),
    }
}

fn clamp_approved(result: Result<Option<CfFile>>, already_approved: bool) -> Result<Option<CfFile>> {
    match result {
        Ok(Some(mut file)) if already_approved && is_pre_approval(file.file_status) => {
            file.file_status = APPROVED_STATUS;
            Ok(Some(file))
        }
        other => other,
    }
}

pub fn is_known_approved(project_id: u64, file_id: u64) -> bool {
    APPROVED_FILES.lock().unwrap_or_else(|e| e.into_inner()).contains(&(project_id, file_id))
}

fn update_approved_cache(project_id: u64, file_id: u64, result: &Result<Option<CfFile>>) {
    let mut cache = APPROVED_FILES.lock().unwrap_or_else(|e| e.into_inner());
    match result {
        Ok(Some(file)) => match file_state(file.file_status) {
            FileState::Approved => {
                cache.insert((project_id, file_id));
            }
            FileState::Deleted | FileState::Rejected | FileState::MalwareDetected | FileState::Retired => {
                cache.remove(&(project_id, file_id));
            }
            _ => {}
        },
        Ok(None) => {
            cache.remove(&(project_id, file_id));
        }
        Err(_) => {}
    }
}

/// Checks a release file's status on CurseForge. Cross-checks CurseForge's public web endpoint
/// when Core API returns a stale pre-approval stage or 404, and prevents a file already confirmed
/// as approved from regressing to a pre-approval pipeline stage on a lagging Core API origin node.
pub async fn release_file(project_id: u64, file_id: u64, fresh: bool, previously_approved: bool) -> Result<Option<CfFile>> {
    let already_approved = previously_approved || is_known_approved(project_id, file_id);
    let core = file_lookup(project_id, file_id, fresh).await;
    let merged = if should_check_web(&core, already_approved) {
        let web = web_file(project_id, file_id).await.ok().flatten();
        merge_web_file(project_id, core, web)
    } else {
        core
    };
    let result = clamp_approved(merged, already_approved);
    update_approved_cache(project_id, file_id, &result);
    result
}

/// Finds an already-approved client pack's lone server pack via CurseForge's public web endpoint
/// when Core API hasn't populated `serverPackFileId` yet.
pub async fn web_server_pack_id(project_id: u64, client_file_id: u64) -> Option<u64> {
    let client = web_file(project_id, client_file_id).await.ok().flatten()?;
    if !client.has_server_pack || client.additional_server_pack_files_count != 1 {
        return None;
    }
    let children = web_additional_files(project_id, client_file_id).await.ok()?;
    match children.as_slice() {
        [only] => Some(only.id),
        _ => None,
    }
}

pub async fn project_files(project_id: u64, minecraft: &str, loader_type: Option<u32>) -> Result<Vec<CfFile>> {
    let loader = loader_type.map(|l| format!("&modLoaderType={l}")).unwrap_or_default();
    let data = core_get(&format!("/mods/{project_id}/files?gameVersion={minecraft}{loader}&pageSize=50")).await?;
    Ok(serde_json::from_value(data)?)
}

// CurseForge rejects a search whose index plus page size passes 10,000.
pub const MAX_SEARCH_RESULTS: u32 = 10_000;

pub async fn search(query: &SearchQuery<'_>) -> Result<(Vec<CfMod>, u32)> {
    let key = core_key().context(NO_CORE_KEY)?;
    let mut params: Vec<(&str, String)> = vec![
        ("gameId", MINECRAFT_GAME_ID.to_string()),
        ("classId", query.class_id.to_string()),
        ("gameVersion", query.minecraft.to_string()),
        ("sortField", query.sort_field.to_string()),
        ("sortOrder", "desc".into()),
        ("index", query.index.to_string()),
        ("pageSize", query.page_size.to_string()),
    ];
    if !query.text.trim().is_empty() {
        params.push(("searchFilter", query.text.trim().to_string()));
    }
    if let Some(category) = query.category_id {
        params.push(("categoryId", category.to_string()));
    }
    if let Some(loader) = query.loader_type {
        params.push(("modLoaderType", loader.to_string()));
    }
    let response = CLIENT.get(format!("{CORE_API}/mods/search")).query(&params).header("x-api-key", key).send().await?;
    let mut body = response.error_for_status()?.json::<Value>().await?;
    let total = body["pagination"]["totalCount"].as_u64().unwrap_or_default().min(u64::from(MAX_SEARCH_RESULTS)) as u32;
    Ok((serde_json::from_value(body["data"].take())?, total))
}

pub async fn categories(class_id: u64) -> Result<Vec<CfCategory>> {
    let data = core_get(&format!("/categories?gameId={MINECRAFT_GAME_ID}&classId={class_id}")).await?;
    let mut categories: Vec<CfCategory> = serde_json::from_value(data)?;
    categories.retain(|c| c.parent_category_id == Some(class_id));
    categories.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(categories)
}

pub async fn description(project_id: u64) -> Result<String> {
    Ok(core_get(&format!("/mods/{project_id}/description")).await?.as_str().unwrap_or_default().to_string())
}

pub async fn changelog(project_id: u64, file_id: u64) -> Result<String> {
    Ok(core_get(&format!("/mods/{project_id}/files/{file_id}/changelog")).await?.as_str().unwrap_or_default().to_string())
}

pub fn file_status_name(status: u32) -> &'static str {
    match status {
        2 => "Changes required",
        3 | 9 | 11 => "Under review",
        4 => "Approved",
        5 => "Rejected",
        6 => "Malware detected",
        7 => "Deleted",
        8 => "Archived",
        10 => "Released",
        12 => "Deprecated",
        14 | 21 => "Approved, not released",
        15 => "Failed publishing",
        18 => "Under manual review",
        19 => "Scanning for malware",
        // CurseForge's other pipeline stages (baking, cooking and so on) leave you nothing to do.
        1 | 13 | 16 | 17 | 20 | 22 | 23 => "Processing",
        _ => "Unknown",
    }
}

#[derive(Deserialize)]
struct GameVersion {
    id: u64,
    #[serde(rename = "gameVersionTypeID")]
    type_id: u64,
    name: String,
}

#[derive(Deserialize)]
struct GameVersionType {
    id: u64,
    slug: String,
}

pub async fn game_version_ids(minecraft: &str, loader: &str) -> Result<Vec<u64>> {
    let token = upload_token().context(NO_UPLOAD_TOKEN)?;
    let types: Vec<GameVersionType> = CLIENT
        .get(format!("{UPLOAD_API}/game/version-types"))
        .header("X-Api-Token", &token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let versions: Vec<GameVersion> = CLIENT
        .get(format!("{UPLOAD_API}/game/versions"))
        .header("X-Api-Token", &token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let minor: String = minecraft.split('.').take(2).collect::<Vec<_>>().join("-");
    let minecraft_type = types.iter().find(|t| t.slug == format!("minecraft-{minor}")).with_context(|| format!("no CurseForge version type for {minecraft}"))?;
    let modloader_type = types.iter().find(|t| t.slug == "modloader").context("no CurseForge modloader version type")?;
    let find = |type_id: u64, name: &str| versions.iter().find(|v| v.type_id == type_id && v.name.eq_ignore_ascii_case(name)).map(|v| v.id);
    let minecraft_id = find(minecraft_type.id, minecraft).with_context(|| format!("CurseForge has no game version {minecraft}"))?;
    let loader_id = find(modloader_type.id, loader).with_context(|| format!("CurseForge has no loader {loader}"))?;
    Ok(vec![minecraft_id, loader_id])
}

pub async fn upload(project_id: u64, path: &Path, file_name: String, metadata: Value, log: &Log) -> Result<u64> {
    let token = upload_token().context(NO_UPLOAD_TOKEN)?;
    let size = std::fs::metadata(path)?.len();
    let request = CLIENT.post(format!("{UPLOAD_API}/projects/{project_id}/upload-file")).header("X-Api-Token", token);
    let form = reqwest::multipart::Form::new().text("metadata", metadata.to_string());
    let file = crate::http::UploadFile { field: "file", path, file_name, mime: "application/zip" };
    let response = crate::http::send_upload(request, form, file, "CurseForge", log).await?;
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    if status == reqwest::StatusCode::PAYLOAD_TOO_LARGE {
        return Err(UploadTooLarge(size).into());
    }
    if !status.is_success() {
        match &body {
            Value::Null => bail!("CurseForge rejected the upload ({status})"),
            body => bail!("CurseForge rejected the upload ({status}): {}", body["errorMessage"].as_str().map_or_else(|| body.to_string(), String::from)),
        }
    }
    body["id"].as_u64().with_context(|| format!("CurseForge upload returned no file id: {body}"))
}

// CurseForge's support articles still say 2 GB, but the upload API sent back a 413 for a 1.29 GB server pack,
// and a CurseForge moderator says the limit is now 1 GB. We assume the binary gigabyte, so we never refuse a
// file CurseForge would take; one between 1 GB and 1 GiB still gets the 413.
pub const UPLOAD_LIMIT: u64 = 1 << 30;

// CurseForge's authors console uploads files in 5 MB chunks and checks their size itself: 1 GB for most projects, and
// 5000 MB for games and classes on CurseForge's large-file list, which includes Minecraft modpacks.
pub const WEBSITE_UPLOAD_LIMIT: u64 = 5000 * 1024 * 1024;

/// Fails when a file is too large for the upload API, so a publish can stop before any upload makes it public.
pub fn check_upload_size(path: &Path, what: &str) -> Result<()> {
    check_size(path, what, UPLOAD_LIMIT, "CurseForge accepts files up to about 1 GB through its upload API")
}

/// Fails when a modpack file is too large even for CurseForge's website.
pub fn check_website_upload_size(path: &Path, what: &str) -> Result<()> {
    check_size(path, what, WEBSITE_UPLOAD_LIMIT, "CurseForge accepts modpack files up to about 5 GB on its website")
}

fn check_size(path: &Path, what: &str, limit: u64, takes: &str) -> Result<()> {
    let size = std::fs::metadata(path)?.len();
    if size > limit {
        bail!("The {what} is {}, and {takes}, so packraven stopped before uploading anything. Check what's in {}, then publish again.", gigabytes(size), path.display());
    }
    Ok(())
}

pub fn gigabytes(size: u64) -> String {
    format!("{:.2} GB", size as f64 / 1e9)
}

/// A 413 from the upload API, so callers can tell a file that will never go through from a failure worth retrying.
#[derive(Debug)]
pub struct UploadTooLarge(pub u64);

impl std::fmt::Display for UploadTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CurseForge turned down the {} file as more than packraven can upload", gigabytes(self.0))
    }
}

impl std::error::Error for UploadTooLarge {}

/// Returns the authors console page for uploading an additional file, like a server pack, to an existing file.
/// What a CurseForge file's status means for you.
#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum FileState {
    Processing,
    InReview,
    /// Held for a moderator, which can take weeks.
    ManualReview,
    ChangesRequired,
    Rejected,
    MalwareDetected,
    /// CurseForge's own publishing failed, so uploading it again is the fix.
    FailedPublishing,
    Deleted,
    /// Archived or deprecated, which you chose.
    Retired,
    /// Approved, but marked for you to release by hand.
    AwaitingRelease,
    Approved,
    Other,
}

impl FileState {
    /// Returns whether the file waits on you rather than on CurseForge.
    pub fn needs_you(self) -> bool {
        matches!(self, Self::ManualReview | Self::ChangesRequired | Self::Rejected | Self::MalwareDetected | Self::FailedPublishing | Self::Deleted)
    }
}

pub fn file_state(status: u32) -> FileState {
    match status {
        1 | 13 | 16 | 17 | 19 | 20 | 22 | 23 => FileState::Processing,
        3 | 9 | 11 => FileState::InReview,
        18 => FileState::ManualReview,
        2 => FileState::ChangesRequired,
        5 => FileState::Rejected,
        6 => FileState::MalwareDetected,
        15 => FileState::FailedPublishing,
        7 => FileState::Deleted,
        8 | 12 => FileState::Retired,
        14 | 21 => FileState::AwaitingRelease,
        4 | 10 => FileState::Approved,
        _ => FileState::Other,
    }
}

/// Returns the file's page in CurseForge's author dashboard, where you can delete it.
pub fn files_page(project_id: u64) -> String {
    format!("https://authors.curseforge.com/#/projects/{project_id}/files")
}

pub fn file_page(project_id: u64, file_id: u64) -> String {
    format!("https://authors.curseforge.com/#/projects/{project_id}/files/{file_id}")
}

pub fn additional_file_page(project_id: u64, parent_file_id: u64) -> String {
    format!("https://authors.curseforge.com/#/projects/{project_id}/files/{parent_file_id}/create-additional-file")
}

/// Extracts a CurseForge file ID from a CDN download link, a CurseForge file page URL, or a bare file ID.
pub fn parse_file_id(input: &str) -> Result<u64> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        bail!("Paste the server pack's download link or file ID from CurseForge.");
    }
    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        let id: u64 = trimmed.parse().context("That file ID is too large.")?;
        if id > 0 {
            return Ok(id);
        }
    }
    if let Ok(url) = reqwest::Url::parse(trimmed) {
        let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
        let path: Vec<&str> = url.path_segments().map(|s| s.filter(|p| !p.is_empty()).collect()).unwrap_or_default();
        if host == "forgecdn.net" || host.ends_with(".forgecdn.net") {
            if let [files, hi, lo, ..] = path.as_slice() {
                if *files == "files" && !hi.is_empty() && !lo.is_empty() && lo.len() <= 3 && hi.bytes().all(|b| b.is_ascii_digit()) && lo.bytes().all(|b| b.is_ascii_digit()) {
                    if let (Ok(hi), Ok(lo)) = (hi.parse::<u64>(), lo.parse::<u64>()) {
                        if lo < 1000 {
                            if let Some(id) = hi.checked_mul(1000).and_then(|n| n.checked_add(lo)).filter(|&id| id > 0) {
                                return Ok(id);
                            }
                        }
                    }
                }
            }
        }
        if host == "curseforge.com" || host.ends_with(".curseforge.com") {
            let find_after_files = |segments: &[&str]| {
                segments.windows(2).find_map(|pair| {
                    (pair[0] == "files" && !pair[1].is_empty() && pair[1].bytes().all(|b| b.is_ascii_digit()))
                        .then(|| pair[1].parse::<u64>().ok().filter(|&id| id > 0))
                        .flatten()
                })
            };
            if let Some(id) = find_after_files(&path) {
                return Ok(id);
            }
            if let Some(fragment) = url.fragment() {
                let fragment_path = fragment.split('?').next().unwrap_or(fragment);
                let segments: Vec<&str> = fragment_path.split('/').filter(|p| !p.is_empty()).collect();
                if let Some(id) = find_after_files(&segments) {
                    return Ok(id);
                }
            }
        }
    }
    bail!("That doesn't look like a CurseForge download link or file ID.")
}

#[cfg(test)]
mod tests {
    use super::{check_upload_size, parse_file_id, CfLogo, UPLOAD_LIMIT};

    #[test]
    fn falls_back_to_original_logo_when_curseforge_made_no_thumbnail() {
        let webp: CfLogo = serde_json::from_value(serde_json::json!({
            "thumbnailUrl": "",
            "url": "https://media.forgecdn.net/avatars/2175/222/639294287596107499.webp",
        }))
        .unwrap();
        assert_eq!(webp.url().as_deref(), Some("https://media.forgecdn.net/avatars/2175/222/639294287596107499.webp"));
        let png = CfLogo { thumbnail_url: "https://thumb".into(), url: "https://full".into() };
        assert_eq!(png.url().as_deref(), Some("https://thumb"));
    }

    #[test]
    fn every_documented_file_status_has_a_name_and_a_meaning() {
        use super::{file_state, file_status_name, FileState};
        for status in 1..=23 {
            assert_ne!(file_status_name(status), "Unknown", "status {status}");
            assert!(file_state(status) != FileState::Other, "status {status}");
        }
        assert_eq!(file_state(18), FileState::ManualReview);
        assert_eq!(file_status_name(16), "Processing");
    }

    #[test]
    fn stops_only_files_over_the_upload_limit() {
        let path = std::env::temp_dir().join(format!("packraven-upload-size-{}.zip", std::process::id()));
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(UPLOAD_LIMIT).unwrap();
        assert!(check_upload_size(&path, "server pack").is_ok());
        file.set_len(UPLOAD_LIMIT + 1).unwrap();
        let error = check_upload_size(&path, "server pack").unwrap_err().to_string();
        drop(file);
        std::fs::remove_file(&path).unwrap();
        assert!(error.starts_with("The server pack is 1.07 GB"), "{error}");
    }

    #[test]
    fn parses_file_ids_from_download_links_file_pages_and_raw_ids() {
        assert_eq!(parse_file_id("https://edge.forgecdn.net/files/9660/156/Ravens-High-Fantasy-0.3.0-server.zip").unwrap(), 9_660_156);
        assert_eq!(parse_file_id("https://mediafilez.forgecdn.net/files/9660/56/pack.zip").unwrap(), 9_660_056);
        assert_eq!(parse_file_id("https://edge.forgecdn.net/files/9660/056/pack.zip").unwrap(), 9_660_056);
        assert_eq!(parse_file_id("https://edge.forgecdn.net/files/0/5/pack.zip").unwrap(), 5);
        assert_eq!(parse_file_id("https://www.curseforge.com/minecraft/modpacks/ravens-high-fantasy/files/9660156").unwrap(), 9_660_156);
        assert_eq!(parse_file_id("https://authors.curseforge.com/#/projects/1764125/files/9660156").unwrap(), 9_660_156);
        assert_eq!(parse_file_id("  9660156 \n").unwrap(), 9_660_156);

        for invalid in [
            "",
            "   ",
            "0",
            "not a link",
            "https://edge.forgecdn.net/files/9660/1000/pack.zip",
            "https://edge.forgecdn.net/files/0/0/pack.zip",
            "https://example.com/files/9660/156/pack.zip",
            "https://www.curseforge.com/projects/1764125",
            "https://authors.curseforge.com/#/projects/1764125/files",
        ] {
            assert!(parse_file_id(invalid).is_err(), "should reject {invalid:?}");
        }
    }

    #[test]
    fn web_fallback_and_monotonic_approval_ignore_stale_pipeline_nodes() {
        use super::{clamp_approved, merge_web_file, should_check_web, CfFile, WebFile};
        let cf = |status: u32| CfFile {
            id: 2,
            mod_id: 1,
            display_name: "Server".into(),
            file_name: "server.zip".into(),
            game_versions: vec![],
            file_status: status,
            is_server_pack: Some(true),
            server_pack_file_id: None,
            release_type: 1,
            file_date: "2026-12-16T09:40:09Z".into(),
            file_length: 0,
            download_url: None,
            hashes: vec![],
            dependencies: vec![],
        };
        let web = |status: u32| WebFile {
            id: 2,
            status,
            date_created: "2026-12-16T09:40:09Z".into(),
            display_name: "Server".into(),
            file_name: "server.zip".into(),
            has_server_pack: false,
            additional_server_pack_files_count: 0,
        };

        assert!(!should_check_web(&Ok(Some(cf(4))), false));
        assert!(!should_check_web(&Ok(Some(cf(18))), false));
        assert!(should_check_web(&Ok(Some(cf(1))), false));
        assert!(should_check_web(&Ok(Some(cf(19))), false));
        assert!(should_check_web(&Ok(Some(cf(3))), false));
        assert!(should_check_web(&Ok(None), false));
        assert!(should_check_web(&Err(anyhow::anyhow!("timeout")), false));
        // Once approved, stale pre-approval stages don't trigger another web request, but 404 still checks.
        assert!(!should_check_web(&Ok(Some(cf(19))), true));
        assert!(should_check_web(&Ok(None), true));

        let upgraded = merge_web_file(1, Ok(Some(cf(3))), Some(web(4))).unwrap().unwrap();
        assert_eq!(upgraded.file_status, 4);
        assert_eq!(upgraded.is_server_pack, Some(true));

        let from_missing = merge_web_file(1, Ok(None), Some(web(4))).unwrap().unwrap();
        assert_eq!((from_missing.id, from_missing.file_status, from_missing.is_server_pack), (2, 4, None));

        let unchanged = merge_web_file(1, Ok(Some(cf(3))), None).unwrap().unwrap();
        assert_eq!(unchanged.file_status, 3);

        // Monotonic approval: stale ScanningForMalware (19) or Processing (1) clamps to Approved (4),
        // while real post-approval states like Deleted (7), Archived (8), or MalwareDetected (6) still show.
        assert_eq!(clamp_approved(Ok(Some(cf(19))), true).unwrap().unwrap().file_status, 4);
        assert_eq!(clamp_approved(Ok(Some(cf(1))), true).unwrap().unwrap().file_status, 4);
        assert_eq!(clamp_approved(Ok(Some(cf(3))), true).unwrap().unwrap().file_status, 4);
        assert_eq!(clamp_approved(Ok(Some(cf(7))), true).unwrap().unwrap().file_status, 7);
        assert_eq!(clamp_approved(Ok(Some(cf(8))), true).unwrap().unwrap().file_status, 8);
        assert_eq!(clamp_approved(Ok(Some(cf(6))), true).unwrap().unwrap().file_status, 6);
        assert!(clamp_approved(Ok(None), true).unwrap().is_none());
        assert_eq!(clamp_approved(Ok(Some(cf(19))), false).unwrap().unwrap().file_status, 19);
    }
}
