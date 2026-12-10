//! Bounded release downloads and transactional installation, independent of GUI and processes.

use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Resource limits for one release asset.
#[derive(Clone, Copy)]
pub struct DownloadLimits {
    /// Smallest accepted artifact.
    pub min_bytes: u64,
    /// Maximum buffered artifact size.
    pub max_bytes: u64,
    /// Deadline covering headers and the complete body.
    pub timeout: Duration,
}

impl Default for DownloadLimits {
    fn default() -> Self {
        Self {
            min_bytes: 512 * 1024,
            max_bytes: 512 * 1024 * 1024,
            timeout: Duration::from_secs(240),
        }
    }
}

/// Release metadata supplied by the release discovery layer.
pub struct DownloadRequest<'a> {
    /// HTTP asset location, without session cookies.
    pub url: &'a str,
    /// A single filename, never a path.
    pub asset_name: &'a str,
    /// Optional published SHA-256 hex digest.
    pub expected_sha256: Option<&'a str>,
    /// Optional size published by the release API.
    pub expected_size: Option<u64>,
    /// Resource bounds for this transfer.
    pub limits: DownloadLimits,
}

/// Portable install target for the running executable `exe`.
///
/// Inside an AppImage, `exe` lives in the read-only mount `$APPDIR`, and the
/// file to replace is `$APPIMAGE`. The runtime sets both together, so `$APPIMAGE`
/// is trusted only while `exe` is inside `$APPDIR`; variables inherited from
/// another AppImage fail that check and `exe` is returned unchanged.
pub fn portable_install_path(
    exe: PathBuf,
    appimage: Option<std::ffi::OsString>,
    appdir: Option<std::ffi::OsString>,
) -> PathBuf {
    match (appimage, appdir) {
        (Some(image), Some(dir))
            if Path::new(&image).is_absolute()
                && Path::new(&dir).is_absolute()
                && Path::new(&dir).parent().is_some()
                && exe.starts_with(&dir) =>
        {
            PathBuf::from(image)
        }
        _ => exe,
    }
}

/// Explicit destination selected by the platform adapter, not remote metadata.
pub enum InstallTarget {
    /// Replace a portable executable and preserve its permissions.
    Portable(PathBuf),
    /// Save an installer for the platform launcher.
    Installer(PathBuf),
}

/// Return `true` when `name` is a single safe basename with no path separators,
/// drive prefixes, traversal segments, surrounding whitespace, or control bytes.
pub fn is_safe_release_asset_name(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 255
        || name != name.trim()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', ':', '\0'])
        || name.chars().any(char::is_control)
    {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(std::path::Component::Normal(_)))
        && components.next().is_none()
}

/// Reject absolute paths, traversal and cross-platform path separators.
///
/// # Errors
/// Returns an error unless the input is a single ordinary filename.
pub fn validate_asset_name(name: &str) -> Result<(), String> {
    if !is_safe_release_asset_name(name) {
        return Err(crate::i18n::tr(
            "Tên gói cập nhật không hợp lệ",
            "Invalid update package filename",
        )
        .into());
    }
    Ok(())
}

fn normalize_required_sha256(expected_sha256: Option<&str>) -> Result<&str, String> {
    let expected = expected_sha256.ok_or_else(|| {
        crate::i18n::tr(
            "Thiếu mã kiểm tra toàn vẹn SHA-256 cho gói cập nhật",
            "Missing SHA-256 integrity checksum for update package",
        )
        .to_string()
    })?;
    let trimmed = expected.trim();
    let clean_expected = trimmed.strip_prefix("sha256:").unwrap_or(trimmed);
    if clean_expected.len() != 64 || !clean_expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(crate::i18n::tr(
            "Mã SHA-256 của gói cập nhật không hợp lệ",
            "Invalid SHA-256 checksum for update package",
        )
        .into());
    }
    Ok(clean_expected)
}

fn verify_asset_magic(asset_name: &str, bytes: &[u8]) -> Result<(), String> {
    let name = asset_name.to_ascii_lowercase();
    if name.ends_with(".exe") && !bytes.starts_with(b"MZ") {
        return Err(crate::i18n::tr(
            "File cập nhật không có chữ ký PE hợp lệ",
            "Update file does not have a valid PE signature",
        )
        .into());
    }
    if name.ends_with(".appimage") && !bytes.starts_with(b"\x7fELF") {
        return Err(crate::i18n::tr(
            "File cập nhật không có chữ ký ELF hợp lệ",
            "Update file does not have a valid ELF signature",
        )
        .into());
    }
    if (name.ends_with(".tar.gz") || name.ends_with(".tgz")) && !bytes.starts_with(&[0x1f, 0x8b]) {
        return Err(crate::i18n::tr(
            "File cập nhật .tar.gz không có chữ ký GZIP hợp lệ",
            "Update .tar.gz file does not have a valid GZIP signature",
        )
        .into());
    }
    if name.ends_with(".deb") && !bytes.starts_with(b"!<arch>\n") {
        return Err(crate::i18n::tr(
            "File cập nhật .deb không có chữ ký Debian archive hợp lệ",
            "Update .deb file does not have a valid Debian archive signature",
        )
        .into());
    }
    if name.ends_with(".rpm") && !bytes.starts_with(&[0xed, 0xab, 0xee, 0xdb]) {
        return Err(crate::i18n::tr(
            "File cập nhật .rpm không có chữ ký RPM hợp lệ",
            "Update .rpm file does not have a valid RPM signature",
        )
        .into());
    }
    if name.ends_with(".zip") && !bytes.starts_with(b"PK\x03\x04") {
        return Err(crate::i18n::tr(
            "File cập nhật .zip không có chữ ký PKZIP hợp lệ",
            "Update .zip file does not have a valid PKZIP signature",
        )
        .into());
    }
    Ok(())
}

