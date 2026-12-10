//! Offline security hardening regression tests covering external URL validation,
//! SSRF guards, updater origin checks, Telegram bridge path/owner locks, CSPRNG helpers,
//! local REST/MCP framing + auth, and Windows DPAPI + NTFS DACL session storage.

use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};

use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Mutex;

use zalo_rust::api_mcp::{constant_time_eq, is_allowed_loopback_host, run_local_http_server};
use zalo_rust::chat::{
    is_public_ip, is_safe_external_image_url, is_safe_external_url, parse_link_metadata,
};
use zalo_rust::data_dir;
use zalo_rust::gui::{normalize_external_http_url, validate_local_media_file};
use zalo_rust::login::random_salt;
use zalo_rust::param_cipher::{random_base62, random_hex};
use zalo_rust::session::{
    protect_session_secret, unprotect_session_secret, LoginInfo, Session, DPAPI_SECRET_PREFIX,
};
use zalo_rust::tg_bridge::{run_bridge_loop, sanitize_bridge_filename, TopicMap};
use zalo_rust::updater::is_trusted_release_download_url;

static NEXT_ID: AtomicU64 = AtomicU64::new(0);
static ENV_LOCK: StdMutex<()> = StdMutex::new(());

struct TempSandbox(PathBuf);

impl TempSandbox {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "ctdo-sec-{prefix}-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempSandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct EnvVarGuard {
    key: &'static str,
    prev: Option<String>,
}

impl EnvVarGuard {
    fn set(key: &'static str, value: &str) -> Self {
        let prev = std::env::var(key).ok();
        std::env::set_var(key, value);
        Self { key, prev }
    }

    fn remove(key: &'static str) -> Self {
        let prev = std::env::var(key).ok();
        std::env::remove_var(key);
        Self { key, prev }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        match &self.prev {
            Some(v) => std::env::set_var(self.key, v),
            None => std::env::remove_var(self.key),
        }
    }
}

#[test]
fn external_http_url_normalizer_rejects_local_unc_and_script_schemes() {
    assert_eq!(
        normalize_external_http_url("  https://chat.zalo.me/login?a=1  "),
        Ok("https://chat.zalo.me/login?a=1".to_string())
    );
    assert_eq!(
        normalize_external_http_url("chat.zalo.me"),
        Ok("https://chat.zalo.me".to_string())
    );

    for bad in [
        "",
        "   ",
        "file:///C:/Windows/System32/calc.exe",
        r"\\evil.example.com\share\payload.exe",
        r"C:\Windows\System32\cmd.exe",
        "C:/Windows/System32/cmd.exe",
        "/etc/passwd",
        "javascript:alert(1)",
        "javascript:alert(1.0)",
        "vbscript:msgbox(1.0)",
        "https://chat.zalo.me\ncalc.exe",
    ] {
        assert!(
            normalize_external_http_url(bad).is_err(),
            "expected normalize_external_http_url to reject {bad:?}"
        );
    }
}

#[test]
fn local_media_validator_rejects_unc_and_executables_but_allows_mp4() {
    let sandbox = TempSandbox::new("media");
    let valid_mp4 = sandbox.path().join("clip.mp4");
    fs::write(&valid_mp4, b"ftypmp42").unwrap();
    assert!(validate_local_media_file(&valid_mp4).is_ok());

    for ext in ["exe", "bat", "cmd", "ps1", "lnk", "vbs", "js", "msi"] {
        let bad_file = sandbox.path().join(format!("payload.{ext}"));
        fs::write(&bad_file, b"payload").unwrap();
        assert!(
            validate_local_media_file(&bad_file).is_err(),
            "expected .{ext} to be rejected"
        );
    }

    assert!(validate_local_media_file(Path::new(r"\\evil.example.com\share\clip.mp4")).is_err());
    assert!(validate_local_media_file(Path::new("//evil.example.com/share/clip.mp4")).is_err());
    assert!(validate_local_media_file(&sandbox.path().join("missing.mp4")).is_err());
}

