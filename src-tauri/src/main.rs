use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use walkdir::{DirEntry, WalkDir};

const APP_VERSION: &str = "0.1.0";
const LARGE_FILE_THRESHOLD: u64 = 256 * 1024 * 1024;
const DOWNLOAD_SUGGESTION_THRESHOLD: u64 = 200 * 1024 * 1024;
const INACTIVE_DAYS_THRESHOLD: u64 = 90;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StartScanPayload {
    mode: String,
    path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TaskPayload {
    task_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CleanupPayload {
    paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AiAnalysisRequest {
    task_id: Option<String>,
    question: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ScanTaskStatus {
    task_id: String,
    status: String,
    progress: f64,
    current_path: String,
    message: String,
    started_at: u64,
    completed_at: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ScanResult {
    app_version: String,
    task_id: String,
    roots: Vec<String>,
    generated_at: u64,
    summary: ScanSummary,
    directory_stats: Vec<DirectoryStat>,
    large_files: Vec<LargeFileItem>,
    type_stats: Vec<TypeStat>,
    inactive_files: Vec<LargeFileItem>,
    duplicate_groups: Vec<DuplicateGroup>,
    cleanup_candidates: Vec<CleanupCandidate>,
    skipped_paths: Vec<SkippedPath>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ScanSummary {
    total_size: u64,
    total_files: u64,
    total_dirs: u64,
    reclaimable_size_estimate: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DirectoryStat {
    path: String,
    size: u64,
    file_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LargeFileItem {
    path: String,
    size: u64,
    extension: String,
    modified_at: Option<u64>,
    last_accessed_at: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TypeStat {
    extension: String,
    size: u64,
    file_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DuplicateGroup {
    key: String,
    total_size: u64,
    wasted_size: u64,
    files: Vec<LargeFileItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CleanupCandidate {
    id: String,
    category: String,
    title: String,
    risk_level: String,
    total_size: u64,
    path_count: usize,
    paths: Vec<String>,
    reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SkippedPath {
    path: String,
    reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CleanupPreview {
    total_size: u64,
    path_count: usize,
    sample_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CleanupActionResult {
    path: String,
    size: u64,
    status: String,
    error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CleanupHistoryEntry {
    timestamp: u64,
    total_size: u64,
    results: Vec<CleanupActionResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CleanupHistoryResponse {
    app_version: String,
    entries: Vec<CleanupHistoryEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AiProviderConfig {
    enabled: bool,
    provider: String,
    mode: String,
    can_delete: bool,
    summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AiAnalysisResponse {
    enabled: bool,
    provider: String,
    answer: String,
    insights: Vec<String>,
    safeguards: Vec<String>,
}

#[derive(Debug, Clone)]
struct FileRecord {
    path: PathBuf,
    size: u64,
    modified_at: Option<u64>,
    accessed_at: Option<u64>,
    extension: String,
}

#[derive(Default)]
struct TaskStore {
    statuses: Mutex<HashMap<String, ScanTaskStatus>>,
    results: Mutex<HashMap<String, ScanResult>>,
}

#[derive(Default)]
struct ScanAccumulator {
    total_size: u64,
    total_files: u64,
    total_dirs: u64,
    directory_sizes: HashMap<String, (u64, u64)>,
    type_stats: HashMap<String, (u64, u64)>,
    large_files: Vec<FileRecord>,
    inactive_files: Vec<FileRecord>,
    size_buckets: HashMap<u64, Vec<FileRecord>>,
    skipped_paths: Vec<SkippedPath>,
    reclaimable_estimate: u64,
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn make_task_id() -> String {
    format!("scan-{}", now_epoch())
}

fn should_skip_dir(path: &Path) -> Option<&'static str> {
    let path_str = path.to_string_lossy();
    let hard_skips = [
        "/System",
        "/private/var/vm",
        "/private/var/db",
        "/Library/Developer/CoreSimulator",
        "/Applications",
    ];
    if hard_skips.iter().any(|prefix| path_str == *prefix || path_str.starts_with(&format!("{prefix}/"))) {
        return Some("system_protected");
    }
    if path.extension().is_some_and(|ext| ext == "app") {
        return Some("app_bundle");
    }
    None
}

fn is_hidden_component(component: &Component<'_>) -> bool {
    component
        .as_os_str()
        .to_str()
        .is_some_and(|segment| segment.starts_with('.'))
}

fn should_descend(entry: &DirEntry) -> bool {
    let path = entry.path();
    if path.is_symlink() {
        return false;
    }
    if entry.depth() == 0 {
        return true;
    }
    if should_skip_dir(path).is_some() {
        return false;
    }
    if path
        .components()
        .any(|component| matches!(component, Component::Normal(_)) && is_hidden_component(&component))
        && !path.to_string_lossy().contains("/Users/")
    {
        return false;
    }
    true
}

fn extension_for(path: &Path) -> String {
    path.extension()
        .and_then(|value| value.to_str())
        .map(|value| value.to_ascii_lowercase())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "none".to_string())
}

fn maybe_epoch(value: Result<SystemTime, std::io::Error>) -> Option<u64> {
    value.ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
}

fn mark_status(store: &TaskStore, status: ScanTaskStatus) {
    let mut statuses = store.statuses.lock().expect("status store poisoned");
    statuses.insert(status.task_id.clone(), status);
}

fn read_status(store: &TaskStore, task_id: &str) -> Option<ScanTaskStatus> {
    let statuses = store.statuses.lock().expect("status store poisoned");
    statuses.get(task_id).cloned()
}

fn read_result(store: &TaskStore, task_id: &str) -> Option<ScanResult> {
    let results = store.results.lock().expect("result store poisoned");
    results.get(task_id).cloned()
}

fn remember_result(store: &TaskStore, result: ScanResult) {
    let mut results = store.results.lock().expect("result store poisoned");
    results.insert(result.task_id.clone(), result);
}

fn scan_roots(payload: &StartScanPayload) -> Result<Vec<PathBuf>, String> {
    if payload.mode == "full_disk" {
        return Ok(vec![PathBuf::from("/")]);
    }
    let Some(path) = payload.path.as_ref() else {
        return Err("custom scan requires a path".to_string());
    };
    let path = PathBuf::from(path);
    if !path.exists() {
        return Err(format!("path does not exist: {}", path.display()));
    }
    Ok(vec![path])
}

fn summarize_file(path: &Path, metadata: &fs::Metadata) -> FileRecord {
    FileRecord {
        path: path.to_path_buf(),
        size: metadata.len(),
        modified_at: maybe_epoch(metadata.modified()),
        accessed_at: maybe_epoch(metadata.accessed()),
        extension: extension_for(path),
    }
}

fn record_directory_sizes(acc: &mut ScanAccumulator, roots: &[PathBuf], file_path: &Path, size: u64) {
    for root in roots {
        if !file_path.starts_with(root) {
            continue;
        }
        let mut current = file_path.parent();
        while let Some(dir) = current {
            if !dir.starts_with(root) {
                break;
            }
            let key = dir.to_string_lossy().to_string();
            let entry = acc.directory_sizes.entry(key).or_insert((0, 0));
            entry.0 += size;
            entry.1 += 1;
            if dir == root {
                break;
            }
            current = dir.parent();
        }
    }
}

fn note_type(acc: &mut ScanAccumulator, extension: &str, size: u64) {
    let entry = acc.type_stats.entry(extension.to_string()).or_insert((0, 0));
    entry.0 += size;
    entry.1 += 1;
}

fn is_inactive(record: &FileRecord) -> bool {
    let threshold = now_epoch().saturating_sub(INACTIVE_DAYS_THRESHOLD * 24 * 60 * 60);
    record
        .accessed_at
        .or(record.modified_at)
        .is_some_and(|value| value < threshold)
}

fn is_download_candidate(path: &Path) -> bool {
    path.to_string_lossy().contains("/Downloads/")
}

fn is_cache_candidate(path: &Path) -> bool {
    path.to_string_lossy().contains("/Library/Caches/")
}

fn quick_hash(path: &Path, size: u64) -> Result<String, String> {
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut head = vec![0_u8; 64 * 1024];
    let bytes = file.read(&mut head).map_err(|error| error.to_string())?;
    hasher.update(&head[..bytes]);
    hasher.update(size.to_le_bytes());
    if size > 64 * 1024 {
        file.seek(SeekFrom::End(-((64 * 1024) as i64)))
            .map_err(|error| error.to_string())?;
        let mut tail = vec![0_u8; 64 * 1024];
        let tail_bytes = file.read(&mut tail).map_err(|error| error.to_string())?;
        hasher.update(&tail[..tail_bytes]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn full_hash(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 128 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn build_duplicate_groups(buckets: HashMap<u64, Vec<FileRecord>>) -> Vec<DuplicateGroup> {
    let mut groups = Vec::new();
    for (size, records) in buckets {
        if records.len() < 2 {
            continue;
        }
        let mut quick_groups: HashMap<String, Vec<FileRecord>> = HashMap::new();
        for record in records {
            let Ok(hash) = quick_hash(&record.path, size) else {
                continue;
            };
            quick_groups.entry(hash).or_default().push(record);
        }
        for (_, maybe_dupes) in quick_groups {
            if maybe_dupes.len() < 2 {
                continue;
            }
            let mut full_groups: HashMap<String, Vec<FileRecord>> = HashMap::new();
            for record in maybe_dupes {
                let Ok(hash) = full_hash(&record.path) else {
                    continue;
                };
                full_groups.entry(hash).or_default().push(record);
            }
            for (hash, mut exact_matches) in full_groups {
                if exact_matches.len() < 2 {
                    continue;
                }
                exact_matches.sort_by(|left, right| {
                    right
                        .modified_at
                        .cmp(&left.modified_at)
                        .then_with(|| left.path.cmp(&right.path))
                });
                let wasted_size = size.saturating_mul((exact_matches.len() as u64).saturating_sub(1));
                groups.push(DuplicateGroup {
                    key: hash,
                    total_size: size.saturating_mul(exact_matches.len() as u64),
                    wasted_size,
                    files: exact_matches
                        .into_iter()
                        .map(|record| LargeFileItem {
                            path: record.path.to_string_lossy().to_string(),
                            size: record.size,
                            extension: record.extension,
                            modified_at: record.modified_at,
                            last_accessed_at: record.accessed_at,
                        })
                        .collect(),
                });
            }
        }
    }
    groups.sort_by(|left, right| right.wasted_size.cmp(&left.wasted_size));
    groups.truncate(50);
    groups
}

fn make_cleanup_candidates(
    duplicate_groups: &[DuplicateGroup],
    large_files: &[LargeFileItem],
    inactive_files: &[LargeFileItem],
) -> Vec<CleanupCandidate> {
    let mut candidates = Vec::new();
    for group in duplicate_groups.iter().take(12) {
        let removable_paths: Vec<String> = group.files.iter().skip(1).map(|item| item.path.clone()).collect();
        if removable_paths.is_empty() {
            continue;
        }
        candidates.push(CleanupCandidate {
            id: format!("duplicate-{}", group.key),
            category: "duplicates".to_string(),
            title: format!("{} exact duplicates", group.files.len()),
            risk_level: "low".to_string(),
            total_size: group.wasted_size,
            path_count: removable_paths.len(),
            paths: removable_paths,
            reason: "Exact duplicate files. Keep the newest copy and move the rest to Trash.".to_string(),
        });
    }

    let mut download_paths = Vec::new();
    let mut download_total = 0_u64;
    for file in large_files {
        if file.size >= DOWNLOAD_SUGGESTION_THRESHOLD && is_download_candidate(Path::new(&file.path)) {
            download_total += file.size;
            download_paths.push(file.path.clone());
        }
    }
    if !download_paths.is_empty() {
        candidates.push(CleanupCandidate {
            id: "downloads-large".to_string(),
            category: "downloads".to_string(),
            title: "Large files in Downloads".to_string(),
            risk_level: "medium".to_string(),
            total_size: download_total,
            path_count: download_paths.len(),
            paths: download_paths,
            reason: "Large items in Downloads are often installer archives or exports that can be safely reviewed.".to_string(),
        });
    }

    let mut cache_paths = Vec::new();
    let mut cache_total = 0_u64;
    for file in inactive_files {
        if is_cache_candidate(Path::new(&file.path)) {
            cache_total += file.size;
            cache_paths.push(file.path.clone());
        }
    }
    if !cache_paths.is_empty() {
        candidates.push(CleanupCandidate {
            id: "user-caches".to_string(),
            category: "caches".to_string(),
            title: "Inactive user cache files".to_string(),
            risk_level: "low".to_string(),
            total_size: cache_total,
            path_count: cache_paths.len(),
            paths: cache_paths,
            reason: "These files live under your user cache directories and have not been used recently.".to_string(),
        });
    }

    candidates.sort_by(|left, right| right.total_size.cmp(&left.total_size));
    candidates.truncate(20);
    candidates
}

fn finish_scan(task_id: String, roots: Vec<PathBuf>, acc: ScanAccumulator) -> ScanResult {
    let mut directory_stats: Vec<DirectoryStat> = acc
        .directory_sizes
        .into_iter()
        .map(|(path, (size, file_count))| DirectoryStat { path, size, file_count })
        .collect();
    directory_stats.sort_by(|left, right| right.size.cmp(&left.size));
    directory_stats.truncate(40);

    let mut large_files: Vec<LargeFileItem> = acc
        .large_files
        .into_iter()
        .map(|record| LargeFileItem {
            path: record.path.to_string_lossy().to_string(),
            size: record.size,
            extension: record.extension,
            modified_at: record.modified_at,
            last_accessed_at: record.accessed_at,
        })
        .collect();
    large_files.sort_by(|left, right| right.size.cmp(&left.size));
    large_files.truncate(60);

    let mut inactive_files: Vec<LargeFileItem> = acc
        .inactive_files
        .into_iter()
        .map(|record| LargeFileItem {
            path: record.path.to_string_lossy().to_string(),
            size: record.size,
            extension: record.extension,
            modified_at: record.modified_at,
            last_accessed_at: record.accessed_at,
        })
        .collect();
    inactive_files.sort_by(|left, right| right.size.cmp(&left.size));
    inactive_files.truncate(60);

    let mut type_stats: Vec<TypeStat> = acc
        .type_stats
        .into_iter()
        .map(|(extension, (size, file_count))| TypeStat {
            extension,
            size,
            file_count,
        })
        .collect();
    type_stats.sort_by(|left, right| right.size.cmp(&left.size));
    type_stats.truncate(24);

    let duplicate_groups = build_duplicate_groups(acc.size_buckets);
    let duplicate_waste: u64 = duplicate_groups.iter().map(|group| group.wasted_size).sum();
    let mut cleanup_candidates = make_cleanup_candidates(&duplicate_groups, &large_files, &inactive_files);
    let reclaimable_estimate = duplicate_waste.max(acc.reclaimable_estimate).max(
        cleanup_candidates
            .iter()
            .map(|candidate| candidate.total_size)
            .take(3)
            .sum(),
    );

    for candidate in &mut cleanup_candidates {
        if candidate.id == "user-caches" && candidate.total_size > reclaimable_estimate {
            candidate.risk_level = "medium".to_string();
        }
    }

    ScanResult {
        app_version: APP_VERSION.to_string(),
        task_id,
        roots: roots.iter().map(|path| path.to_string_lossy().to_string()).collect(),
        generated_at: now_epoch(),
        summary: ScanSummary {
            total_size: acc.total_size,
            total_files: acc.total_files,
            total_dirs: acc.total_dirs,
            reclaimable_size_estimate: reclaimable_estimate,
        },
        directory_stats,
        large_files,
        type_stats,
        inactive_files,
        duplicate_groups,
        cleanup_candidates,
        skipped_paths: acc.skipped_paths,
    }
}

fn scan_file_system(task_id: String, roots: Vec<PathBuf>, store: Arc<TaskStore>) -> Result<ScanResult, String> {
    let started_at = now_epoch();
    mark_status(
        &store,
        ScanTaskStatus {
            task_id: task_id.clone(),
            status: "running".to_string(),
            progress: 0.02,
            current_path: String::new(),
            message: "Preparing scan".to_string(),
            started_at,
            completed_at: None,
        },
    );

    let mut acc = ScanAccumulator::default();
    let mut processed = 0_u64;
    for root in &roots {
        if let Some(reason) = should_skip_dir(root) {
            acc.skipped_paths.push(SkippedPath {
                path: root.to_string_lossy().to_string(),
                reason: reason.to_string(),
            });
            continue;
        }
        for entry in WalkDir::new(root)
            .follow_links(false)
            .into_iter()
            .filter_entry(should_descend)
        {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    let path = error
                        .path()
                        .map(|path| path.to_string_lossy().to_string())
                        .unwrap_or_else(|| root.to_string_lossy().to_string());
                    acc.skipped_paths.push(SkippedPath {
                        path,
                        reason: error.to_string(),
                    });
                    continue;
                }
            };
            let path = entry.path();
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(error) => {
                    acc.skipped_paths.push(SkippedPath {
                        path: path.to_string_lossy().to_string(),
                        reason: error.to_string(),
                    });
                    continue;
                }
            };
            if metadata.is_dir() {
                acc.total_dirs += 1;
                if let Some(reason) = should_skip_dir(path) {
                    acc.skipped_paths.push(SkippedPath {
                        path: path.to_string_lossy().to_string(),
                        reason: reason.to_string(),
                    });
                }
                continue;
            }
            if !metadata.is_file() {
                continue;
            }
            processed += 1;
            let record = summarize_file(path, &metadata);
            acc.total_files += 1;
            acc.total_size += record.size;
            note_type(&mut acc, &record.extension, record.size);
            record_directory_sizes(&mut acc, &roots, path, record.size);
            if record.size >= LARGE_FILE_THRESHOLD {
                acc.large_files.push(record.clone());
            }
            if is_inactive(&record) {
                if is_cache_candidate(path) {
                    acc.reclaimable_estimate += record.size;
                }
                acc.inactive_files.push(record.clone());
            }
            acc.size_buckets.entry(record.size).or_default().push(record.clone());
            if processed % 250 == 0 {
                let progress = ((processed as f64) / 6000.0).min(0.68);
                mark_status(
                    &store,
                    ScanTaskStatus {
                        task_id: task_id.clone(),
                        status: "running".to_string(),
                        progress,
                        current_path: path.to_string_lossy().to_string(),
                        message: "Scanning files".to_string(),
                        started_at,
                        completed_at: None,
                    },
                );
            }
        }
    }

    mark_status(
        &store,
        ScanTaskStatus {
            task_id: task_id.clone(),
            status: "running".to_string(),
            progress: 0.8,
            current_path: String::new(),
            message: "Analyzing duplicates".to_string(),
            started_at,
            completed_at: None,
        },
    );
    let result = finish_scan(task_id.clone(), roots, acc);
    remember_result(&store, result.clone());
    mark_status(
        &store,
        ScanTaskStatus {
            task_id,
            status: "completed".to_string(),
            progress: 1.0,
            current_path: String::new(),
            message: "Scan complete".to_string(),
            started_at,
            completed_at: Some(now_epoch()),
        },
    );
    Ok(result)
}

fn app_data_root<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    let base = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("unable to locate app data dir: {error}"))?;
    fs::create_dir_all(&base).map_err(|error| format!("unable to create app data dir: {error}"))?;
    Ok(base)
}

fn history_path<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    Ok(app_data_root(app)?.join("cleanup-history.json"))
}

fn read_history<R: Runtime>(app: &AppHandle<R>) -> Result<Vec<CleanupHistoryEntry>, String> {
    let path = history_path(app)?;
    if !path.exists() {
        return Ok(Vec::new());
    }
    let content = fs::read_to_string(path).map_err(|error| format!("unable to read cleanup history: {error}"))?;
    serde_json::from_str(&content).map_err(|error| format!("unable to parse cleanup history: {error}"))
}

fn write_history<R: Runtime>(app: &AppHandle<R>, entries: &[CleanupHistoryEntry]) -> Result<(), String> {
    let path = history_path(app)?;
    let content = serde_json::to_string_pretty(entries).map_err(|error| format!("unable to encode cleanup history: {error}"))?;
    fs::write(path, content).map_err(|error| format!("unable to write cleanup history: {error}"))
}

fn file_size_or_zero(path: &Path) -> u64 {
    fs::metadata(path).map(|metadata| metadata.len()).unwrap_or(0)
}

#[tauri::command]
fn start_scan<R: Runtime + 'static>(
    app: AppHandle<R>,
    store: State<'_, Arc<TaskStore>>,
    payload: StartScanPayload,
) -> Result<ScanTaskStatus, String> {
    let roots = scan_roots(&payload)?;
    let task_id = make_task_id();
    let status = ScanTaskStatus {
        task_id: task_id.clone(),
        status: "queued".to_string(),
        progress: 0.0,
        current_path: roots
            .first()
            .map(|path| path.to_string_lossy().to_string())
            .unwrap_or_default(),
        message: "Queued".to_string(),
        started_at: now_epoch(),
        completed_at: None,
    };
    mark_status(store.inner(), status.clone());
    let store_handle = Arc::clone(store.inner());
    let app_handle = app.clone();
    thread::spawn(move || {
        if let Err(error) = scan_file_system(task_id.clone(), roots, Arc::clone(&store_handle)) {
            mark_status(
                &store_handle,
                ScanTaskStatus {
                    task_id,
                    status: "failed".to_string(),
                    progress: 1.0,
                    current_path: String::new(),
                    message: error,
                    started_at: now_epoch(),
                    completed_at: Some(now_epoch()),
                },
            );
        }
        let _ = app_handle.emit("diska://scan-updated", ());
    });
    Ok(status)
}

#[tauri::command]
fn get_scan_status(store: State<'_, Arc<TaskStore>>, payload: TaskPayload) -> Result<ScanTaskStatus, String> {
    read_status(store.inner(), &payload.task_id).ok_or_else(|| "scan task not found".to_string())
}

#[tauri::command]
fn get_scan_result(store: State<'_, Arc<TaskStore>>, payload: TaskPayload) -> Result<ScanResult, String> {
    read_result(store.inner(), &payload.task_id).ok_or_else(|| "scan result not available".to_string())
}

#[tauri::command]
fn preview_cleanup(payload: CleanupPayload) -> Result<CleanupPreview, String> {
    let mut unique = BTreeMap::new();
    for path in payload.paths {
        let size = file_size_or_zero(Path::new(&path));
        unique.insert(path, size);
    }
    let total_size = unique.values().sum();
    let sample_paths = unique.keys().take(6).cloned().collect();
    Ok(CleanupPreview {
        total_size,
        path_count: unique.len(),
        sample_paths,
    })
}

#[tauri::command]
fn move_to_trash<R: Runtime>(app: AppHandle<R>, payload: CleanupPayload) -> Result<Vec<CleanupActionResult>, String> {
    let mut unique = HashSet::new();
    let mut results = Vec::new();
    for path in payload.paths {
        if !unique.insert(path.clone()) {
            continue;
        }
        let file_path = PathBuf::from(&path);
        let size = file_size_or_zero(&file_path);
        match trash::delete(&file_path) {
            Ok(_) => results.push(CleanupActionResult {
                path,
                size,
                status: "trashed".to_string(),
                error: None,
            }),
            Err(error) => results.push(CleanupActionResult {
                path,
                size,
                status: "failed".to_string(),
                error: Some(error.to_string()),
            }),
        }
    }
    let total_size = results
        .iter()
        .filter(|item| item.status == "trashed")
        .map(|item| item.size)
        .sum();
    let mut history = read_history(&app)?;
    history.insert(
        0,
        CleanupHistoryEntry {
            timestamp: now_epoch(),
            total_size,
            results: results.clone(),
        },
    );
    history.truncate(30);
    write_history(&app, &history)?;
    Ok(results)
}

#[tauri::command]
fn list_cleanup_history<R: Runtime>(app: AppHandle<R>) -> Result<CleanupHistoryResponse, String> {
    Ok(CleanupHistoryResponse {
        app_version: APP_VERSION.to_string(),
        entries: read_history(&app)?,
    })
}

#[tauri::command]
fn get_ai_config() -> AiProviderConfig {
    let provider = env::var("DISKA_AI_PROVIDER").unwrap_or_else(|_| "disabled".to_string());
    let enabled = provider != "disabled";
    AiProviderConfig {
        enabled,
        provider,
        mode: "decision_support".to_string(),
        can_delete: false,
        summary: "AI provider abstraction is reserved for decision support only.".to_string(),
    }
}

#[tauri::command]
fn analyze_with_ai(store: State<'_, Arc<TaskStore>>, payload: AiAnalysisRequest) -> Result<AiAnalysisResponse, String> {
    let config = get_ai_config();
    let mut insights = vec![
        "AI execution is intentionally disabled in v1.".to_string(),
        "Use the scan result tabs to verify duplicates, large files, and cache suggestions before cleanup.".to_string(),
    ];
    if let Some(task_id) = payload.task_id.as_ref() {
        if let Some(result) = read_result(store.inner(), task_id) {
            insights.insert(
                0,
                format!(
                    "Current scan covers {} files, {} directories, and about {} reclaimable bytes.",
                    result.summary.total_files, result.summary.total_dirs, result.summary.reclaimable_size_estimate
                ),
            );
        }
    }
    Ok(AiAnalysisResponse {
        enabled: config.enabled,
        provider: config.provider,
        answer: format!(
            "Diska AI is reserved as a decision-support layer. Question received: \"{}\". Connect a provider later to replace this placeholder response.",
            payload.question.trim()
        ),
        insights,
        safeguards: vec![
            "AI cannot delete files.".to_string(),
            "Every cleanup action still requires explicit user confirmation.".to_string(),
            "AI only operates on scan summaries and user questions.".to_string(),
        ],
    })
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Arc::new(TaskStore::default()))
        .invoke_handler(tauri::generate_handler![
            start_scan,
            get_scan_status,
            get_scan_result,
            preview_cleanup,
            move_to_trash,
            list_cleanup_history,
            get_ai_config,
            analyze_with_ai
        ])
        .run(tauri::generate_context!())
        .expect("error while running diska application");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;

    #[test]
    fn duplicate_groups_detect_exact_matches() {
        let dir = tempdir().expect("tempdir");
        let alpha = dir.path().join("a.txt");
        let beta = dir.path().join("b.txt");
        let gamma = dir.path().join("c.txt");
        fs::write(&alpha, b"same").expect("write alpha");
        fs::write(&beta, b"same").expect("write beta");
        fs::write(&gamma, b"diff").expect("write gamma");

        let records = vec![
            summarize_file(&alpha, &fs::metadata(&alpha).expect("meta alpha")),
            summarize_file(&beta, &fs::metadata(&beta).expect("meta beta")),
            summarize_file(&gamma, &fs::metadata(&gamma).expect("meta gamma")),
        ];
        let mut buckets = HashMap::new();
        for record in records {
            buckets.entry(record.size).or_insert_with(Vec::new).push(record);
        }
        let groups = build_duplicate_groups(buckets);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].files.len(), 2);
    }

    #[test]
    fn preview_cleanup_deduplicates_paths() {
        let dir = tempdir().expect("tempdir");
        let file = dir.path().join("asset.bin");
        let mut handle = File::create(&file).expect("create");
        handle.write_all(&[1_u8; 64]).expect("write");

        let preview = preview_cleanup(CleanupPayload {
            paths: vec![
                file.to_string_lossy().to_string(),
                file.to_string_lossy().to_string(),
            ],
        })
        .expect("preview");
        assert_eq!(preview.path_count, 1);
        assert_eq!(preview.total_size, 64);
    }

    #[test]
    fn app_bundles_are_skipped() {
        let skipped = should_skip_dir(Path::new("/Users/test/Foo.app"));
        assert_eq!(skipped, Some("app_bundle"));
    }
}