/// Download and validate an asset before any installation destination is touched.
/// The caller supplies a dedicated, cookie-free client and a progress callback.
///
/// # Errors
/// Rejects malformed metadata, HTTP failures, incomplete bodies, resource limits,
/// unsupported executable signatures, and missing or mismatched checksums.
pub async fn download_release(
    client: &reqwest::Client,
    request: &DownloadRequest<'_>,
    mut progress: impl FnMut(u64, u64),
) -> Result<Vec<u8>, String> {
    validate_asset_name(request.asset_name)?;
    let limits = request.limits;
    if limits.min_bytes > limits.max_bytes || limits.max_bytes > usize::MAX as u64 {
        return Err(crate::i18n::tr(
            "Giới hạn dung lượng cập nhật không hợp lệ",
            "Invalid update size limits",
        )
        .into());
    }
    let clean_expected = normalize_required_sha256(request.expected_sha256)?;
    if request
        .expected_size
        .is_some_and(|size| size > limits.max_bytes)
    {
        return Err(crate::i18n::tr(
            "Gói cập nhật vượt giới hạn dung lượng",
            "Update package exceeds size limit",
        )
        .into());
    }
    let transfer = async {
        let mut response = client
            .get(request.url)
            .timeout(limits.timeout)
            .send()
            .await
            .map_err(|e| {
                if crate::i18n::is_english() {
                    format!("Failed to download update package: {e}")
                } else {
                    format!("Tải gói cập nhật thất bại: {e}")
                }
            })?
            .error_for_status()
            .map_err(|e| {
                if crate::i18n::is_english() {
                    format!("Update server returned an error: {e}")
                } else {
                    format!("Máy chủ cập nhật trả về lỗi: {e}")
                }
            })?;
        let length = response.content_length();
        if length.is_some_and(|size| size > limits.max_bytes) {
            return Err(crate::i18n::tr(
                "Gói cập nhật vượt giới hạn dung lượng",
                "Update package exceeds size limit",
            )
            .into());
        }
        if let (Some(expected), Some(actual)) = (request.expected_size, length) {
            if expected != actual {
                return Err(crate::i18n::tr(
                    "Dung lượng gói cập nhật không khớp metadata",
                    "Update package size does not match metadata",
                )
                .into());
            }
        }
        let total = request.expected_size.or(length).unwrap_or(0);
        let mut bytes = Vec::new();
        let mut hasher = Sha256::new();
        let mut last_progress = std::time::Instant::now();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| {
                if crate::i18n::is_english() {
                    format!("Connection interrupted while downloading update: {e}")
                } else {
                    format!("Ngắt kết nối khi đang tải cập nhật: {e}")
                }
            })?
        {
            if (chunk.len() as u64) > limits.max_bytes.saturating_sub(bytes.len() as u64) {
                return Err(crate::i18n::tr(
                    "Gói cập nhật vượt giới hạn dung lượng",
                    "Update package exceeds size limit",
                )
                .into());
            }
            hasher.update(&chunk);
            bytes.extend_from_slice(&chunk);
            if last_progress.elapsed() >= Duration::from_millis(80) {
                progress(bytes.len() as u64, total);
                last_progress = std::time::Instant::now();
            }
        }
        let actual = bytes.len() as u64;
        if actual < limits.min_bytes {
            return Err(crate::i18n::tr(
                "Gói cập nhật tải về quá nhỏ",
                "Downloaded update package is too small",
            )
            .into());
        }
        if length.is_some_and(|size| size != actual)
            || request.expected_size.is_some_and(|size| size != actual)
        {
            return Err(crate::i18n::tr(
                "Gói cập nhật tải về chưa hoàn tất",
                "Update package download was incomplete",
            )
            .into());
        }
        let actual_hash = format!("{:x}", hasher.finalize());
        if !actual_hash.eq_ignore_ascii_case(clean_expected) {
            return Err(crate::i18n::tr(
                "Mã kiểm tra toàn vẹn SHA-256 không khớp",
                "SHA-256 integrity checksum mismatch",
            )
            .into());
        }
        verify_asset_magic(request.asset_name, &bytes)?;
        progress(actual, total.max(actual));
        Ok(bytes)
    };
    tokio::time::timeout(limits.timeout, transfer)
        .await
        .map_err(|_| {
            crate::i18n::tr(
                "Tải gói cập nhật quá thời gian cho phép",
                "Update package download timed out",
            )
            .to_string()
        })?
}

static NEXT_STAGE: AtomicU64 = AtomicU64::new(0);

fn staging_file(destination: &Path) -> Result<(PathBuf, File), String> {
    let parent = destination.parent().ok_or_else(|| {
        crate::i18n::tr(
            "Đường dẫn cập nhật thiếu thư mục",
            "Update destination is missing a parent directory",
        )
        .to_string()
    })?;
    for _ in 0..100 {
        let id = NEXT_STAGE.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!(".ctdo-update-{}-{id}", std::process::id()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(if crate::i18n::is_english() {
                    format!("Failed to create temporary update file: {error}")
                } else {
                    format!("Tạo file cập nhật tạm thất bại: {error}")
                });
            }
        }
    }
    Err(crate::i18n::tr(
        "Không tạo được file cập nhật tạm riêng biệt",
        "Could not create a unique temporary update file",
    )
    .into())
}

fn remove_staging(path: &Path) {
    // Cleanup must not hide the primary download/install failure.
    let _ = fs::remove_file(path);
}

/// Portable installation staged without replacing or launching the running executable.
/// Dropping an uncommitted transaction preserves the original executable.
pub struct DeferredPortableInstall {
    prepared: PreparedInstall,
}

impl DeferredPortableInstall {
    /// Replace the executable and launch only after the caller has joined its worker.
    ///
    /// # Errors
    /// Returns replacement, launch or explicit rollback errors.
    pub fn launch_and_finish(
        self,
        launch: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        self.prepared.finish(launch)
    }

    /// Discard the staged update and preserve the original executable.
    ///
    /// # Errors
    /// Returns a rollback error if replacement happened before cancellation.
    pub fn abort(mut self) -> Result<(), String> {
        self.prepared.rollback()
    }
}

/// Stage validated portable bytes without replacing or launching any executable.
///
/// # Errors
/// Returns filesystem errors while preparing private sibling files.
pub fn stage_portable_release(
    bytes: &[u8],
    destination: &Path,
) -> Result<DeferredPortableInstall, String> {
    Ok(DeferredPortableInstall {
        prepared: prepare_install(bytes, destination, true)?,
    })
}