#[test]
fn ssrf_url_and_ip_guards_reject_internal_and_obfuscated_targets() {
    for bad_ip in [
        "127.0.0.1",
        "10.0.0.1",
        "172.16.5.4",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "0.0.0.0",
        "::1",
        "::ffff:127.0.0.1",
        "fe80::1",
        "fd00::1",
    ] {
        let parsed: IpAddr = bad_ip.parse().unwrap();
        assert!(!is_public_ip(parsed), "expected non-public IP: {bad_ip}");
    }
    assert!(is_public_ip("1.1.1.1".parse().unwrap()));

    for bad_url in [
        "http://127.0.0.1:8080/admin",
        "http://localhost/secret",
        "https://sub.localhost/secret",
        "http://[::1]/",
        "http://[::ffff:127.0.0.1]/",
        "http://0.0.0.0/",
        "http://2130706433/",
        "http://0x7f000001/",
        "http://0177.0.0.1/",
        "http://10.0.0.1/",
        "http://172.16.5.4/",
        "http://192.168.1.1/",
        "http://169.254.169.254/latest/meta-data/",
        "http://[fe80::1]/",
        "http://100.64.0.1/",
        "http://[fd00::1]/",
        "https://zalo.me@127.0.0.1/",
        "ftp://zalo.me/file",
    ] {
        assert!(
            !is_safe_external_url(bad_url),
            "expected is_safe_external_url to reject {bad_url}"
        );
        assert!(
            !is_safe_external_image_url(bad_url),
            "expected is_safe_external_image_url to reject {bad_url}"
        );
    }

    assert!(is_safe_external_url("https://zalo.me/index.html"));
    assert!(is_safe_external_image_url("https://zalo.me/index.html"));
}

#[tokio::test]
async fn parse_link_metadata_rejects_loopback_offline() {
    let session = Session::new(false, false, false).unwrap();
    let err = parse_link_metadata(&session, "http://127.0.0.1:8080/admin")
        .await
        .unwrap_err();
    assert!(!err.to_string().is_empty());
}

#[test]
fn trusted_release_download_url_requires_pinned_github_https_origin() {
    let fork_slug = "chaunguyenminh2007-hcmut/ctdozlite";
    assert!(is_trusted_release_download_url(
        "https://github.com/chaunguyenminh2007-hcmut/ctdozlite/releases/download/v0.1.5/ctdozlite.exe",
        fork_slug,
    ));
    assert!(is_trusted_release_download_url(
        "https://objects.githubusercontent.com/github-production-release-asset/12345",
        fork_slug,
    ));
    assert!(is_trusted_release_download_url(
        "https://release-assets.githubusercontent.com/asset.exe",
        fork_slug,
    ));

    for untrusted in [
        "http://github.com/chaunguyenminh2007-hcmut/ctdozlite/releases/download/v0.1.5/ctdozlite.exe",
        "https://github.com/ctdoteam1110/ctdozlite/releases/download/v0.1.5/ctdozlite.exe",
        "https://evil.example/https://github.com/chaunguyenminh2007-hcmut/ctdozlite/releases/download/v0.1.5/a.exe",
        "https://evil.com@objects.githubusercontent.com/ctdozlite.exe",
        "https://github.com/chaunguyenminh2007-hcmut/ctdozlite/releases/download/v0.1.5/../../other/a.exe",
    ] {
        assert!(
            !is_trusted_release_download_url(untrusted, fork_slug),
            "expected untrusted release URL to be rejected: {untrusted}"
        );
    }
}

#[test]
fn tg_bridge_filename_sanitizer_strips_traversal_and_invalid_chars() {
    let traversed = sanitize_bridge_filename(r"x\..\..\..\autoreply_rules.json");
    assert_eq!(traversed, "autoreply_rules.json");
    assert!(!traversed.contains(".."));
    assert!(!traversed.contains('/'));
    assert!(!traversed.contains('\\'));

    assert_eq!(sanitize_bridge_filename("../../session.json"), "session.json");
    assert_eq!(sanitize_bridge_filename(r"C:\autoexec.bat"), "autoexec.bat");

    let colon = sanitize_bridge_filename("doc.pdf:zone");
    assert!(!colon.contains(':'));
    assert!(!colon.contains('/'));
    assert!(!colon.contains('\\'));

    assert_eq!(sanitize_bridge_filename("../../../.."), "file.bin");
}

