//! API key storage for LLM providers (ctdozlite's own auth, NOT opencode's).
//!
//! Priority: env (`CTDOZ_API_KEY` / per-vendor `<NAME>_API_KEY`) → OS keychain
//! (`ctdozlite/llm-api-key`) → settings field. Never reads another app's auth files.
//!
//! Commands (via `zlite --auth ...`):
//! - `status` [provider] : where the key would come from (value masked).
//! - `set <key>` : store in OS keychain.
//! - `clear` : delete from keychain.

#[cfg(target_os = "macos")]
use anyhow::Context;
use anyhow::Result;

pub const SERVICE: &str = "ctdozlite";
pub const ACCOUNT: &str = "llm-api-key";

/// Where the effective key came from (value never logged).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    Env,
    Keychain,
    Settings,
    None,
}

/// Resolve the effective key. `settings_key`: value from app_settings.json.
/// If `env_name` is Some, that env var wins over generic `CTDOZ_API_KEY`.
pub fn resolve_key_for(settings_key: &str, env_name: Option<&str>) -> (String, KeySource) {
    if let Some(name) = env_name {
        if let Ok(k) = std::env::var(name) {
            if !k.trim().is_empty() {
                return (k, KeySource::Env);
            }
        }
    }
    if let Ok(k) = std::env::var("CTDOZ_API_KEY") {
        if !k.trim().is_empty() {
            return (k, KeySource::Env);
        }
    }
    if let Ok(k) = keychain_get() {
        if !k.trim().is_empty() {
            return (k, KeySource::Keychain);
        }
    }
    if !settings_key.trim().is_empty() {
        return (settings_key.trim().to_string(), KeySource::Settings);
    }
    (String::new(), KeySource::None)
}

/// Back-compat: generic resolution without vendor env.
pub fn resolve_key(settings_key: &str) -> (String, KeySource) {
    resolve_key_for(settings_key, None)
}

pub fn describe_source(s: KeySource) -> &'static str {
    match s {
        KeySource::Env => "env",
        KeySource::Keychain => "OS keychain / protected local vault",
        KeySource::Settings => "app_settings.json (khuyên dời sang keychain)",
        KeySource::None => "chưa có",
    }
}

#[cfg(target_os = "macos")]
pub fn keychain_get() -> Result<String> {
    let out = std::process::Command::new("security")
        .args(["find-generic-password", "-s", SERVICE, "-a", ACCOUNT, "-w"])
        .output()
        .context("gọi security thất bại")?;
    if !out.status.success() {
        anyhow::bail!("keychain: chưa lưu (dùng --auth set)");
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(target_os = "macos")]
pub fn keychain_set(key: &str) -> Result<()> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let trimmed = key.trim();
    if trimmed.is_empty() {
        anyhow::bail!("key không được để trống");
    }
    if key.contains('\n') || key.contains('\r') {
        anyhow::bail!("key không được chứa ký tự xuống dòng");
    }
    let escaped = trimmed.replace('\\', "\\\\").replace('"', "\\\"");
    let mut child = Command::new("security")
        .arg("-i")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("gọi security thất bại")?;
    if let Some(mut stdin) = child.stdin.take() {
        writeln!(
            stdin,
            "add-generic-password -U -s {SERVICE} -a {ACCOUNT} -w \"{escaped}\""
        )
        .context("ghi key vào security thất bại")?;
    }
    let out = child.wait_with_output().context("chờ security thất bại")?;
    if !out.status.success() {
        anyhow::bail!("keychain: lưu thất bại");
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn keychain_clear() -> Result<()> {
    let st = std::process::Command::new("security")
        .args(["delete-generic-password", "-s", SERVICE, "-a", ACCOUNT])
        .status()
        .context("gọi security thất bại")?;
    if !st.success() {
        anyhow::bail!("keychain: không có gì để xóa (hoặc lỗi)");
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
const LOCAL_AUTH_FILE: &str = "llm_auth.json";

#[cfg(any(not(target_os = "macos"), test))]
#[derive(serde::Serialize, serde::Deserialize)]
struct StoredAuth {
    api_key: String,
}

#[cfg(any(not(target_os = "macos"), test))]
fn save_auth_to_path(path: &std::path::Path, key: &str) -> Result<()> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        anyhow::bail!("key không được để trống");
    }
    let stored = StoredAuth {
        api_key: crate::session::protect_session_secret(trimmed)?,
    };
    let json = serde_json::to_string_pretty(&stored)?;
    crate::data_dir::write_private_atomic(path, json.as_bytes())?;
    Ok(())
}

#[cfg(any(not(target_os = "macos"), test))]
fn load_auth_from_path(path: &std::path::Path) -> Result<String> {
    let text = std::fs::read_to_string(path)?;
    let stored: StoredAuth = serde_json::from_str(&text)?;
    let plain = crate::session::unprotect_session_secret(&stored.api_key)?;
    if plain.trim().is_empty() {
        anyhow::bail!("vault: key trống");
    }
    Ok(plain)
}

#[cfg(any(not(target_os = "macos"), test))]
fn clear_auth_at_path(path: &std::path::Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(not(target_os = "macos"))]
pub fn keychain_get() -> Result<String> {
    load_auth_from_path(std::path::Path::new(LOCAL_AUTH_FILE))
}

#[cfg(not(target_os = "macos"))]
pub fn keychain_set(key: &str) -> Result<()> {
    save_auth_to_path(std::path::Path::new(LOCAL_AUTH_FILE), key)
}

#[cfg(not(target_os = "macos"))]
pub fn keychain_clear() -> Result<()> {
    clear_auth_at_path(std::path::Path::new(LOCAL_AUTH_FILE))
}

pub fn mask(key: &str) -> String {
    let count = key.chars().count();
    if count == 0 {
        "(trống)".to_string()
    } else if count <= 8 {
        "••••".to_string()
    } else {
        let prefix: String = key.chars().take(4).collect();
        let suffix: String = key.chars().skip(count - 4).collect();
        format!("{prefix}…{suffix}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempDirGuard(std::path::PathBuf);

    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "ctdozlite-auth-test-{prefix}-{}-{}",
                std::process::id(),
                TEST_SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn mask_handles_multibyte_and_short_strings_without_panicking() {
        assert_eq!(mask(""), "(trống)");
        assert_eq!(mask("ngắn"), "••••");
        assert_eq!(mask("12345678"), "••••");
        assert_eq!(mask("“sk-12345”"), "“sk-…345”");
        assert_eq!(mask("mã_khóa_api_12345"), "mã_k…2345");
    }

    #[test]
    fn local_auth_vault_roundtrip_protects_and_clears_secret() {
        let dir = TempDirGuard::new("vault");
        let auth_path = dir.0.join("llm_auth.json");

        assert!(save_auth_to_path(&auth_path, "   ").is_err());

        save_auth_to_path(&auth_path, "  sk-test-secret-key-999  ").unwrap();
        let raw = std::fs::read_to_string(&auth_path).unwrap();
        assert!(raw.contains("\"api_key\""));
        #[cfg(windows)]
        assert!(!raw.contains("sk-test-secret-key-999"));
        assert_eq!(load_auth_from_path(&auth_path).unwrap(), "sk-test-secret-key-999");

        clear_auth_at_path(&auth_path).unwrap();
        assert!(!auth_path.exists());
        assert!(load_auth_from_path(&auth_path).is_err());
        clear_auth_at_path(&auth_path).unwrap();
    }
}