struct PreparedInstall {
    destination: PathBuf,
    stage: PathBuf,
    backup: Option<PathBuf>,
    moved_running_exe: Option<PathBuf>,
    installed: bool,
    committed: bool,
}

impl PreparedInstall {
    fn finish(mut self, launch: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
        if let Err(first_err) = fs::rename(&self.stage, &self.destination) {
            let can_move_aside = self
                .destination
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
                && self.destination.exists();
            if !can_move_aside {
                return Err(if crate::i18n::is_english() {
                    format!("Failed to replace update target: {first_err}")
                } else {
                    format!("Thay thế gói cập nhật thất bại: {first_err}")
                });
            }
            let old_path = self.destination.with_extension("exe.old");
            let _ = fs::remove_file(&old_path);
            fs::rename(&self.destination, &old_path).map_err(|error| {
                if crate::i18n::is_english() {
                    format!("Failed to replace update target: {error}")
                } else {
                    format!("Thay thế gói cập nhật thất bại: {error}")
                }
            })?;
            if let Err(second_err) = fs::rename(&self.stage, &self.destination) {
                let _ = fs::rename(&old_path, &self.destination);
                return Err(if crate::i18n::is_english() {
                    format!("Failed to replace update target: {second_err}")
                } else {
                    format!("Thay thế gói cập nhật thất bại: {second_err}")
                });
            }
            self.moved_running_exe = Some(old_path);
        }
        self.installed = true;
        if let Err(error) = launch(&self.destination) {
            self.rollback().map_err(|rollback| {
                if crate::i18n::is_english() {
                    format!("Launch failed: {error}; rollback failed: {rollback}")
                } else {
                    format!("Khởi chạy thất bại: {error}; hoàn tác thất bại: {rollback}")
                }
            })?;
            return Err(if crate::i18n::is_english() {
                format!("Launch failed, update rolled back: {error}")
            } else {
                format!("Khởi chạy thất bại, đã hoàn tác cập nhật: {error}")
            });
        }
        self.committed = true;
        Ok(())
    }

    fn rollback(&mut self) -> Result<(), String> {
        if self.installed && !self.committed {
            if let Some(old_exe) = self.moved_running_exe.take() {
                let _ = fs::remove_file(&self.destination);
                fs::rename(&old_exe, &self.destination).map_err(|error| {
                    if crate::i18n::is_english() {
                        format!("Failed to restore previous binary: {error}")
                    } else {
                        format!("Khôi phục gói cập nhật cũ thất bại: {error}")
                    }
                })?;
                self.installed = false;
                return Ok(());
            }
            match &self.backup {
                Some(backup) => fs::rename(backup, &self.destination),
                None => fs::remove_file(&self.destination),
            }
            .map_err(|error| {
                if crate::i18n::is_english() {
                    format!("Failed to restore previous binary: {error}")
                } else {
                    format!("Khôi phục gói cập nhật cũ thất bại: {error}")
                }
            })?;
            self.installed = false;
        }
        Ok(())
    }
}

impl Drop for PreparedInstall {
    fn drop(&mut self) {
        // A retained backup is the recovery source if rollback itself fails.
        if self.rollback().is_err() {
            return;
        }
        remove_staging(&self.stage);
        if let Some(backup) = &self.backup {
            remove_staging(backup);
        }
        if let Some(old_exe) = &self.moved_running_exe {
            remove_staging(old_exe);
        }
    }
}

fn prepare_install(
    bytes: &[u8],
    destination: &Path,
    portable: bool,
) -> Result<PreparedInstall, String> {
    let metadata = match fs::symlink_metadata(destination) {
        Ok(metadata) if metadata.file_type().is_file() => Some(metadata),
        Ok(_) => {
            return Err(crate::i18n::tr(
                "Đích cập nhật không phải file thông thường",
                "Update destination is not a regular file",
            )
            .into());
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && !portable => None,
        Err(error) => {
            return Err(if crate::i18n::is_english() {
                format!("Failed to inspect update destination: {error}")
            } else {
                format!("Đọc đích cập nhật thất bại: {error}")
            });
        }
    };
    let (stage, mut file) = staging_file(destination)?;
    let prepared = (|| {
        file.write_all(bytes)?;
        if portable {
            if let Some(metadata) = &metadata {
                file.set_permissions(metadata.permissions())?;
            }
        }
        file.sync_all()
    })();
    drop(file);
    if let Err(error) = prepared {
        remove_staging(&stage);
        return Err(if crate::i18n::is_english() {
            format!("Failed to write update file: {error}")
        } else {
            format!("Ghi file cập nhật thất bại: {error}")
        });
    }
    let backup = if metadata.is_some() {
        let (path, file) = match staging_file(destination) {
            Ok(value) => value,
            Err(error) => {
                remove_staging(&stage);
                return Err(error);
            }
        };
        drop(file);
        // A private sibling copy keeps the original destination present until atomic replacement.
        if let Err(error) = fs::copy(destination, &path) {
            remove_staging(&stage);
            remove_staging(&path);
            return Err(if crate::i18n::is_english() {
                format!("Failed to back up existing binary before update: {error}")
            } else {
                format!("Sao lưu bản cập nhật cũ thất bại: {error}")
            });
        }
        Some(path)
    } else {
        None
    };
    Ok(PreparedInstall {
        destination: destination.to_path_buf(),
        stage,
        backup,
        moved_running_exe: None,
        installed: false,
        committed: false,
    })
}

/// Atomically install already-validated bytes and invoke the injected launcher.
/// Existing bytes are restored if replacement or launch fails. A rollback failure
/// is returned explicitly and the backup is retained for recovery.
///
/// # Errors
/// Returns filesystem or launcher errors; never falls back to another destination.
pub fn install_release(
    bytes: &[u8],
    target: &InstallTarget,
    launch: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let (destination, portable) = match target {
        InstallTarget::Portable(path) => (path, true),
        InstallTarget::Installer(path) => (path, false),
    };
    prepare_install(bytes, destination, portable)?.finish(launch)
}

/// Metadata parsed from GitHub Releases REST API (`/repos/{owner}/{repo}/releases/latest`)
/// or the static `latest.json` release manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubReleaseMetadata {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_title: String,
    pub release_notes: String,
    pub html_url: String,
    pub download_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_size: u64,
    pub expected_sha256: Option<String>,
    pub published_at: String,
    pub sha256sums_url: Option<String>,
}

