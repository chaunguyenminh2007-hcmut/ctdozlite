//! Zalo-style 3-tier local data storage manager:
//! 1. Media (`<storage_root>/media/<uin>/{photos,videos,files,voices}`)
//! 2. Cache (`<storage_root>/cache/<uin>` + shared cache)
//! 3. System (`accounts/*_history.db`, session & settings JSONs)

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaCategory {
    Photos,
    Videos,
    Files,
    Voices,
}

impl MediaCategory {
    pub fn folder_name(self) -> &'static str {
        match self {
            Self::Photos => "photos",
            Self::Videos => "videos",
            Self::Files => "files",
            Self::Voices => "voices",
        }
    }

    pub fn label_vi(self) -> &'static str {
        match self {
            Self::Photos => "Ảnh",
            Self::Videos => "Video",
            Self::Files => "File đính kèm",
            Self::Voices => "Tin nhắn thoại",
        }
    }

    pub fn from_filename(name: &str) -> Self {
        let ext = name
            .rsplit_once('.')
            .map(|(_, e)| e.trim().to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "heic" | "jxl" | "avif" | "ico" => {
                Self::Photos
            }
            "mp4" | "mov" | "webm" | "mkv" | "m4v" | "avi" => Self::Videos,
            "aac" | "amr" | "m4a" | "mp3" | "ogg" | "opus" | "wav" | "flac" => Self::Voices,
            _ => Self::Files,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct StorageSnapshot {
    pub storage_root: PathBuf,
    pub drive_label: String,
    pub disk_total_bytes: u64,
    pub disk_free_bytes: u64,
    pub media_photos_bytes: u64,
    pub media_videos_bytes: u64,
    pub media_files_bytes: u64,
    pub media_voices_bytes: u64,
    pub media_other_bytes: u64,
    pub media_total_bytes: u64,
    pub cache_bytes: u64,
    pub system_bytes: u64,
    pub zalo_total_bytes: u64,
    pub updated_at_label: String,
}

static CUSTOM_STORAGE_ROOT: RwLock<Option<PathBuf>> = RwLock::new(None);
static STORAGE_IO_GATE: RwLock<()> = RwLock::new(());
static SCAN_IN_PROGRESS: AtomicBool = AtomicBool::new(false);
static LATEST_SNAPSHOT: Mutex<Option<StorageSnapshot>> = Mutex::new(None);

/// Acquire a shared read guard on `STORAGE_IO_GATE` so media/cache writes cannot run concurrently with root relocation.
pub fn acquire_storage_write_guard() -> std::sync::RwLockReadGuard<'static, ()> {
    STORAGE_IO_GATE.read().unwrap_or_else(|p| p.into_inner())
}

/// Configure the custom storage root from `AppSettings`. Empty string = current data directory.
pub fn set_storage_root(custom: &str) {
    let trimmed = custom.trim();
    let next = if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    };
    if let Ok(mut guard) = CUSTOM_STORAGE_ROOT.write() {
        *guard = next;
    }
}

