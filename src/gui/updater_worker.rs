//! Background GitHub Releases update discovery and application worker helpers.

use std::time::Duration;

use eframe::egui;

use super::{GuiEvent, GuiTx, UpdateCheckResult};

const GITHUB_REPO: &str = "chaunguyenminh2007-hcmut/ctdozlite";
const MAX_RELEASE_REDIRECT_HOPS: usize = 5;
const MAX_RELEASE_JSON_BYTES: usize = 2 * 1024 * 1024;
const MAX_SHA256SUMS_BYTES: usize = 256 * 1024;

fn is_allowed_github_release_redirect(url: &str) -> bool {
    crate::updater::is_trusted_release_download_url(url, GITHUB_REPO)
}

fn github_release_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() > MAX_RELEASE_REDIRECT_HOPS {
            attempt.error("too many release redirects")
        } else if is_allowed_github_release_redirect(attempt.url().as_str()) {
            attempt.follow()
        } else {
            attempt.error("untrusted release redirect target")
        }
    })
}

async fn read_bounded_json(resp: reqwest::Response, max_bytes: usize) -> Option<serde_json::Value> {
    let raw = crate::media_resources::read_bounded_response(resp, max_bytes)
        .await
        .ok()?;
    serde_json::from_slice::<serde_json::Value>(&raw).ok()
}