fn cmp_prerelease(a: &str, b: &str) -> std::cmp::Ordering {
    let parse_num = |s: &str| -> Option<u64> {
        if !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) {
            s.parse::<u64>().ok()
        } else {
            None
        }
    };
    let mut ai = a.split('.');
    let mut bi = b.split('.');
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(sa), Some(sb)) => {
                let ord = match (parse_num(sa), parse_num(sb)) {
                    (Some(na), Some(nb)) => na.cmp(&nb),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => sa.cmp(sb),
                };
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

fn parse_semver(s: &str) -> ((u64, u64, u64, bool), &str) {
    let trimmed = s.trim().trim_start_matches(['v', 'V']);
    let without_build = trimmed.split_once('+').map_or(trimmed, |(c, _)| c);
    let (core, pre) = without_build
        .split_once('-')
        .map_or((without_build, ""), |(c, p)| (c, p));
    let is_stable = !without_build.contains('-') || pre.is_empty();
    let mut parts = core.split('.').filter_map(|p| p.trim().parse::<u64>().ok());
    (
        (
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            is_stable,
        ),
        pre,
    )
}

/// Compare semantic versions (`"v0.0.4"` > `"0.0.3"`).
pub fn is_newer_semver(remote: &str, current: &str) -> bool {
    let (r_core, r_pre) = parse_semver(remote);
    let (c_core, c_pre) = parse_semver(current);
    match r_core.cmp(&c_core) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => {
            !r_core.3 && cmp_prerelease(r_pre, c_pre) == std::cmp::Ordering::Greater
        }
    }
}

static NEXT_WRITE_PROBE: AtomicU64 = AtomicU64::new(0);