/// Active storage root where `media/` and `cache/` live.
pub fn storage_root() -> PathBuf {
    if let Ok(guard) = CUSTOM_STORAGE_ROOT.read() {
        if let Some(ref custom) = *guard {
            return custom.clone();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Root folder holding all per-account media (`<storage_root>/media`).
pub fn media_root() -> PathBuf {
    storage_root().join("media")
}

/// Per-account media folder (`<storage_root>/media/<uin>` or `<storage_root>/media/shared`).
pub fn media_account_dir(uin: &str) -> PathBuf {
    let bucket = if crate::account_manager::is_safe_uin(uin) {
        uin
    } else {
        "shared"
    };
    media_root().join(bucket)
}

/// Ensure all 4 media category subdirectories exist for `uin` and return the requested category folder.
pub fn ensure_media_category_dir(uin: &str, category: MediaCategory) -> PathBuf {
    let base = media_account_dir(uin);
    for cat in [
        MediaCategory::Photos,
        MediaCategory::Videos,
        MediaCategory::Files,
        MediaCategory::Voices,
    ] {
        let _ = std::fs::create_dir_all(base.join(cat.folder_name()));
    }
    base.join(category.folder_name())
}

/// Ensure all 4 media category subdirectories exist for `uin` and return `<storage_root>/media/<uin>`.
pub fn ensure_media_account_dir(uin: &str) -> PathBuf {
    let _ = ensure_media_category_dir(uin, MediaCategory::Photos);
    media_account_dir(uin)
}

/// Root folder holding temporary caches (`<storage_root>/cache`).
pub fn cache_root() -> PathBuf {
    storage_root().join("cache")
}

/// Per-account cache directory (`<storage_root>/cache/<uin>` or `<storage_root>/cache/shared`).
pub fn cache_dir_for(uin: &str) -> PathBuf {
    let bucket = if crate::account_manager::is_safe_uin(uin) {
        uin
    } else {
        "shared"
    };
    cache_root().join(bucket)
}

/// Move `media/` and `cache/` from the previous storage root into `new_root`, then activate `new_root`.
pub fn relocate_storage_root(new_root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(new_root)
        .map_err(|e| format!("Không thể tạo thư mục lưu trữ mới: {e}"))?;
    let probe = new_root.join(".zalo_storage_probe");
    std::fs::write(&probe, b"ok")
        .map_err(|e| format!("Thư mục mới không có quyền ghi: {e}"))?;
    let _ = std::fs::remove_file(&probe);

    let _exclusive = STORAGE_IO_GATE.write().unwrap_or_else(|p| p.into_inner());
    let old_root = storage_root();
    relocate_storage_dirs(&old_root, new_root)?;
    set_storage_root(&new_root.display().to_string());
    Ok(())
}

fn canonicalize_for_compare(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    let mut missing = Vec::new();
    let mut cur = path;
    while let Some(parent) = cur.parent() {
        if let Some(name) = cur.file_name() {
            missing.push(name.to_os_string());
        }
        if let Ok(mut base) = std::fs::canonicalize(parent) {
            for part in missing.iter().rev() {
                base.push(part);
            }
            return base;
        }
        cur = parent;
    }
    path.to_path_buf()
}

/// Move `media/` and `cache/` from `old_root` into `new_root`, rejecting nested paths and
/// preserving all source data if any copy fails or encounters an existing destination file.
pub fn relocate_storage_dirs(old_root: &Path, new_root: &Path) -> Result<(), String> {
    let old_canon = canonicalize_for_compare(old_root);
    let new_canon = canonicalize_for_compare(new_root);

    if old_canon != new_canon {
        if new_canon.starts_with(&old_canon) || old_canon.starts_with(&new_canon) {
            return Err(
                "Thư mục lưu trữ mới không được lồng bên trong hoặc chứa thư mục hiện tại."
                    .to_string(),
            );
        }
        let mut copied_sources = Vec::new();
        for sub in ["media", "cache"] {
            let src = old_root.join(sub);
            let dst = new_root.join(sub);
            if src.is_dir() {
                copy_dir_recursive(&src, &dst)
                    .map_err(|e| format!("Không thể sao chép thư mục {sub}: {e}"))?;
                copied_sources.push(src);
            } else {
                std::fs::create_dir_all(&dst)
                    .map_err(|e| format!("Không thể tạo thư mục {sub}: {e}"))?;
            }
        }
        for src in copied_sources {
            let _ = std::fs::remove_dir_all(&src);
        }
    } else {
        std::fs::create_dir_all(new_root.join("media"))
            .map_err(|e| format!("Không thể tạo thư mục media: {e}"))?;
        std::fs::create_dir_all(new_root.join("cache"))
            .map_err(|e| format!("Không thể tạo thư mục cache: {e}"))?;
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let src_path = entry.path();
        let dest_path = dst.join(entry.file_name());
        if ty.is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                format!("Không hỗ trợ liên kết tượng trưng: {}", src_path.display()),
            ));
        }
        if ty.is_dir() {
            copy_dir_recursive(&src_path, &dest_path)?;
        } else if ty.is_file() {
            if dest_path.exists() || dest_path.symlink_metadata().is_ok() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    format!("Tập tin đích đã tồn tại: {}", dest_path.display()),
                ));
            }
            std::fs::copy(&src_path, &dest_path)?;
        } else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                format!("Không hỗ trợ mục: {}", src_path.display()),
            ));
        }
    }
    Ok(())
}