#[tokio::test]
async fn tg_bridge_refuses_open_owner_when_not_dry_run() {
    let _guard = ENV_LOCK.lock().unwrap();
    let _owner_env = EnvVarGuard::remove("TELEGRAM_OWNER_ID");
    let _token_env = EnvVarGuard::set("TELEGRAM_BOT_TOKEN", "123456:TEST_TOKEN");

    let sandbox = TempSandbox::new("tg-owner");
    let session = Session::new(false, false, false).unwrap();
    let err = run_bridge_loop(
        session,
        sandbox.path().join("bridge.db").to_string_lossy().into_owned(),
        sandbox.path().to_path_buf(),
        1024 * 1024,
        TopicMap::new(),
        0,
        false,
    )
    .await
    .unwrap_err();
    assert!(
        err.to_string().contains("TELEGRAM_OWNER_ID") || err.to_string().contains("--tg-owner"),
        "unexpected error: {err}"
    );
}

#[test]
fn os_csprng_generators_produce_valid_distinct_tokens() {
    let h1 = random_hex(32);
    let h2 = random_hex(32);
    assert_eq!(h1.len(), 32);
    assert_eq!(h2.len(), 32);
    assert!(h1.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
    assert!(h2.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
    assert_ne!(h1, h2);

    let b1 = random_base62(24);
    let b2 = random_base62(24);
    assert_eq!(b1.len(), 24);
    assert_eq!(b2.len(), 24);
    assert!(b1.chars().all(|c| c.is_ascii_alphanumeric()));
    assert!(b2.chars().all(|c| c.is_ascii_alphanumeric()));
    assert_ne!(b1, b2);

    let s1 = random_salt();
    let s2 = random_salt();
    assert_eq!(s1.len(), 8);
    assert_eq!(s2.len(), 8);
    assert!(s1.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
    assert!(s2.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
    assert_ne!(s1, s2);
}

#[test]
fn api_mcp_constant_time_and_loopback_host_helpers() {
    assert!(constant_time_eq(b"tok-1234", b"tok-1234"));
    assert!(!constant_time_eq(b"tok-1234", b"tok-1235"));
    assert!(!constant_time_eq(b"tok-1234", b"tok-123"));

    assert!(is_allowed_loopback_host("127.0.0.1"));
    assert!(is_allowed_loopback_host("127.0.0.1:17890"));
    assert!(is_allowed_loopback_host("localhost:17890"));
    assert!(is_allowed_loopback_host("[::1]:17890"));
    assert!(!is_allowed_loopback_host("evil.attacker.com"));
    assert!(!is_allowed_loopback_host("evil.attacker.com:17890"));
    assert!(!is_allowed_loopback_host("localhost.evil.com"));
}

#[tokio::test]
async fn local_http_server_handles_fragmented_post_and_blocks_evil_host() {
    let _tok_guard = {
        let _lock = ENV_LOCK.lock().unwrap();
        EnvVarGuard::set("CTDOZLITE_API_TOKEN", "sec-test-token-99")
    };

    let probe_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = probe_listener.local_addr().unwrap().port();
    drop(probe_listener);

    let session = Arc::new(Mutex::new(Session::new(false, false, false).unwrap()));
    let srv_handle = tokio::spawn(run_local_http_server(session, port, String::new()));

    let addr = format!("127.0.0.1:{port}");
    let mut connected = None;
    for _ in 0..40 {
        if let Ok(s) = TcpStream::connect(&addr).await {
            connected = Some(s);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let mut stream = connected.expect("server did not start listening in time");

    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string();
    let head = format!(
        "POST /api/v1/mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer sec-test-token-99\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let mid = body.len() / 2;
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(&body.as_bytes()[..mid]).await.unwrap();
    stream.flush().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(15)).await;
    stream.write_all(&body.as_bytes()[mid..]).await.unwrap();
    stream.flush().await.unwrap();

    let mut ok_resp = Vec::new();
    stream.read_to_end(&mut ok_resp).await.unwrap();
    let ok_str = String::from_utf8_lossy(&ok_resp);
    assert!(ok_str.starts_with("HTTP/1.1 200 OK\r\n"), "{ok_str}");
    assert!(ok_str.contains("\"tools\""), "{ok_str}");

    let mut evil_stream = TcpStream::connect(&addr).await.unwrap();
    evil_stream
        .write_all(
            b"GET /api/v1/status HTTP/1.1\r\nHost: evil.attacker.com\r\nAuthorization: Bearer sec-test-token-99\r\n\r\n",
        )
        .await
        .unwrap();
    evil_stream.flush().await.unwrap();

    let mut evil_resp = Vec::new();
    evil_stream.read_to_end(&mut evil_resp).await.unwrap();
    let evil_str = String::from_utf8_lossy(&evil_resp);
    assert!(
        evil_str.starts_with("HTTP/1.1 403 Forbidden\r\n"),
        "{evil_str}"
    );
    assert!(evil_str.contains("Forbidden Host header"), "{evil_str}");

    srv_handle.abort();
}

#[test]
fn session_storage_protects_secrets_and_applies_private_acl() {
    let sandbox = TempSandbox::new("session-dpapi");
    let private_dir = sandbox.path().join("priv");
    data_dir::prepare(&private_dir, true).unwrap();

    let session_path = private_dir.join("session.json");
    let session_str = session_path.to_string_lossy().into_owned();

    let mut session = Session::new(false, false, false).unwrap();
    session.secret_key = Some(vec![0x42; 32]);
    session.session_key = Some("secret_session_key_value".to_string());
    session.zpw_sek = Some("secret_zpw_sek_token".to_string());
    session.login = Some(LoginInfo {
        uin: "99887766".to_string(),
        zpw_enk: "secret_login_zpw_enk".to_string(),
        zpw_sek: "secret_zpw_sek_token".to_string(),
        dkey: String::new(),
        display_name: "Hardened User".to_string(),
        send2me_id: "99887766".to_string(),
        avatar: String::new(),
        phone: String::new(),
    });
    session.save_to_file(&session_str).unwrap();

    let raw_disk = fs::read_to_string(&session_path).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&raw_disk).unwrap();
    assert_eq!(parsed["login"]["uin"], "99887766");

    #[cfg(windows)]
    {
        assert!(!raw_disk.contains("secret_session_key_value"));
        assert!(!raw_disk.contains("secret_zpw_sek_token"));
        assert!(!raw_disk.contains("secret_login_zpw_enk"));
        assert!(parsed["session_key"]
            .as_str()
            .is_some_and(|s| s.starts_with(DPAPI_SECRET_PREFIX)));
        assert!(parsed["zpw_sek"]
            .as_str()
            .is_some_and(|s| s.starts_with(DPAPI_SECRET_PREFIX)));
        assert!(parsed["login"]["zpw_enk"]
            .as_str()
            .is_some_and(|s| s.starts_with(DPAPI_SECRET_PREFIX)));

        let icacls = std::process::Command::new("icacls")
            .arg(&session_path)
            .output()
            .unwrap();
        let acl_text = String::from_utf8_lossy(&icacls.stdout);
        assert!(
            !acl_text.contains("Everyone") && !acl_text.contains(r"BUILTIN\Users"),
            "unexpected broad ACL on session.json: {acl_text}"
        );
    }

    let mut loaded = Session::new(false, false, false).unwrap();
    loaded.load_from_file(&session_str).unwrap();
    assert_eq!(loaded.secret_key.as_deref(), Some(&[0x42u8; 32][..]));
    assert_eq!(
        loaded.session_key.as_deref(),
        Some("secret_session_key_value")
    );
    assert_eq!(loaded.zpw_sek.as_deref(), Some("secret_zpw_sek_token"));
    assert_eq!(
        loaded.login.as_ref().map(|l| l.zpw_enk.as_str()),
        Some("secret_login_zpw_enk")
    );

    let legacy_path = private_dir.join("legacy_session.json");
    let legacy_json = json!({
        "imei": session.imei,
        "computer_name": "LEGACY-HOST",
        "secret_key_b64": null,
        "session_key": "legacy_plain_sk",
        "zpw_sek": "legacy_plain_sek",
        "login": {
            "uin": "11223344",
            "zpw_enk": "legacy_plain_enk",
            "zpw_sek": "legacy_plain_sek",
            "display_name": "Legacy",
            "send2me_id": "11223344"
        },
        "domains": session.domains,
    });
    fs::write(&legacy_path, legacy_json.to_string()).unwrap();

    let mut legacy_loaded = Session::new(false, false, false).unwrap();
    legacy_loaded
        .load_from_file(legacy_path.to_str().unwrap())
        .unwrap();
    assert_eq!(
        legacy_loaded.session_key.as_deref(),
        Some("legacy_plain_sk")
    );
    assert_eq!(legacy_loaded.zpw_sek.as_deref(), Some("legacy_plain_sek"));

    assert!(unprotect_session_secret("dpapi:AAAA").is_err());
    let roundtrip = protect_session_secret("sample-token").unwrap();
    assert_eq!(unprotect_session_secret(&roundtrip).unwrap(), "sample-token");
}