/// Return `true` when `dir` is managed by an Inno Setup uninstaller (`unins000.exe` /
/// `unins001.exe`) or when the current process cannot create new files inside `dir`
/// (such as a protected `Program Files` directory without elevation).
pub fn is_windows_installer_managed_dir(dir: &Path) -> bool {
    if dir.join("unins000.exe").exists() || dir.join("unins001.exe").exists() {
        return true;
    }
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for _ in 0..8 {
        let seq = NEXT_WRITE_PROBE.fetch_add(1, Ordering::Relaxed);
        let probe = dir.join(format!(".ctdozlite_write_probe_{pid}_{nanos}_{seq}"));
        match OpenOptions::new().write(true).create_new(true).open(&probe) {
            Ok(file) => {
                drop(file);
                let _ = fs::remove_file(&probe);
                return false;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return true,
        }
    }
    true
}

/// Return `true` when `name` identifies a Windows installer (`.msi` or a `setup`/`installer`
/// `.exe`) rather than a standalone portable executable.
pub fn is_windows_installer_asset(name: &str) -> bool {
    let n_low = name.to_ascii_lowercase();
    n_low.ends_with(".msi")
        || (n_low.ends_with(".exe") && (n_low.contains("setup") || n_low.contains("installer")))
}

/// Score a release asset filename for a target `(os, arch)` pair using default portable priority.
/// Returns `<= 0` when the asset is incompatible with the platform.
pub fn select_platform_asset_score(name: &str, target_os: &str, target_arch: &str) -> i32 {
    select_platform_asset_score_with_mode(name, target_os, target_arch, false)
}

/// Score a release asset filename for a target `(os, arch)` pair, optionally preferring Windows
/// installer assets (`-setup-` / `-installer-` `.exe` or `.msi`) over standalone portable binaries
/// when updating an Inno Setup or protected `Program Files` installation.
pub fn select_platform_asset_score_with_mode(
    name: &str,
    target_os: &str,
    target_arch: &str,
    prefer_windows_installer: bool,
) -> i32 {
    if !is_safe_release_asset_name(name) {
        return -1;
    }
    let n_low = name.to_ascii_lowercase();
    if n_low.ends_with(".txt")
        || n_low.ends_with(".json")
        || n_low.ends_with(".sig")
        || n_low.ends_with(".asc")
        || n_low.ends_with(".sha256")
    {
        return -1;
    }
    let has_arm64 = n_low.contains("arm64") || n_low.contains("aarch64");
    let has_x64 = n_low.contains("x86_64") || n_low.contains("amd64") || n_low.contains("intel");
    let arch_bonus = match target_arch {
        "aarch64" | "arm64" => {
            if has_x64 && !has_arm64 {
                return 0;
            }
            if has_arm64 { 10 } else { 0 }
        }
        "x86_64" | "amd64" => {
            if has_arm64 && !has_x64 {
                return 0;
            }
            if has_x64 { 10 } else { 0 }
        }
        _ => 0,
    };

    match target_os {
        "windows" => {
            if n_low.contains("macos") || n_low.contains("darwin") || n_low.contains("linux") {
                return 0;
            }
            let is_installer = is_windows_installer_asset(&n_low);
            let base = if prefer_windows_installer {
                if n_low.ends_with(".exe") && is_installer {
                    100
                } else if n_low.ends_with(".msi") {
                    95
                } else if n_low.ends_with(".exe") && n_low.contains("portable") && !is_installer {
                    80
                } else if n_low.ends_with(".exe") {
                    70
                } else if n_low.ends_with(".zip") && n_low.contains("windows") {
                    60
                } else {
                    return 0;
                }
            } else if n_low.ends_with(".exe") && n_low.contains("portable") && !is_installer {
                100
            } else if n_low.ends_with(".exe") && is_installer {
                80
            } else if n_low.ends_with(".exe") {
                70
            } else if n_low.ends_with(".msi") {
                65
            } else if n_low.ends_with(".zip") && n_low.contains("windows") {
                60
            } else {
                return 0;
            };
            (base + arch_bonus).max(0)
        }
        "macos" => {
            if n_low.contains("windows") || n_low.contains("linux") {
                return 0;
            }
            let is_dmg = n_low.ends_with(".dmg");
            let is_mac_tar = (n_low.ends_with(".tar.gz") || n_low.ends_with(".tgz"))
                && (n_low.contains("macos") || n_low.contains("darwin") || n_low.contains("apple"));
            if !is_dmg && !is_mac_tar {
                return 0;
            }
            let fmt_offset = if is_dmg { 0 } else { -15 };
            let base = if ((target_arch == "aarch64" || target_arch == "arm64") && has_arm64)
                || ((target_arch == "x86_64" || target_arch == "amd64") && has_x64)
            {
                110
            } else if !has_arm64 && !has_x64 {
                100
            } else {
                return 0;
            };
            (base + fmt_offset).max(1)
        }
        _ => {
            if n_low.contains("macos")
                || n_low.contains("darwin")
                || n_low.contains("apple")
                || n_low.contains("windows")
                || n_low.contains("win64")
                || n_low.contains("win32")
            {
                return 0;
            }
            let base = if n_low.ends_with(".appimage") {
                90
            } else if n_low.ends_with(".deb") && !n_low.contains("legacy") {
                80
            } else if (n_low.ends_with(".tar.gz") || n_low.ends_with(".tgz"))
                && !n_low.contains("legacy")
            {
                70
            } else if n_low.ends_with(".rpm") {
                60
            } else if n_low.ends_with(".deb") || n_low.ends_with(".tar.gz") {
                45
            } else {
                return 0;
            };
            (base + arch_bonus).max(0)
        }
    }
}

/// Extract a 64-character lowercase SHA-256 hex digest from `SHA256SUMS.txt` content for `asset_name`.
pub fn parse_sha256sums_for_asset(sha256sums_text: &str, asset_name: &str) -> Option<String> {
    for raw_line in sha256sums_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // Support BSD-style `SHA256 (filename) = <hash>`
        if let Some(rest) = line.strip_prefix("SHA256 (").or_else(|| line.strip_prefix("sha256 ("))
        {
            if let Some((fname, hash_part)) = rest.split_once(") =") {
                let clean_fname = fname
                    .trim()
                    .trim_start_matches('*')
                    .trim_start_matches("./");
                let base_fname = clean_fname.rsplit(['/', '\\']).next().unwrap_or(clean_fname);
                let hash = hash_part
                    .trim()
                    .strip_prefix("sha256:")
                    .unwrap_or(hash_part.trim());
                if (clean_fname == asset_name || base_fname == asset_name)
                    && hash.len() == 64
                    && hash.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Some(hash.to_ascii_lowercase());
                }
            }
        }
        let mut parts = line.split_whitespace();
        let Some(raw_hash) = parts.next() else { continue };
        let Some(fname) = parts.next() else { continue };
        let hash = raw_hash.strip_prefix("sha256:").unwrap_or(raw_hash);
        let clean_fname = fname
            .trim_matches(['`', '"', '\''])
            .trim_start_matches('*')
            .trim_start_matches("./");
        let base_fname = clean_fname.rsplit(['/', '\\']).next().unwrap_or(clean_fname);
        if (clean_fname == asset_name || base_fname == asset_name)
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Parse either a GitHub Releases API JSON object (`/releases/latest`) or a `latest.json`
/// manifest object into [`GitHubReleaseMetadata`] using default portable asset scoring.
pub fn parse_github_release_value(
    rel: &serde_json::Value,
    current_ver: &str,
    repo_slug: &str,
    target_os: &str,
    target_arch: &str,
) -> GitHubReleaseMetadata {
    parse_github_release_value_for_install_mode(
        rel,
        current_ver,
        repo_slug,
        target_os,
        target_arch,
        false,
    )
}

/// Parse either a GitHub Releases API JSON object (`/releases/latest`) or a `latest.json`
/// manifest object into [`GitHubReleaseMetadata`], selecting `-setup-` installer assets on
/// Windows when `prefer_windows_installer` is `true`.
pub fn parse_github_release_value_for_install_mode(
    rel: &serde_json::Value,
    current_ver: &str,
    repo_slug: &str,
    target_os: &str,
    target_arch: &str,
    prefer_windows_installer: bool,
) -> GitHubReleaseMetadata {
    let raw_tag = rel
        .get("tag_name")
        .or_else(|| rel.get("version"))
        .and_then(|v| v.as_str())
        .unwrap_or(current_ver);
    let latest_ver = raw_tag.trim().trim_start_matches(['v', 'V']).to_string();
    let has_update = is_newer_semver(&latest_ver, current_ver);

    let release_title = rel
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("ctdozlite v{latest_ver}"));

    let release_notes = rel
        .get("body")
        .or_else(|| rel.get("notes"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let html_url = rel
        .get("html_url")
        .or_else(|| rel.get("release_url"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("https://github.com/{repo_slug}/releases/tag/v{latest_ver}"));

    let published_at = rel
        .get("published_at")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .split('T')
        .next()
        .unwrap_or("")
        .to_string();

    let mut best_url: Option<String> = None;
    let mut best_name: Option<String> = None;
    let mut best_size: u64 = 0;
    let mut best_sha256: Option<String> = None;
    let mut best_score: i32 = 0;
    let mut sha256sums_url: Option<String> = None;

    if let Some(assets) = rel.get("assets").and_then(|v| v.as_array()) {
        for a in assets {
            let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let dl = a
                .get("browser_download_url")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let sz = a.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
            if name.eq_ignore_ascii_case("SHA256SUMS.txt") && !dl.is_empty() {
                sha256sums_url = Some(dl.to_string());
                continue;
            }
            if !is_safe_release_asset_name(name) || dl.is_empty() {
                continue;
            }
            let score = select_platform_asset_score_with_mode(
                name,
                target_os,
                target_arch,
                prefer_windows_installer,
            );
            if score > best_score {
                best_score = score;
                best_url = Some(dl.to_string());
                best_name = Some(name.to_string());
                best_size = sz;
                // Extract SHA-256 from `latest.json` (`sha256`) or GitHub API asset (`digest: "sha256:..."`)
                best_sha256 = a
                    .get("sha256")
                    .and_then(|v| v.as_str())
                    .or_else(|| {
                        a.get("digest")
                            .and_then(|v| v.as_str())
                            .and_then(|d| d.strip_prefix("sha256:"))
                    })
                    .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
                    .map(|h| h.to_ascii_lowercase());
            }
        }
    }

    // Legacy single-asset `latest.json` fallback when `assets` array is absent
    if best_url.is_none() && rel.get("assets").is_none() {
        let fallback_name = match target_os {
            "windows" => {
                if prefer_windows_installer {
                    format!("ctdozlite-{latest_ver}-setup-windows-x86_64.exe")
                } else {
                    format!("ctdozlite-{latest_ver}-portable-windows-x86_64.exe")
                }
            }
            "macos" => match target_arch {
                "aarch64" => format!("ctdozlite-{latest_ver}-macos-arm64.dmg"),
                "x86_64" => format!("ctdozlite-{latest_ver}-macos-x86_64.dmg"),
                _ => format!("ctdozlite-{latest_ver}-macos.dmg"),
            },
            _ => format!("ctdozlite-{latest_ver}-x86_64.AppImage"),
        };
        if is_safe_release_asset_name(&fallback_name) {
            best_url = Some(format!(
                "https://github.com/{repo_slug}/releases/download/v{latest_ver}/{fallback_name}"
            ));
            best_name = Some(fallback_name);
            best_sha256 = rel
                .get("sha256")
                .and_then(|v| v.as_str())
                .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(|h| h.to_ascii_lowercase());
        }
    }

    if best_sha256.is_none() {
        if let Some(ref name) = best_name {
            best_sha256 = parse_sha256sums_for_asset(&release_notes, name);
        }
    }

    GitHubReleaseMetadata {
        current_version: current_ver.to_string(),
        latest_version: latest_ver,
        has_update,
        release_title,
        release_notes,
        html_url,
        download_url: best_url,
        asset_name: best_name,
        asset_size: best_size,
        expected_sha256: best_sha256,
        published_at,
        sha256sums_url,
    }
}

/// Build [`GitHubReleaseMetadata`] from a GitHub `/tags` JSON array when the repository is
/// reachable but has no published GitHub Releases yet.
pub fn parse_github_tags_fallback(
    tags: &serde_json::Value,
    current_ver: &str,
    repo_slug: &str,
) -> GitHubReleaseMetadata {
    let mut best_ver = current_ver.trim().trim_start_matches(['v', 'V']).to_string();
    let mut best_raw_tag: Option<String> = None;
    if let Some(arr) = tags.as_array() {
        for item in arr {
            let Some(name) = item.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            let clean = name.trim().trim_start_matches(['v', 'V']);
            if clean.is_empty() || !clean.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                continue;
            }
            if best_raw_tag.is_none() || is_newer_semver(clean, &best_ver) {
                best_ver = clean.to_string();
                best_raw_tag = Some(name.trim().to_string());
            }
        }
    }
    let has_update = is_newer_semver(&best_ver, current_ver);
    let html_url = match best_raw_tag {
        Some(tag) => format!("https://github.com/{repo_slug}/releases/tag/{tag}"),
        None => format!("https://github.com/{repo_slug}/releases"),
    };
    GitHubReleaseMetadata {
        current_version: current_ver.to_string(),
        latest_version: best_ver.clone(),
        has_update,
        release_title: format!("ctdozlite v{best_ver}"),
        release_notes: String::new(),
        html_url,
        download_url: None,
        asset_name: None,
        asset_size: 0,
        expected_sha256: None,
        published_at: String::new(),
        sha256sums_url: None,
    }
}

/// Verify that a release asset download URL uses HTTPS and points only to the
/// pinned GitHub repository's release downloads or GitHub's release asset CDNs.
pub fn is_trusted_release_download_url(url: &str, repo_slug: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.chars().any(char::is_control) || trimmed.chars().any(char::is_whitespace) {
        return false;
    }
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return false;
    }
    let after_authority = &rest[authority.len()..];
    let path_only = after_authority.split(['?', '#']).next().unwrap_or("");
    if path_only.split('/').any(|seg| seg == "..") {
        return false;
    }
    let slug_lower = repo_slug.trim().to_ascii_lowercase();
    if slug_lower.is_empty() {
        return false;
    }
    let rest_lower = rest.to_ascii_lowercase();
    let github_prefix = format!("github.com/{slug_lower}/releases/download/");
    rest_lower.starts_with(&github_prefix)
        || rest_lower.starts_with("objects.githubusercontent.com/")
        || rest_lower.starts_with("release-assets.githubusercontent.com/")
}

/// Dispatch a non-blocking native OS desktop notification announcing a new GitHub release.
pub fn notify_os_new_update(latest_version: &str, current_version: &str, release_title: &str) {
    let en = crate::i18n::is_english();
    let title = if en {
        format!("ctdozlite — Update available v{latest_version}")
    } else {
        format!("ctdozlite — Có bản cập nhật mới v{latest_version}")
    };
    let body = if release_title.trim().is_empty() {
        if en {
            format!("New version v{latest_version} is available on GitHub (current: v{current_version}). Open the app to update automatically.")
        } else {
            format!("Phiên bản mới v{latest_version} đã sẵn sàng trên GitHub (hiện tại: v{current_version}). Mở ứng dụng để cập nhật tự động.")
        }
    } else if en {
        format!("{release_title} is ready on GitHub (current: v{current_version}). Open the app to update now!")
    } else {
        format!("{release_title} đã sẵn sàng trên GitHub (hiện tại: v{current_version}). Mở ứng dụng để cập nhật ngay!")
    };

    crate::os_notify::notify_update(&title, &body);
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLUG: &str = "chaunguyenminh2007-hcmut/ctdozlite";

    #[test]
    fn trusted_release_download_urls_accept_pinned_github_and_cdns() {
        assert!(is_trusted_release_download_url(
            "https://github.com/chaunguyenminh2007-hcmut/ctdozlite/releases/download/v0.1.5/ctdozlite.exe",
            SLUG,
        ));
        assert!(is_trusted_release_download_url(
            "  https://GITHUB.COM/ChauNguyenMinh2007-HCMUT/ctdozlite/releases/download/v0.1.5/ctdozlite.exe  ",
            SLUG,
        ));
        assert!(is_trusted_release_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset-2e65be/123?X-Amz-Signature=abc",
            SLUG,
        ));
        assert!(is_trusted_release_download_url(
            "https://release-assets.githubusercontent.com/github-production-release-asset/123/456?token=xyz",
            SLUG,
        ));
    }

    #[test]
    fn trusted_release_download_urls_reject_untrusted_schemes_hosts_and_traversal() {
        assert!(!is_trusted_release_download_url(
            "http://github.com/chaunguyenminh2007-hcmut/ctdozlite/releases/download/v0.1.5/ctdozlite.exe",
            SLUG,
        ));
        assert!(!is_trusted_release_download_url(
            "https://github.com/ctdoteam1110/ctdozlite/releases/download/v0.1.5/ctdozlite.exe",
            SLUG,
        ));
        assert!(!is_trusted_release_download_url(
            "https://evil.example/github.com/chaunguyenminh2007-hcmut/ctdozlite/releases/download/v0.1.5/a.exe",
            SLUG,
        ));
        assert!(!is_trusted_release_download_url(
            "https://evil.com@objects.githubusercontent.com/asset.exe",
            SLUG,
        ));
        assert!(!is_trusted_release_download_url(
            "https://github.com/chaunguyenminh2007-hcmut/ctdozlite/releases/download/v0.1.5/../../other/repo/a.exe",
            SLUG,
        ));
        assert!(!is_trusted_release_download_url(
            "https://objects.githubusercontent.com/asset\n.exe",
            SLUG,
        ));
        assert!(!is_trusted_release_download_url(
            "https://objects.githubusercontent.com/asset .exe",
            SLUG,
        ));
        assert!(!is_trusted_release_download_url("https:///path", SLUG));
        assert!(!is_trusted_release_download_url("", SLUG));
    }

    #[test]
    fn semver_build_metadata_and_cross_arch_asset_scoring_are_strict() {
        assert!(!is_newer_semver("0.1.5", "0.1.5+build-2026"));
        assert!(!is_newer_semver("0.1.5+build-2026", "0.1.5"));
        assert!(is_newer_semver("0.1.5", "0.1.5-rc.1"));
        assert!(is_newer_semver("0.1.5-rc.2", "0.1.5-rc.1"));
        assert!(is_newer_semver("0.1.5-beta.10", "0.1.5-beta.2"));
        assert!(!is_newer_semver("0.1.5-rc.1", "0.1.5-rc.2"));

        assert_eq!(
            select_platform_asset_score("ctdozlite-0.1.5-windows-arm64.exe", "windows", "x86_64"),
            0
        );
        assert_eq!(
            select_platform_asset_score("ctdozlite-0.1.5-macos-arm64.dmg", "macos", "x86_64"),
            0
        );
        assert_eq!(
            select_platform_asset_score("ctdozlite-macos-arm64.dmg", "macos", "riscv64"),
            0
        );
        assert_eq!(
            select_platform_asset_score("ctdozlite-0.1.5-aarch64.AppImage", "linux", "x86_64"),
            0
        );
        assert_eq!(
            select_platform_asset_score("ctdozlite-0.1.5-macos-x86_64.dmg", "macos", "aarch64"),
            0
        );
    }

    #[test]
    fn windows_installer_asset_classification_matches_scoring() {
        for installer in [
            "ctdozlite-0.1.5-setup.exe",
            "ctdozlite-0.1.5-installer.exe",
            "CTDOZLITE-Setup-x86_64.EXE",
            "ctdozlite-Installer-x86_64.exe",
            "ctdozlite-portable-installer.exe",
            "ctdozlite-0.1.5-x86_64.msi",
        ] {
            assert!(
                is_windows_installer_asset(installer),
                "{installer} must be classified as an installer"
            );
        }
        for non_installer in [
            "ctdozlite.exe",
            "ctdozlite-0.1.5-portable-windows-x86_64.exe",
            "ctdozlite-0.1.5-windows-x86_64.exe",
            "ctdozlite-0.1.5-x86_64.AppImage",
            "ctdozlite-setup.zip",
            "ctdozlite-installer.txt",
        ] {
            assert!(
                !is_windows_installer_asset(non_installer),
                "{non_installer} must not be classified as a Windows installer"
            );
        }
        assert_eq!(
            select_platform_asset_score("ctdozlite-0.1.5-installer-x86_64.exe", "windows", "x86_64"),
            90
        );
        assert_eq!(
            select_platform_asset_score("ctdozlite-0.1.5-setup-x86_64.exe", "windows", "x86_64"),
            90
        );
        assert_eq!(
            select_platform_asset_score("ctdozlite-portable-installer.exe", "windows", "x86_64"),
            80
        );
        assert_eq!(
            select_platform_asset_score("ctdozlite-0.1.5-portable-x86_64.exe", "windows", "x86_64"),
            110
        );
    }

    #[test]
    fn windows_installer_managed_dir_detects_unins_and_unwritable_dirs() {
        let dir = std::env::temp_dir().join(format!(
            "ctdozlite_managed_dir_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&dir);
        assert!(
            is_windows_installer_managed_dir(&dir),
            "missing/unwritable directory must fail write probe and be treated as protected"
        );

        fs::create_dir_all(&dir).unwrap();
        assert!(
            !is_windows_installer_managed_dir(&dir),
            "writable portable directory without unins000.exe must return false"
        );
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            0,
            "write probe must clean up its temporary file immediately"
        );

        let unins0 = dir.join("unins000.exe");
        fs::write(&unins0, b"MZ").unwrap();
        assert!(
            is_windows_installer_managed_dir(&dir),
            "directory containing unins000.exe must be detected as installer-managed"
        );
        fs::remove_file(&unins0).unwrap();

        let unins1 = dir.join("unins001.exe");
        fs::write(&unins1, b"MZ").unwrap();
        assert!(
            is_windows_installer_managed_dir(&dir),
            "directory containing unins001.exe must be detected as installer-managed"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_mode_prefers_windows_setup_installer_when_requested() {
        let portable = "ctdozlite-0.1.6-portable-windows-x86_64.exe";
        let setup = "ctdozlite-0.1.6-setup-windows-x86_64.exe";
        assert!(
            select_platform_asset_score_with_mode(setup, "windows", "x86_64", true)
                > select_platform_asset_score_with_mode(portable, "windows", "x86_64", true)
        );
        assert!(
            select_platform_asset_score_with_mode(portable, "windows", "x86_64", false)
                > select_platform_asset_score_with_mode(setup, "windows", "x86_64", false)
        );

        let portable_sha = "a".repeat(64);
        let setup_sha = "b".repeat(64);
        let rel = serde_json::json!({
            "tag_name": "v0.1.6",
            "name": "ctdozlite v0.1.6",
            "body": format!("{portable_sha}  {portable}\n{setup_sha}  {setup}"),
            "assets": [
                {
                    "name": portable,
                    "browser_download_url": format!("https://github.com/{SLUG}/releases/download/v0.1.6/{portable}"),
                    "size": 12_000_000
                },
                {
                    "name": setup,
                    "browser_download_url": format!("https://github.com/{SLUG}/releases/download/v0.1.6/{setup}"),
                    "size": 14_000_000
                }
            ]
        });

        let meta_installer = parse_github_release_value_for_install_mode(
            &rel, "0.1.5", SLUG, "windows", "x86_64", true,
        );
        assert_eq!(meta_installer.asset_name.as_deref(), Some(setup));
        assert_eq!(
            meta_installer.expected_sha256.as_deref(),
            Some(setup_sha.as_str())
        );

        let meta_portable = parse_github_release_value_for_install_mode(
            &rel, "0.1.5", SLUG, "windows", "x86_64", false,
        );
        assert_eq!(meta_portable.asset_name.as_deref(), Some(portable));
        assert_eq!(
            meta_portable.expected_sha256.as_deref(),
            Some(portable_sha.as_str())
        );
        assert_eq!(
            parse_github_release_value(&rel, "0.1.5", SLUG, "windows", "x86_64"),
            meta_portable
        );
    }

    #[test]
    fn release_asset_name_rejects_traversal_and_accepts_normal_basenames() {
        let too_long = "a".repeat(256);
        let max_len = "a".repeat(255);
        for unsafe_name in [
            "",
            ".",
            "..",
            " ctdozlite.exe",
            "ctdozlite.exe ",
            "../../evil-setup.exe",
            "..\\evil.exe",
            "C:\\Windows\\Temp\\evil-setup.exe",
            "C:evil.exe",
            "/tmp/evil.dmg",
            "sub/ctdozlite-setup.exe",
            "ctdozlite\0.exe",
            "ctdozlite\n.exe",
            too_long.as_str(),
        ] {
            assert!(
                !is_safe_release_asset_name(unsafe_name),
                "expected unsafe asset name to be rejected: {unsafe_name:?}"
            );
            assert_eq!(
                select_platform_asset_score_with_mode(unsafe_name, "windows", "x86_64", true),
                -1,
                "unsafe asset name must score -1: {unsafe_name:?}"
            );
            assert_eq!(
                select_platform_asset_score_with_mode(unsafe_name, "macos", "aarch64", false),
                -1,
                "unsafe asset name must score -1 on macOS: {unsafe_name:?}"
            );
        }

        for safe_name in [
            "ctdozlite-0.1.6-setup-windows-x86_64.exe",
            "ctdozlite-0.1.6-portable-windows-x86_64.exe",
            "ctdozlite-0.1.6-macos-arm64.dmg",
            "ctdozlite-0.1.6-x86_64.AppImage",
            "ctdozlite-0.1.6-linux-x86_64.tar.gz",
            max_len.as_str(),
        ] {
            assert!(
                is_safe_release_asset_name(safe_name),
                "expected normal asset name to pass: {safe_name:?}"
            );
        }

        let safe_exe = "ctdozlite-0.1.6-windows-x86_64.exe";
        let rel = serde_json::json!({
            "tag_name": "v0.1.6",
            "assets": [
                {
                    "name": "../../evil-setup.exe",
                    "browser_download_url": format!("https://github.com/{SLUG}/releases/download/v0.1.6/evil-setup.exe"),
                    "size": 10_000_000
                },
                {
                    "name": "..\\evil.exe",
                    "browser_download_url": format!("https://github.com/{SLUG}/releases/download/v0.1.6/evil.exe"),
                    "size": 10_000_000
                },
                {
                    "name": "C:\\Windows\\Temp\\evil-setup.exe",
                    "browser_download_url": format!("https://github.com/{SLUG}/releases/download/v0.1.6/evil-abs.exe"),
                    "size": 10_000_000
                },
                {
                    "name": "/tmp/evil.dmg",
                    "browser_download_url": format!("https://github.com/{SLUG}/releases/download/v0.1.6/evil.dmg"),
                    "size": 10_000_000
                },
                {
                    "name": "sub/ctdozlite-setup.exe",
                    "browser_download_url": format!("https://github.com/{SLUG}/releases/download/v0.1.6/sub.exe"),
                    "size": 10_000_000
                },
                {
                    "name": "ctdozlite\0.exe",
                    "browser_download_url": format!("https://github.com/{SLUG}/releases/download/v0.1.6/nul.exe"),
                    "size": 10_000_000
                },
                {
                    "name": safe_exe,
                    "browser_download_url": format!("https://github.com/{SLUG}/releases/download/v0.1.6/{safe_exe}"),
                    "size": 11_000_000
                }
            ]
        });

        let parsed = parse_github_release_value_for_install_mode(
            &rel, "0.1.5", SLUG, "windows", "x86_64", true,
        );
        assert_eq!(parsed.asset_name.as_deref(), Some(safe_exe));

        let all_unsafe_rel = serde_json::json!({
            "tag_name": "v0.1.6",
            "assets": [
                {
                    "name": "../../evil-setup.exe",
                    "browser_download_url": format!("https://github.com/{SLUG}/releases/download/v0.1.6/evil-setup.exe"),
                    "size": 10_000_000
                },
                {
                    "name": "/tmp/evil.dmg",
                    "browser_download_url": format!("https://github.com/{SLUG}/releases/download/v0.1.6/evil.dmg"),
                    "size": 10_000_000
                }
            ]
        });
        let parsed_empty = parse_github_release_value_for_install_mode(
            &all_unsafe_rel, "0.1.5", SLUG, "windows", "x86_64", true,
        );
        assert!(parsed_empty.asset_name.is_none());
        assert!(parsed_empty.download_url.is_none());
    }
}