const WINDOWS_RESERVED_STEMS: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Prefix `"_"` when `name`'s base stem matches a Windows reserved DOS device name.
pub fn sanitize_windows_reserved_name(name: &str) -> String {
    let base = name
        .split_once('.')
        .map_or(name, |(stem, _)| stem)
        .trim_end_matches([' ', '.']);
    if WINDOWS_RESERVED_STEMS
        .iter()
        .any(|reserved| base.eq_ignore_ascii_case(reserved))
    {
        format!("_{name}")
    } else {
        name.to_string()
    }
}

fn create_unique_file_atomic_unlocked(
    target_dir: &Path,
    name: &str,
) -> Result<(std::fs::File, String, PathBuf), String> {
    if name.is_empty()
        || matches!(name, "." | "..")
        || name
            .chars()
            .any(|c| matches!(c, '/' | '\\' | '\0' | ':') || c.is_control())
    {
        return Err("Tên tập tin không hợp lệ.".to_string());
    }
    let safe_name = sanitize_windows_reserved_name(name);

    std::fs::create_dir_all(target_dir)
        .map_err(|e| format!("Không thể tạo thư mục lưu file: {e}"))?;

    let (stem, ext) = match safe_name.rfind('.') {
        Some(dot_idx) if dot_idx > 0 && dot_idx + 1 < safe_name.len() => {
            (&safe_name[..dot_idx], Some(&safe_name[dot_idx + 1..]))
        }
        _ => (safe_name.as_str(), None),
    };

    for suffix_idx in 0_u32..=10_000 {
        let final_name = if suffix_idx == 0 {
            safe_name.clone()
        } else {
            match ext {
                Some(e) => format!("{stem} ({suffix_idx}).{e}"),
                None => format!("{stem} ({suffix_idx})"),
            }
        };
        let dest_path = target_dir.join(&final_name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&dest_path)
        {
            Ok(file) => return Ok((file, final_name, dest_path)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Không thể ghi tập tin: {e}")),
        }
    }

    Err("Không thể tạo tên tập tin duy nhất sau 10000 lần thử".to_string())
}

/// Atomically create a unique empty file in `target_dir` for `name` (appending ` (1)`, ` (2)`, ...
/// before the extension on collision) using `create_new(true)`.
/// Returns `(open_file, final_name, dest_path)`.
pub fn create_unique_file_atomic(
    target_dir: &Path,
    name: &str,
) -> Result<(std::fs::File, String, PathBuf), String> {
    let _io_guard = acquire_storage_write_guard();
    create_unique_file_atomic_unlocked(target_dir, name)
}

/// Atomically create a unique file in `target_dir` for `name` (appending ` (1)`, ` (2)`, ...
/// before the extension on collision) and write `bytes`. Returns `(final_name, full_path)`.
pub fn write_unique_file_atomic(
    target_dir: &Path,
    name: &str,
    bytes: &[u8],
) -> Result<(String, String), String> {
    use std::io::Write;

    let _io_guard = acquire_storage_write_guard();
    let (mut file, final_name, dest_path) = create_unique_file_atomic_unlocked(target_dir, name)?;
    if let Err(e) = file.write_all(bytes).and_then(|()| file.flush()) {
        drop(file);
        let _ = std::fs::remove_file(&dest_path);
        return Err(format!("Không thể ghi tập tin: {e}"));
    }
    Ok((final_name, dest_path.display().to_string()))
}

/// Delete all temporary cache files (`cache/`, legacy `stickers_cache/`, and `accounts/*/media_cache/`).
/// Returns total bytes freed.
pub fn clear_all_caches() -> u64 {
    let mut freed = 0u64;
    let c_root = cache_root();
    freed += clear_dir_contents(&c_root);
    let _ = std::fs::create_dir_all(&c_root);

    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let legacy_shared = cwd.join("stickers_cache");
    if legacy_shared.is_dir() {
        freed += clear_dir_contents(&legacy_shared);
        let _ = std::fs::remove_dir_all(&legacy_shared);
    }
    let accounts = cwd.join("accounts");
    if let Ok(entries) = std::fs::read_dir(&accounts) {
        for entry in entries.flatten() {
            let legacy_mc = entry.path().join("media_cache");
            if legacy_mc.is_dir() {
                freed += clear_dir_contents(&legacy_mc);
                let _ = std::fs::remove_dir_all(&legacy_mc);
            }
        }
    }
    freed
}

fn clear_dir_contents(dir: &Path) -> u64 {
    let mut freed = 0u64;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if let Ok(meta) = path.symlink_metadata() {
            if meta.is_dir() {
                freed += clear_dir_contents(&path);
                let _ = std::fs::remove_dir(&path);
            } else if meta.is_file() {
                let len = meta.len();
                if std::fs::remove_file(&path).is_ok() {
                    freed += len;
                }
            }
        }
    }
    freed
}