/// Fetch the latest release metadata for `ctdozlite` from GitHub Releases API (bounded to 2 MiB
/// per JSON response), falling back to the release list and static `latest.json` manifest.
pub(crate) async fn fetch_github_latest_release() -> Result<UpdateCheckResult, String> {
    let current_ver = env!("CARGO_PKG_VERSION").to_string();
    let client = reqwest::Client::builder()
        .user_agent(format!("ctdozlite/{current_ver}"))
        .timeout(Duration::from_secs(12))
        .redirect(github_release_redirect_policy())
        .build()
        .map_err(|e| {
            if crate::i18n::is_english() {
                format!("Failed to initialize HTTP client: {e}")
            } else {
                format!("Khởi tạo HTTP client thất bại: {e}")
            }
        })?;

    let latest_url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    let mut rel_json: Option<serde_json::Value> = None;
    let mut github_api_reachable_empty = false;
    let mut last_http_status: Option<u16> = None;
    let mut last_net_err: Option<String> = None;

    match client
        .get(&latest_url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
    {
        Ok(resp) => {
            let st = resp.status();
            if st.is_success() {
                if let Some(v) = read_bounded_json(resp, MAX_RELEASE_JSON_BYTES).await {
                    rel_json = Some(v);
                }
            } else {
                last_http_status = Some(st.as_u16());
            }
        }
        Err(e) => last_net_err = Some(e.to_string()),
    }

    if rel_json.is_none() {
        let list_url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases?per_page=5");
        match client
            .get(&list_url)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
        {
            Ok(resp) => {
                let st = resp.status();
                if st.is_success() {
                    if let Some(arr) = read_bounded_json(resp, MAX_RELEASE_JSON_BYTES).await {
                        if let Some(items) = arr.as_array() {
                            if items.is_empty() {
                                github_api_reachable_empty = true;
                            } else if let Some(first) = items
                                .iter()
                                .find(|r| {
                                    !r.get("draft").and_then(|v| v.as_bool()).unwrap_or(false)
                                })
                                .or_else(|| items.first())
                                .cloned()
                            {
                                rel_json = Some(first);
                            }
                        }
                    }
                } else {
                    last_http_status = Some(st.as_u16());
                }
            }
            Err(e) => last_net_err = Some(e.to_string()),
        }
    }

    if rel_json.is_none() {
        let cdn_manifest_url =
            format!("https://github.com/{GITHUB_REPO}/releases/latest/download/latest.json");
        if let Ok(resp) = client.get(&cdn_manifest_url).send().await {
            if resp.status().is_success() {
                if let Some(manifest) = read_bounded_json(resp, MAX_RELEASE_JSON_BYTES).await {
                    rel_json = Some(manifest);
                }
            }
        }
    }

    if rel_json.is_none() && github_api_reachable_empty {
        let tags_url = format!("https://api.github.com/repos/{GITHUB_REPO}/tags?per_page=10");
        let tags_json = match client
            .get(&tags_url)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                read_bounded_json(resp, MAX_RELEASE_JSON_BYTES)
                    .await
                    .unwrap_or_else(|| serde_json::json!([]))
            }
            _ => serde_json::json!([]),
        };
        let meta =
            crate::updater::parse_github_tags_fallback(&tags_json, &current_ver, GITHUB_REPO);
        return Ok(UpdateCheckResult {
            current_version: meta.current_version,
            latest_version: meta.latest_version,
            has_update: meta.has_update,
            release_title: meta.release_title,
            release_notes: meta.release_notes,
            html_url: meta.html_url,
            download_url: meta.download_url,
            asset_name: meta.asset_name,
            asset_size: meta.asset_size,
            expected_sha256: meta.expected_sha256,
            published_at: meta.published_at,
        });
    }

    let Some(rel) = rel_json else {
        if last_http_status == Some(403) {
            return Err(crate::i18n::tr(
                "GitHub API tạm giới hạn tần suất (HTTP 403) — hãy thử lại sau ít phút",
                "GitHub API rate limit exceeded (HTTP 403) — please retry in a few minutes",
            )
            .into());
        }
        if let Some(code) = last_http_status {
            return Err(if crate::i18n::is_english() {
                format!("GitHub Releases API returned HTTP {code}")
            } else {
                format!("GitHub Releases API trả về mã HTTP {code}")
            });
        }
        if let Some(err) = last_net_err {
            return Err(if crate::i18n::is_english() {
                format!("Could not reach GitHub Releases API server ({err})")
            } else {
                format!("Không truy cập được máy chủ GitHub Releases API ({err})")
            });
        }
        return Err(crate::i18n::tr(
            "Không truy cập được máy chủ GitHub Releases API",
            "Could not reach GitHub Releases API server",
        )
        .into());
    };

    let prefer_installer = cfg!(target_os = "windows")
        && std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(crate::updater::is_windows_installer_managed_dir))
            .unwrap_or(false);

    let mut meta = crate::updater::parse_github_release_value_for_install_mode(
        &rel,
        &current_ver,
        GITHUB_REPO,
        std::env::consts::OS,
        std::env::consts::ARCH,
        prefer_installer,
    );

    if meta.expected_sha256.is_none() {
        if let (Some(ref s_url), Some(ref b_name)) = (&meta.sha256sums_url, &meta.asset_name) {
            if crate::updater::is_trusted_release_download_url(s_url, GITHUB_REPO) {
                if let Ok(resp) = client.get(s_url).send().await {
                    if resp.status().is_success() {
                        if let Ok(raw) = crate::media_resources::read_bounded_response(
                            resp,
                            MAX_SHA256SUMS_BYTES,
                        )
                        .await
                        {
                            if let Ok(txt) = String::from_utf8(raw) {
                                meta.expected_sha256 =
                                    crate::updater::parse_sha256sums_for_asset(&txt, b_name);
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(UpdateCheckResult {
        current_version: meta.current_version,
        latest_version: meta.latest_version,
        has_update: meta.has_update,
        release_title: meta.release_title,
        release_notes: meta.release_notes,
        html_url: meta.html_url,
        download_url: meta.download_url,
        asset_name: meta.asset_name,
        asset_size: meta.asset_size,
        expected_sha256: meta.expected_sha256,
        published_at: meta.published_at,
    })
}

/// Reject portable in-place updates when the running Windows executable resides inside an
/// Inno Setup or write-protected system folder (`Program Files`).
#[cfg(any(target_os = "windows", test))]
fn ensure_windows_portable_dir_writable(exe_path: &std::path::Path) -> Result<(), String> {
    if exe_path
        .parent()
        .is_some_and(crate::updater::is_windows_installer_managed_dir)
    {
        return Err(crate::i18n::tr(
            "Ứng dụng đang cài trong thư mục được bảo vệ (Program Files / bộ cài đặt) — cần dùng gói cài đặt (-setup-.exe) để cập nhật.",
            "This installation is in a protected or installer-managed folder (Program Files) and requires the -setup- installer package to update.",
        )
        .to_string());
    }
    Ok(())
}

/// Replace a Windows portable executable in place via [`crate::updater::stage_portable_release`]
/// without falling back to `Downloads`.
#[cfg(any(target_os = "windows", test))]
fn replace_windows_portable_exe(
    exe_path: &std::path::Path,
    bytes: &[u8],
    launch: impl FnOnce(&std::path::Path) -> Result<(), String>,
) -> Result<bool, String> {
    let staged: crate::updater::DeferredPortableInstall =
        crate::updater::stage_portable_release(bytes, exe_path).map_err(|err| {
            if crate::i18n::is_english() {
                format!(
                    "Cannot replace application file ({}) — check folder write permissions: {err}",
                    exe_path.display()
                )
            } else {
                format!(
                    "Không thể thay thế tệp ứng dụng ({}) — kiểm tra quyền ghi thư mục: {err}",
                    exe_path.display()
                )
            }
        })?;
    staged.launch_and_finish(launch)?;
    Ok(true)
}

#[cfg(target_os = "windows")]
fn launch_windows_installer(installer_path: &std::path::Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut std::ffi::c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }

    let op: Vec<u16> = "open\0".encode_utf16().collect();
    let mut wide_file: Vec<u16> = installer_path.as_os_str().encode_wide().collect();
    wide_file.push(0);
    /* SAFETY: `op` and `wide_file` are NUL-terminated UTF-16 buffers kept alive across the
     * synchronous `ShellExecuteW` call; `ShellExecuteW` does not retain pointers after return. */
    let rc = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            wide_file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    if rc > 32 {
        Ok(())
    } else if crate::i18n::is_english() {
        Err(format!(
            "Failed to launch Windows installer (ShellExecute code {rc})"
        ))
    } else {
        Err(format!(
            "Không mở được bộ cài đặt Windows (mã ShellExecute {rc})"
        ))
    }
}

/// Stream-download the release asset from GitHub Releases with real-time progress reporting,
/// verify binary integrity (PE/ELF magic + SHA-256 checksum when provided) via [`crate::updater`],
/// and atomically replace the running executable in-place with automatic rollback on failure.
pub(crate) async fn apply_github_release_update(
    download_url: &str,
    asset_name: &str,
    target_version: &str,
    expected_sha256: Option<&str>,
    gui_tx: &GuiTx,
    ctx: &egui::Context,
) -> Result<bool, String> {
    if !crate::updater::is_trusted_release_download_url(download_url, GITHUB_REPO) {
        return Err(crate::i18n::tr(
            "URL tải bản cập nhật không thuộc nguồn GitHub HTTPS tin cậy",
            "Update download URL does not belong to a trusted GitHub HTTPS source",
        )
        .into());
    }
    if !crate::updater::is_safe_release_asset_name(asset_name) {
        return Err(crate::i18n::tr(
            "Tên gói cập nhật không hợp lệ",
            "Invalid update package filename",
        )
        .into());
    }

    let name_low = asset_name.to_ascii_lowercase();
    let is_portable_bin = (cfg!(target_os = "windows")
        && name_low.ends_with(".exe")
        && !crate::updater::is_windows_installer_asset(asset_name))
        || (cfg!(target_os = "linux") && name_low.ends_with(".appimage"));

    #[cfg(target_os = "windows")]
    if is_portable_bin {
        let exe_check = std::env::current_exe().map_err(|e| {
            if crate::i18n::is_english() {
                format!("Could not determine application path for in-place update: {e}")
            } else {
                format!("Không xác định được đường dẫn ứng dụng để cập nhật tại chỗ: {e}")
            }
        })?;
        ensure_windows_portable_dir_writable(&exe_check)?;
    }

    let client = reqwest::Client::builder()
        .user_agent(format!("ctdozlite/{target_version}"))
        .timeout(Duration::from_secs(240))
        .redirect(github_release_redirect_policy())
        .build()
        .map_err(|e| {
            if crate::i18n::is_english() {
                format!("Failed to initialize HTTP client: {e}")
            } else {
                format!("Khởi tạo HTTP client thất bại: {e}")
            }
        })?;

    let req = crate::updater::DownloadRequest {
        url: download_url,
        asset_name,
        expected_sha256,
        expected_size: None,
        limits: crate::updater::DownloadLimits::default(),
    };

    let bytes = crate::updater::download_release(&client, &req, |downloaded, total| {
        let _ = gui_tx.send(GuiEvent::UpdateDownloadProgress { downloaded, total });
        ctx.request_repaint();
    })
    .await?;

    if is_portable_bin {
        let exe_path = std::env::current_exe().map(|exe| {
            if cfg!(target_os = "linux") {
                crate::updater::portable_install_path(
                    exe,
                    std::env::var_os("APPIMAGE"),
                    std::env::var_os("APPDIR"),
                )
            } else {
                exe
            }
        });
        #[cfg(target_os = "windows")]
        {
            let exe_path = exe_path.map_err(|e| {
                if crate::i18n::is_english() {
                    format!("Could not determine application path for in-place update: {e}")
                } else {
                    format!("Không xác định được đường dẫn ứng dụng để cập nhật tại chỗ: {e}")
                }
            })?;
            ensure_windows_portable_dir_writable(&exe_path)?;
            return replace_windows_portable_exe(&exe_path, &bytes, |path| {
                let released_lock_dir = crate::single_instance::release_active_guard();
                let args: Vec<String> = std::env::args().skip(1).collect();
                match std::process::Command::new(path)
                    .args(&args)
                    .env(crate::single_instance::UPDATE_RESTART_ENV, "1")
                    .spawn()
                {
                    Ok(_) => Ok(()),
                    Err(spawn_err) => {
                        if let Some(dir) = released_lock_dir.as_deref() {
                            let _ = crate::single_instance::reacquire_active_guard(dir);
                        }
                        Err(spawn_err.to_string())
                    }
                }
            });
        }
        #[cfg(not(target_os = "windows"))]
        if let Ok(exe_path) = exe_path {
            let args: Vec<String> = std::env::args().skip(1).collect();
            let mut launch_attempted = false;
            let res = crate::updater::install_release(
                &bytes,
                &crate::updater::InstallTarget::Portable(exe_path),
                |installed_path| {
                    launch_attempted = true;
                    let released_lock_dir = crate::single_instance::release_active_guard();
                    match std::process::Command::new(installed_path)
                        .args(&args)
                        .env(crate::single_instance::UPDATE_RESTART_ENV, "1")
                        .spawn()
                    {
                        Ok(_) => Ok(()),
                        Err(e) => {
                            if let Some(dir) = released_lock_dir.as_deref() {
                                if matches!(
                                    crate::single_instance::reacquire_active_guard(dir),
                                    Ok(true)
                                ) {
                                    #[cfg(unix)]
                                    {
                                        let ctx_cb = ctx.clone();
                                        crate::single_instance::spawn_active_show_listener(
                                            move || {
                                                crate::single_instance::show_window(&ctx_cb);
                                            },
                                        );
                                    }
                                }
                            }
                            Err(e.to_string())
                        }
                    }
                },
            );
            match res {
                Ok(()) => return Ok(true),
                Err(err) if launch_attempted => return Err(err),
                Err(_) => {}
            }
        }
    }

    let dl_dir = std::env::var("USERPROFILE")
        .ok()
        .map(|p| std::path::PathBuf::from(p).join("Downloads"))
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|h| std::path::PathBuf::from(h).join("Downloads"))
        })
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let _ = std::fs::create_dir_all(&dl_dir);
    let dest_path = dl_dir.join(asset_name);

    crate::updater::install_release(
        &bytes,
        &crate::updater::InstallTarget::Installer(dest_path),
        |installer_path| {
            #[cfg(target_os = "windows")]
            {
                launch_windows_installer(installer_path)
            }
            #[cfg(target_os = "macos")]
            {
                std::process::Command::new("open")
                    .arg(installer_path)
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            }
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            {
                std::process::Command::new("xdg-open")
                    .arg(installer_path)
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            }
        },
    )?;
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[test]
    fn github_release_redirect_validation_allows_trusted_and_rejects_unsafe_targets() {
        for allowed in [
            format!("https://github.com/{GITHUB_REPO}/releases/download/v0.1.6/ctdozlite.exe"),
            "https://objects.githubusercontent.com/github-production-release-asset-2e65be/123?sig=ok"
                .to_string(),
            "https://release-assets.githubusercontent.com/github-production-release-asset/1/2?t=1"
                .to_string(),
        ] {
            assert!(
                is_allowed_github_release_redirect(&allowed),
                "expected trusted redirect URL to pass: {allowed}"
            );
        }
        for rejected in [
            "http://127.0.0.1/secret",
            "https://127.0.0.1/secret",
            "http://169.254.169.254/latest/meta-data/",
            "https://169.254.169.254/latest/meta-data/",
            "http://10.0.0.1/internal",
            "http://[::1]/secret",
            "http://objects.githubusercontent.com/asset.exe",
            "https://evil.example/ctdozlite.exe",
            "https://objects.githubusercontent.com.evil.com/asset.exe",
            "https://objects.githubusercontent.com:8443/asset.exe",
            "https://github.com/other-owner/ctdozlite/releases/download/v0.1.6/ctdozlite.exe",
        ] {
            assert!(
                !is_allowed_github_release_redirect(rejected),
                "expected unsafe redirect URL to be rejected: {rejected}"
            );
        }
    }

    #[test]
    fn github_release_client_blocks_redirects_to_loopback_and_metadata() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let target_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let target_addr = target_listener.local_addr().unwrap();
            let target_hit = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let hit_flag = target_hit.clone();
            let target_server = tokio::spawn(async move {
                if let Ok(Ok(_)) = tokio::time::timeout(
                    Duration::from_millis(250),
                    target_listener.accept(),
                )
                .await
                {
                    hit_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            });

            let redirector = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let redir_addr = redirector.local_addr().unwrap();
            let locations = [
                format!("http://{target_addr}/internal"),
                "http://169.254.169.254/latest/meta-data/".to_string(),
            ];
            let locs_clone = locations.clone();
            let redir_server = tokio::spawn(async move {
                for loc in locs_clone {
                    let (mut sock, _) = redirector.accept().await.unwrap();
                    let mut req_buf = [0u8; 1024];
                    let _ = tokio::io::AsyncReadExt::read(&mut sock, &mut req_buf).await;
                    let resp = format!(
                        "HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    sock.write_all(resp.as_bytes()).await.unwrap();
                    let _ = sock.shutdown().await;
                }
            });

            let client = reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .redirect(github_release_redirect_policy())
                .build()
                .unwrap();

            for _ in &locations {
                let res = client
                    .get(format!("http://{redir_addr}/asset.exe"))
                    .send()
                    .await;
                assert!(res.is_err(), "untrusted 302 redirect must return Err");
            }

            redir_server.await.unwrap();
            target_server.await.unwrap();
            assert!(
                !target_hit.load(std::sync::atomic::Ordering::SeqCst),
                "redirect target on loopback must never be contacted"
            );
        });
    }

    #[test]
    fn read_bounded_json_rejects_oversized_response_and_accepts_valid() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let small_body = r#"{"tag_name":"v1.2.3"}"#;
                let large_body = format!(r#"{{"pad":"{}"}}"#, "a".repeat(256));
                for body in [small_body.to_string(), large_body] {
                    let (mut sock, _) = listener.accept().await.unwrap();
                    let mut buf = [0u8; 512];
                    let _ = tokio::io::AsyncReadExt::read(&mut sock, &mut buf).await;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    sock.write_all(resp.as_bytes()).await.unwrap();
                    let _ = sock.shutdown().await;
                }
            });

            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let r1 = client.get(format!("http://{addr}/ok")).send().await.unwrap();
            let parsed = read_bounded_json(r1, 64).await.expect("small JSON fits");
            assert_eq!(parsed["tag_name"], "v1.2.3");

            let r2 = client.get(format!("http://{addr}/big")).send().await.unwrap();
            assert!(
                read_bounded_json(r2, 64).await.is_none(),
                "oversized JSON response must be rejected"
            );

            server.await.unwrap();
        });
    }

    #[test]
    fn replace_windows_portable_exe_errors_on_write_or_rename_failure_and_rolls_back_launch() {
        let base = std::env::temp_dir().join(format!(
            "ctdozlite_portable_upd_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&base).unwrap();

        let missing_dir_exe = base.join("missing_subdir").join("ctdozlite.exe");
        let write_err = replace_windows_portable_exe(&missing_dir_exe, b"MZnew", |_| Ok(()))
            .expect_err("write failure must return Err instead of falling back");
        assert!(write_err.contains("quyền ghi"), "{write_err}");

        let missing_exe = base.join("not_present.exe");
        let rename_err = replace_windows_portable_exe(&missing_exe, b"MZnew", |_| Ok(()))
            .expect_err("rename failure must return Err instead of falling back");
        assert!(rename_err.contains("Không thể thay thế"), "{rename_err}");
        assert!(
            !missing_exe.with_extension("exe.new").exists(),
            "staging .exe.new must be cleaned up after rename failure"
        );

        let exe = base.join("ctdozlite.exe");
        std::fs::write(&exe, b"MZold").unwrap();
        let launch_err = replace_windows_portable_exe(&exe, b"MZnew", |_| {
            Err("spawn denied".into())
        })
        .expect_err("launch failure must roll back");
        assert!(launch_err.contains("hoàn tác"), "{launch_err}");
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZold");

        assert!(replace_windows_portable_exe(&exe, b"MZnew", |_| Ok(())).unwrap());
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZnew");

        assert!(ensure_windows_portable_dir_writable(&exe).is_ok());
        std::fs::write(base.join("unins000.exe"), b"MZ").unwrap();
        let guard_err = ensure_windows_portable_dir_writable(&exe)
            .expect_err("installer-managed folder must reject portable in-place update");
        assert!(guard_err.contains("-setup-"), "{guard_err}");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn apply_github_release_update_rejects_unsafe_asset_names_before_network() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let trusted_url = format!(
            "https://github.com/{GITHUB_REPO}/releases/download/v0.1.6/ctdozlite-0.1.6-setup-windows-x86_64.exe"
        );
        let ctx = egui::Context::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let gui_tx = GuiTx::new(tx, ctx.clone());

        rt.block_on(async {
            for unsafe_name in [
                "../../evil-setup.exe",
                "..\\evil.exe",
                "C:\\Windows\\Temp\\evil-setup.exe",
                "/tmp/evil.dmg",
                "sub/ctdozlite-setup.exe",
                "ctdozlite\0.exe",
                "",
                ".",
                "..",
                " ctdozlite.exe",
            ] {
                let err = apply_github_release_update(
                    &trusted_url,
                    unsafe_name,
                    "0.1.6",
                    None,
                    &gui_tx,
                    &ctx,
                )
                .await
                .expect_err("unsafe asset name must be rejected before network/disk access");
                assert!(
                    err.contains("không hợp lệ") || err.contains("Invalid"),
                    "unexpected error for {unsafe_name:?}: {err}"
                );
            }
        });
        assert!(
            rx.try_recv().is_err(),
            "rejected asset name must not emit any download progress events"
        );

        for safe_name in [
            "ctdozlite-0.1.6-setup-windows-x86_64.exe",
            "ctdozlite-0.1.6-portable-windows-x86_64.exe",
            "ctdozlite-0.1.6-macos-arm64.dmg",
            "ctdozlite-0.1.6-x86_64.AppImage",
        ] {
            assert!(
                crate::updater::is_safe_release_asset_name(safe_name),
                "normal asset name should pass: {safe_name:?}"
            );
        }
    }
}