pub fn is_scanning() -> bool {
    SCAN_IN_PROGRESS.load(Ordering::Acquire)
}

pub fn latest_snapshot() -> Option<StorageSnapshot> {
    LATEST_SNAPSHOT.lock().ok().and_then(|g| g.clone())
}

/// Trigger a background disk scan if none is currently running.
pub fn trigger_scan() {
    if SCAN_IN_PROGRESS
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    std::thread::spawn(|| {
        let snap = compute_snapshot();
        if let Ok(mut guard) = LATEST_SNAPSHOT.lock() {
            *guard = Some(snap);
        }
        SCAN_IN_PROGRESS.store(false, Ordering::Release);
    });
}

fn compute_snapshot() -> StorageSnapshot {
    let root = storage_root();
    let _ = std::fs::create_dir_all(root.join("media"));
    let _ = std::fs::create_dir_all(root.join("cache"));

    let active = crate::account_manager::active_uin();
    if !active.is_empty() {
        let _ = ensure_media_account_dir(&active);
    }

    let drive_label = extract_drive_label(&root);
    let (disk_total_bytes, disk_free_bytes) = disk_space_for_path(&root).unwrap_or((0, 0));

    // 1. Media breakdown across all accounts under `<storage_root>/media`
    let mut media_photos_bytes = 0u64;
    let mut media_videos_bytes = 0u64;
    let mut media_files_bytes = 0u64;
    let mut media_voices_bytes = 0u64;
    let mut media_other_bytes = 0u64;

    let m_root = root.join("media");
    if let Ok(acc_entries) = std::fs::read_dir(&m_root) {
        for acc in acc_entries.flatten() {
            let acc_path = acc.path();
            if acc_path.is_dir() {
                if let Ok(sub_entries) = std::fs::read_dir(&acc_path) {
                    for sub in sub_entries.flatten() {
                        let sp = sub.path();
                        let name = sub.file_name().to_string_lossy().to_ascii_lowercase();
                        if sp.is_dir() {
                            let sz = dir_size(&sp);
                            match name.as_str() {
                                "photos" => media_photos_bytes += sz,
                                "videos" => media_videos_bytes += sz,
                                "files" => media_files_bytes += sz,
                                "voices" => media_voices_bytes += sz,
                                _ => media_other_bytes += sz,
                            }
                        } else if let Ok(meta) = sp.symlink_metadata() {
                            if meta.is_file() {
                                media_other_bytes += meta.len();
                            }
                        }
                    }
                }
            } else if let Ok(meta) = acc_path.symlink_metadata() {
                if meta.is_file() {
                    media_other_bytes += meta.len();
                }
            }
        }
    }

    let media_total_bytes = media_photos_bytes
        + media_videos_bytes
        + media_files_bytes
        + media_voices_bytes
        + media_other_bytes;

    let mut cache_bytes = dir_size(&root.join("cache"));
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    cache_bytes += dir_size(&cwd.join("stickers_cache"));
    if let Ok(entries) = std::fs::read_dir(cwd.join("accounts")) {
        for entry in entries.flatten() {
            let legacy_mc = entry.path().join("media_cache");
            if legacy_mc.is_dir() {
                cache_bytes += dir_size(&legacy_mc);
            }
        }
    }

    // 3. System data size (SQLite DBs, WAL/SHM, sessions, configs, sync keys)
    let mut system_bytes = 0u64;
    if let Ok(entries) = std::fs::read_dir(&cwd) {
        for entry in entries.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if let Ok(meta) = p.symlink_metadata() {
                if meta.is_file()
                    && (name.ends_with(".db")
                        || name.ends_with(".db-wal")
                        || name.ends_with(".db-shm")
                        || name.ends_with(".sqlite")
                        || name.ends_with(".json"))
                {
                    system_bytes += meta.len();
                }
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(cwd.join("accounts")) {
        for entry in entries.flatten() {
            let p = entry.path();
            if let Ok(meta) = p.symlink_metadata() {
                if meta.is_file() {
                    system_bytes += meta.len();
                } else if meta.is_dir() {
                    // Count account dir excluding legacy `media_cache` (already counted in cache)
                    if let Ok(sub) = std::fs::read_dir(&p) {
                        for item in sub.flatten() {
                            if item.file_name() == "media_cache" {
                                continue;
                            }
                            let ip = item.path();
                            if ip.is_dir() {
                                system_bytes += dir_size(&ip);
                            } else if let Ok(im) = ip.symlink_metadata() {
                                if im.is_file() {
                                    system_bytes += im.len();
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let zalo_total_bytes = media_total_bytes + cache_bytes + system_bytes;
    let updated_at_label = chrono::Local::now().format("%H:%M - %d/%m/%Y").to_string();

    StorageSnapshot {
        storage_root: root,
        drive_label,
        disk_total_bytes,
        disk_free_bytes,
        media_photos_bytes,
        media_videos_bytes,
        media_files_bytes,
        media_voices_bytes,
        media_other_bytes,
        media_total_bytes,
        cache_bytes,
        system_bytes,
        zalo_total_bytes,
        updated_at_label,
    }
}

fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let p = entry.path();
        if let Ok(meta) = p.symlink_metadata() {
            if meta.is_dir() {
                total += dir_size(&p);
            } else if meta.is_file() {
                total += meta.len();
            }
        }
    }
    total
}

fn extract_drive_label(path: &Path) -> String {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let s = resolved.to_string_lossy();
    let clean = s.strip_prefix(r"\\?\").unwrap_or(&s);
    if clean.len() >= 2 && clean.as_bytes()[1] == b':' {
        return format!("({}:)", (clean.as_bytes()[0] as char).to_ascii_uppercase());
    }
    format!("({})", path.display())
}

fn disk_space_for_path(path: &Path) -> Option<(u64, u64)> {
    let target = if path.exists() {
        path.to_path_buf()
    } else {
        path.parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    };
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetDiskFreeSpaceExW(
                lp_directory_name: *const u16,
                lp_free_bytes_available_to_caller: *mut u64,
                lp_total_number_of_bytes: *mut u64,
                lp_total_number_of_free_bytes: *mut u64,
            ) -> i32;
        }
        use std::os::windows::ffi::OsStrExt;
        let mut wide: Vec<u16> = target.as_os_str().encode_wide().collect();
        wide.push(0);
        let mut free_avail = 0u64;
        let mut total = 0u64;
        let mut total_free = 0u64;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free_avail,
                &mut total,
                &mut total_free,
            )
        };
        if ok != 0 && total > 0 {
            return Some((total, free_avail));
        }
        None
    }
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let c_path = CString::new(target.as_os_str().as_bytes()).ok()?;
        let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) } == 0 {
            let frsize = if stat.f_frsize > 0 {
                stat.f_frsize as u64
            } else {
                stat.f_bsize as u64
            };
            let total = (stat.f_blocks as u64).saturating_mul(frsize);
            let free = (stat.f_bavail as u64).saturating_mul(frsize);
            if total > 0 {
                return Some((total, free));
            }
        }
        None
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = target;
        None
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", b / GB)
    } else if bytes >= 10 * 1024 * 1024 {
        format!("{:.0} MB", b / MB)
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", b / MB)
    } else if bytes >= 1024 {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn open_in_file_manager(path: &Path) {
    let _ = std::fs::create_dir_all(path);
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer").arg(path).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(path).spawn();
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

#[cfg(test)]
pub(crate) fn lock_storage_test_serial() -> std::sync::MutexGuard<'static, ()> {
    static TEST_ROOT_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TEST_ROOT_SERIAL.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    struct StorageRootRestoreGuard {
        prev_custom: Option<PathBuf>,
        temp_dir: PathBuf,
    }

    impl StorageRootRestoreGuard {
        fn new(tag: &str) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let prev_custom = CUSTOM_STORAGE_ROOT.read().ok().and_then(|g| g.clone());
            let temp_dir = std::env::temp_dir().join(format!(
                "ctdz-sm-test-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&temp_dir);
            std::fs::create_dir_all(&temp_dir).expect("create temp dir");
            Self {
                prev_custom,
                temp_dir,
            }
        }
    }

    impl Drop for StorageRootRestoreGuard {
        fn drop(&mut self) {
            if let Ok(mut guard) = CUSTOM_STORAGE_ROOT.write() {
                *guard = self.prev_custom.clone();
            }
            let _ = std::fs::remove_dir_all(&self.temp_dir);
        }
    }

    #[test]
    fn acquire_storage_write_guard_blocks_exclusive_relocation_writer() {
        let _serial = lock_storage_test_serial();
        let guard = acquire_storage_write_guard();
        assert!(STORAGE_IO_GATE.try_write().is_err());
        drop(guard);
        assert!(STORAGE_IO_GATE.try_write().is_ok());
    }

    #[test]
    fn relocate_storage_root_moves_dirs_and_updates_storage_root() {
        let _serial = lock_storage_test_serial();
        let state = StorageRootRestoreGuard::new("relocate");
        let old_root = state.temp_dir.join("old_root");
        let new_root = state.temp_dir.join("new_root");

        let src_photo = old_root.join("media").join("100").join("photos").join("a.jpg");
        std::fs::create_dir_all(src_photo.parent().unwrap()).unwrap();
        std::fs::write(&src_photo, b"photo").unwrap();

        set_storage_root(&old_root.display().to_string());
        assert_eq!(storage_root(), old_root);

        relocate_storage_root(&new_root).expect("relocate_storage_root succeeds");
        assert_eq!(storage_root(), new_root);
        assert_eq!(
            std::fs::read(new_root.join("media").join("100").join("photos").join("a.jpg")).unwrap(),
            b"photo"
        );
        assert!(!old_root.join("media").exists());
    }

    #[test]
    fn sanitize_windows_reserved_name_prefixes_device_stems() {
        assert_eq!(sanitize_windows_reserved_name("CON"), "_CON");
        assert_eq!(sanitize_windows_reserved_name("CON.pdf"), "_CON.pdf");
        assert_eq!(sanitize_windows_reserved_name("nul.txt"), "_nul.txt");
        assert_eq!(sanitize_windows_reserved_name("com1"), "_com1");
        assert_eq!(sanitize_windows_reserved_name("COM1.tar.gz"), "_COM1.tar.gz");
        assert_eq!(sanitize_windows_reserved_name("AUX "), "_AUX ");
        assert_eq!(sanitize_windows_reserved_name("CON .pdf"), "_CON .pdf");
        assert_eq!(sanitize_windows_reserved_name("LPT9.log"), "_LPT9.log");
        assert_eq!(sanitize_windows_reserved_name("prn"), "_prn");

        assert_eq!(sanitize_windows_reserved_name("console.txt"), "console.txt");
        assert_eq!(sanitize_windows_reserved_name("COM0.txt"), "COM0.txt");
        assert_eq!(sanitize_windows_reserved_name("COM10.txt"), "COM10.txt");
        assert_eq!(sanitize_windows_reserved_name(".con"), ".con");
        assert_eq!(sanitize_windows_reserved_name("report.pdf"), "report.pdf");
    }

    #[test]
    fn create_unique_file_atomic_rejects_traversal_and_invalid_chars() {
        let _serial = lock_storage_test_serial();
        let state = StorageRootRestoreGuard::new("traversal");
        let target = state.temp_dir.join("out");
        for bad in [
            "",
            ".",
            "..",
            "../x",
            "a/b",
            r"a\b",
            "C:evil.txt",
            "bad\0name.txt",
            "line\nbreak.txt",
        ] {
            assert!(
                create_unique_file_atomic_unlocked(&target, bad).is_err(),
                "expected rejection for {bad:?}"
            );
        }
        assert!(!target.exists());
    }

    #[test]
    fn create_unique_file_atomic_normalizes_windows_reserved_names() {
        let _serial = lock_storage_test_serial();
        let state = StorageRootRestoreGuard::new("reserved");
        let target = state.temp_dir.join("out");
        for (input, expected) in [
            ("CON", "_CON"),
            ("CON.pdf", "_CON.pdf"),
            ("nul.txt", "_nul.txt"),
            ("com1", "_com1"),
            ("LPT9.log", "_LPT9.log"),
        ] {
            let (_file, final_name, dest_path) =
                create_unique_file_atomic_unlocked(&target, input).expect("create normalized file");
            assert_eq!(final_name, expected);
            assert_eq!(dest_path, target.join(expected));
        }
        let (_file, dup_name, _) =
            create_unique_file_atomic_unlocked(&target, "CON.pdf").expect("create collision file");
        assert_eq!(dup_name, "_CON (1).pdf");
    }
}
