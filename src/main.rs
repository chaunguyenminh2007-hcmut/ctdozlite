//! Zalo client in Rust — complete TUI & GUI.
//!
//! Protocol reimplemented from Zalo PC 26.10.11.

#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

use anyhow::Result;
use session::Session;
pub use zalo_rust::{
    account_manager, agent, api_mcp, audio, auth, autostart, call, chat, clock, crypto, data_dir,
    endpoints, feed, gui, history_sync, llm, logger, login, media, media_resources, message_model,
    param_cipher, qr, reactions, scheduler, session, single_instance, socket, storage_manager,
    store, tg_bridge, tui, ui, unread, updater, voip_log,
};

fn run_async<F: std::future::Future<Output = Result<()>>>(fut: F) -> Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    rt.block_on(fut)
}

#[cfg(any(target_os = "windows", test))]
fn cleanup_stale_old_exe_at(exe_path: &std::path::Path) {
    if !exe_path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return;
    }
    let old_path = exe_path.with_extension("exe.old");
    if old_path != exe_path {
        let _ = std::fs::remove_file(&old_path);
    }
}

fn main() -> Result<()> {
    #[cfg(target_os = "windows")]
    if let Ok(exe) = std::env::current_exe() {
        cleanup_stale_old_exe_at(&exe);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("ctdozlite v{}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.iter().any(|a| a == "--check-update") {
        return run_async(async {
            match gui::check_github_release_cli().await {
                Ok(info) => {
                    if info.has_update {
                        println!(
                            "🚀 Có bản cập nhật mới v{} trên GitHub (hiện tại: v{})",
                            info.latest_version, info.current_version
                        );
                        println!("   Tiêu đề: {}", info.release_title);
                        println!("   Trang phát hành: {}", info.html_url);
                        if let Some(ref dl) = info.download_url {
                            println!("   Tải xuống: {dl}");
                        }
                        if !info.release_notes.trim().is_empty() {
                            println!("\n📋 Nội dung cập nhật & sửa lỗi (GitHub Releases API):");
                            for line in info.release_notes.lines() {
                                let trimmed = line.trim();
                                if trimmed.starts_with("- ")
                                    || trimmed.starts_with("* ")
                                    || trimmed.starts_with("### ")
                                {
                                    println!("   {trimmed}");
                                }
                            }
                        }
                        updater::notify_os_new_update(
                            &info.latest_version,
                            &info.current_version,
                            &info.release_title,
                        );
                    } else {
                        println!(
                            "✅ Bạn đang sử dụng phiên bản mới nhất (v{})",
                            info.current_version
                        );
                    }
                    Ok(())
                }
                Err(e) => {
                    eprintln!("⚠️ Không kiểm tra được bản cập nhật từ GitHub API: {e}");
                    std::process::exit(1);
                }
            }
        });
    }
    #[cfg(windows)]
    if data_dir::set_persistent_directory(&args)? {
        return Ok(());
    }
    let data_path = data_dir::initialize(&args)?;
    if args.iter().any(|a| a == "--print-data-dir") {
        println!("{}", data_path.display());
        return Ok(());
    }
    std::panic::set_hook(Box::new(|info| {
        use std::io::Write;
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let bt = std::backtrace::Backtrace::force_capture();
        let msg = format!("[{ts}] PANIC: {info}\n{bt}\n");
        eprint!("{msg}");
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("crash.log")
        {
            let _ = f.write_all(msg.as_bytes());
        }
    }));
    let dev_mode = args
        .iter()
        .any(|a| a == "--dev" || a == "-v" || a == "--verbose");
    let dump = args.iter().any(|a| a == "-d" || a == "--dump");
    let dump_raw = args.iter().any(|a| a == "--dump-raw");
    let force_tui = args.iter().any(|a| a == "--tui");
    let force_gui = args.iter().any(|a| a == "--gui");
    let force_qr = args.iter().any(|a| a == "--qr");
    let force_logout = args.iter().any(|a| a == "--logout");
    let force_mcp = args.iter().any(|a| a == "--mcp");
    let migrate_zalo_pc = args.iter().any(|a| a == "--migrate-zalo-pc");
    let start_hidden = autostart::wants_start_hidden(&args);
    // --auth status|set <key>|clear : manage the LLM API key (own auth, never opencode's).
    if let Some(i) = args.iter().position(|a| a == "--auth") {
        let sub = args.get(i + 1).cloned().unwrap_or_else(|| "status".into());
        match sub.as_str() {
            "status" => {
                let (key, src) = llm::resolve_saved_key_status();
                println!("LLM key: {} ({})", auth::mask(&key), auth::describe_source(src));
                return Ok(());
            }
            "set" => {
                let key = args.get(i + 2).cloned().unwrap_or_default();
                if key.trim().is_empty() {
                    anyhow::bail!("--auth set <key>: thiếu key");
                }
                auth::keychain_set(key.trim())?;
                println!("Đã lưu key vào OS keychain (ctdozlite/llm-api-key).");
                return Ok(());
            }
            "clear" => {
                auth::keychain_clear()?;
                println!("Đã xóa key khỏi OS keychain.");
                return Ok(());
            }
            _ => anyhow::bail!("--auth status|set <key>|clear"),
        }
    }
    let offline_mode = args.iter().any(|a| a == "--offline");
    let thread_arg: Option<String> = args
        .iter()
        .position(|a| a == "--thread")
        .and_then(|i| args.get(i + 1))
        .cloned();
    let agent_mode = args.iter().any(|a| a == "--agent");
    let agent_send = args.iter().any(|a| a == "--agent-send");
    let agent_poll: u64 = args
        .iter()
        .position(|a| a == "--agent-poll")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(30);
    let tg_bridge = args.iter().any(|a| a == "--tg-bridge");
    let tg_map: String = args
        .iter()
        .position(|a| a == "--tg-map")
        .and_then(|i| args.get(i + 1))
        .cloned()
        .unwrap_or_default();
    let tg_owner: i64 = args
        .iter()
        .position(|a| a == "--tg-owner")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse::<i64>().ok())
        .or_else(|| {
            std::env::var("TELEGRAM_OWNER_ID")
                .ok()
                .and_then(|v| v.trim().parse::<i64>().ok())
        })
        .unwrap_or(0);
    let tg_quota_gb: u64 = args
        .iter()
        .position(|a| a == "--bridge-quota-gb")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(10);
    let tg_dry = args.iter().any(|a| a == "--dry-run");
    let tg_media = args.iter().any(|a| a == "--media");
    let api_port = data_dir::api_port(&args);
    let cli_proxy: Option<String> = args
        .iter()
        .position(|a| a == "--proxy")
        .and_then(|i| args.get(i + 1).cloned())
        .or_else(|| {
            args.iter()
                .find_map(|a| a.strip_prefix("--proxy=").map(str::to_string))
        })
        .or_else(|| {
            std::env::var("CTDOZLITE_PROXY")
                .ok()
                .filter(|v| !v.trim().is_empty())
        });

    // Only flips a flag; set early so single-instance errors below are logged in dev mode.
    logger::init(dev_mode);

    // Checked before `--logout` so a second launch cannot delete the running GUI's session.
    let launches_gui = LaunchFlags {
        gui: force_gui,
        tui: force_tui,
        qr: force_qr,
        logout: force_logout,
        mcp: force_mcp,
        migrate_zalo_pc,
        agent: agent_mode,
        tg_bridge,
        headless_api: api_port.is_some() && args.iter().any(|a| a == "--api-only"),
        phone: args.iter().any(|a| a.starts_with("--phone")),
    }
    .launches_gui();
    if launches_gui || force_logout {
        let is_update_restart =
            launches_gui && std::env::var_os(single_instance::UPDATE_RESTART_ENV).is_some();
        let acquired = if is_update_restart {
            single_instance::acquire_with_retry(&data_path, std::time::Duration::from_secs(5))
        } else {
            single_instance::acquire(&data_path)
        };
        match acquired {
            Ok(single_instance::Acquired::Primary(guard)) => {
                if launches_gui {
                    single_instance::install_active_guard(data_path.clone(), guard);
                }
            }
            Ok(single_instance::Acquired::AlreadyRunning) if !launches_gui => {
                eprintln!("ctdozlite đang chạy: hãy thoát ứng dụng trước khi đăng xuất.");
                return Ok(());
            }
            Ok(single_instance::Acquired::AlreadyRunning) if start_hidden => {
                return Ok(());
            }
            Ok(single_instance::Acquired::AlreadyRunning) => {
                match single_instance::notify_running(&data_path) {
                    Ok(()) => println!("ℹ️ ctdozlite đang chạy, đã mở lại cửa sổ hiện có."),
                    Err(err) => eprintln!("ctdozlite: không gọi được cửa sổ đang chạy: {err}"),
                }
                return Ok(());
            }
            Err(err) => logger::log_error("main::single_instance", &err.to_string()),
        }
    }

    if force_logout {
        let removed = perform_cli_logout_in(&data_path)?;
        println!(
            "✓ Đã đăng xuất và xóa toàn bộ phiên đăng nhập đã lưu ({removed} tệp: session.json, app_lock.json, accounts/*.json) cùng bộ nhớ đệm cũ."
        );
        if !force_gui && !force_tui && !force_qr {
            return Ok(());
        }
    }

    // MCP stdio mode: stdout is JSON-RPC only — human logs go to stderr.
    macro_rules! user_msg {
        ($($arg:tt)*) => {
            if force_mcp {
                eprintln!($($arg)*);
            } else {
                println!($($arg)*);
            }
        };
    }

    if dev_mode {
        user_msg!(
            "🔧 [DEV MODE ACTIVATED] – Quét log, chẩn đoán giao thức và trace chi tiết được bật."
        );
    } else {
        user_msg!("🔒 [PRODUCTION MODE] – Toàn bộ nhật ký và dev inspector được ẩn.");
    }

    let mut s = Session::new(dev_mode, dump, dump_raw)?;
    if let Some(ref p) = cli_proxy {
        if let Some(norm) = s.set_proxy(Some(p))? {
            user_msg!(
                "🌐 Đã kích hoạt Proxy cho phiên này: {}",
                session::redact_proxy_url(&norm)
            );
        }
    }

    let remember_login = std::fs::read_to_string("app_settings.json")
        .ok()
        .and_then(|txt| serde_json::from_str::<serde_json::Value>(&txt).ok())
        .and_then(|v| v.get("remember_login").and_then(|b| b.as_bool()))
        .unwrap_or(true);
    session::set_remember_login(remember_login);

    // Attempt to restore persistent session from disk
    let session_restored = if !force_logout && remember_login {
        if s.load_from_file("session.json").is_ok() {
            if let Some(li) = &s.login {
                let name = if li.display_name.is_empty() {
                    "Zalo User"
                } else {
                    &li.display_name
                };
                user_msg!(
                    "✓ Đã khôi phục phiên từ session.json: {name} (UIN: {})",
                    li.uin
                );
                true
            } else {
                false
            }
        } else {
            false
        }
    } else {
        false
    };

    // `--agent --thread <id>`: per-thread autonomous loop (dry-run unless --agent-send).
    if agent_mode {
        let Some(tid) = thread_arg.clone() else {
            anyhow::bail!("--agent yêu cầu --thread <id>");
        };
        let uin = s.login.as_ref().map(|l| l.uin.as_str()).unwrap_or("");
        account_manager::set_active_uin(uin);
        let db = store::db_path_for_account(uin);
        return run_async(agent::run_agent_loop(s, db, tid, agent_poll, agent_send));
    }

    // `--tg-bridge --tg-map "<tg_chat>[/topic]:<zalo_tid>[,...]" [--tg-owner ID] [--dry-run]`.
    if tg_bridge {
        let map = tg_bridge::parse_topic_map(&tg_map);
        if map.is_empty() {
            anyhow::bail!("--tg-bridge yêu cầu --tg-map \"<tg_chat>[/topic]:<zalo_tid>[,...]\"");
        }
        let uin = s.login.as_ref().map(|l| l.uin.as_str()).unwrap_or("");
        account_manager::set_active_uin(uin);
        let db = store::db_path_for_account(uin);
        return run_async(tg_bridge::run_bridge_loop_full(
            s,
            db,
            data_path,
            tg_quota_gb.saturating_mul(1024 * 1024 * 1024),
            map,
            tg_owner,
            tg_dry,
            tg_media,
        ));
    }
    // If `--mcp` is requested, run the Model Context Protocol JSON-RPC 2.0 server over stdio (#35).
    // `--thread <id>` locks thread-scoped tools to one thread (per-thread agent session).
    let cli_uin = s
        .login
        .as_ref()
        .map(|l| l.uin.as_str())
        .unwrap_or("")
        .to_string();
    let cli_db = store::db_path_for_account(&cli_uin);
    if migrate_zalo_pc {
        account_manager::set_active_uin(&cli_uin);
        let report = store::migrate_from_zalo_pc(&cli_uin, &cli_db, true)?;
        println!(
            "✓ Di chuyển từ Zalo PC vào {}: {} hội thoại, {} tin nhắn, {} tệp đa phương tiện đã chép ({} trùng bỏ qua), {} DB mã hóa OS bỏ qua.",
            cli_db,
            report.import.threads_imported,
            report.import.messages_imported,
            report.media_files_copied,
            report.media_files_skipped,
            report.import.encrypted_dbs_skipped
        );
        if report.wasm_cached_path.is_some() {
            println!("✓ Đã sao lưu bộ giải mã libzproto WASM cục bộ.");
        }
        if let Some(ref err) = report.history_error {
            println!("Warning: history DB import failed: {err}");
        }
        if !report.import.other_account_uins_found.is_empty() {
            println!(
                "ℹ Đã bỏ qua dữ liệu tài khoản Zalo khác: {}",
                report.import.other_account_uins_found.join(", ")
            );
        }
        return Ok(());
    }
    if force_mcp {
        account_manager::set_active_uin(&cli_uin);
        let shared = std::sync::Arc::new(tokio::sync::Mutex::new(s));
        return run_async(api_mcp::run_mcp_stdio_server_bound(shared, &cli_db, thread_arg));
    }

    let launch_gui = force_gui
        || (!force_tui && !force_qr && !args.iter().any(|a| a.starts_with("--phone")));

    // If `--api-port <PORT>` is set without `--gui`/`--tui`, run headless REST + MCP server if `--api-only` is passed;
    // otherwise spawn the REST server inside the worker (GUI) or TUI async runtime (#35).
    if let Some(port) = api_port {
        account_manager::set_active_uin(&cli_uin);
        if args.iter().any(|a| a == "--api-only") {
            let shared = std::sync::Arc::new(tokio::sync::Mutex::new(s));
            println!("🌐 REST API & MCP HTTP server đang lắng nghe tại http://127.0.0.1:{port}/api/v1/status");
            return run_async(api_mcp::run_local_http_server(shared, port, cli_db));
        }
        if launch_gui {
            std::env::set_var("CTDOZLITE_API_PORT", port.to_string());
        }
    }

    // If `--gui` is specified (or default when not `--tui` / `--qr` / `--phone`):
    // Open the native GUI window IMMEDIATELY without blocking on network requests!
    // Background worker in `gui.rs` handles `get_server_info`, `get_friends`, and `poll_new_messages`.
    if launch_gui {
        println!("🚀 Đang khởi chạy giao diện đồ họa ctdozlite (egui)…");
        #[cfg(target_os = "windows")]
        if dev_mode {
            #[link(name = "kernel32")]
            extern "system" {
                fn AttachConsole(dw_process_id: u32) -> i32;
            }
            unsafe {
                let _ = AttachConsole(0xFFFF_FFFF); // ATTACH_PARENT_PROCESS
            }
        }
        let mut viewport = eframe::egui::ViewportBuilder::default()
            .with_app_id("ctdozlite")
            .with_decorations(false)
            .with_inner_size([1020.0, 700.0])
            .with_min_inner_size([480.0, 360.0])
            .with_title("ctdozlite");
        if start_hidden {
            viewport = viewport.with_active(false).with_visible(false);
        }
        if let Some(icon) = gui::load_app_icon() {
            viewport = viewport.with_icon(std::sync::Arc::new(icon));
        }
        let native_options = eframe::NativeOptions {
            viewport,
            ..Default::default()
        };

        let startup_uin = s.login.as_ref().map(|l| l.uin.as_str()).unwrap_or("");
        account_manager::set_active_uin(startup_uin);
        if !startup_uin.is_empty() {
            let _ = account_manager::save_current_account_snapshot(startup_uin);
        }
        let mut initial_threads = chat::load_threads_cache_for(startup_uin);
        // Hydrate từ đúng account DB (read-point/vanish/note lưu theo acc, #119).
        let startup_db = store::db_path_for_account(startup_uin);
        store::load_history_into_threads(
            &startup_db,
            &mut initial_threads,
            store::MessageStore::PRELOAD_MSGS,
        );

        let app_session = s;
        let res = eframe::run_native(
            "ctdozlite",
            native_options,
            Box::new(move |cc| {
                let ctx = cc.egui_ctx.clone();
                single_instance::spawn_active_show_listener(move || {
                    single_instance::show_window(&ctx)
                });
                Ok(Box::new(gui::ZaloGuiApp::new(
                    cc,
                    app_session,
                    dev_mode,
                    initial_threads,
                    start_hidden,
                )))
            }),
        )
        .map_err(|e| anyhow::anyhow!("Không thể khởi chạy GUI: {e}"));
        if let Err(ref e) = res {
            use std::io::Write;
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open("crash.log")
            {
                let _ = writeln!(f, "[{ts}] EFRAME_EXIT_ERR: {e}");
            }
        }
        if res.is_ok() {
            std::process::exit(0);
        }
        return res;
    }

    run_async(async move {
    // 1. Initial server info check for TUI mode (skipped offline).
    if !offline_mode {
        if let Ok(resp) = login::get_server_info(&s).await {
        if let Some(d) = resp.get("data") {
            s.apply_server_info(d);
        }
        if dev_mode {
            println!(
                "✓ getServerInfo: chat {} • convers {}",
                s.domains.chat, s.domains.conversation
            );
        }
        }
    }

    // Otherwise, run in TUI mode:
    println!("🖥️ Khởi chạy chế độ dòng lệnh TUI…");

    // Validate the stored session, but never destroy it for anything but a server
    // verdict: only `600` / `-102` mean the credentials are gone (#21).
    let mut session_restored = session_restored;
    let mut server_ok = false;
    if session_restored && s.is_expired_marked() {
        // A previous run already read `600` / `-102`; the file still holds the old
        // credentials until a new login replaces them.
        println!(
            "⚠️ Phiên trong session.json đã bị máy chủ từ chối ở lần chạy trước. Cần đăng nhập lại."
        );
        session_restored = false;
    } else if session_restored && !offline_mode {
        match s.session_status().await {
            session::SessionStatus::Valid => server_ok = true,
            session::SessionStatus::Expired => {
                println!(
                    "⚠️ Phiên đăng nhập đã hết hạn (máy chủ từ chối zpw_sek). Cần đăng nhập lại."
                );
                // Keep every credential and only record the verdict; the file is not
                // replaced until a fresh login succeeds.
                s.mark_expired();
                if let Err(e) = s.save_to_file("session.json") {
                    eprintln!("! Không ghi được dấu hết hạn vào session.json: {e}");
                }
                session_restored = false;
            }
            session::SessionStatus::Unreachable => {
                // Offline: keep the session and start with cached threads and local
                // history. `r` retries inside the TUI; no QR, no logout.
                println!(
                    "⚠️ Không kết nối được máy chủ Zalo — giữ nguyên phiên, chạy tiếp với dữ liệu cục bộ. Bấm 'r' để thử lại."
                );
            }
        }
    }

    // Login via QR or credentials if not already restored
    let mut logged_in_now = false;
    if offline_mode && !session_restored {
        println!("📴 Chế độ offline: chạy với dữ liệu cục bộ, không kết nối máy chủ.");
    } else if force_qr || !session_restored {
        if force_qr {
            println!("… Đang tạo mã QR");
            let _ = qr::login_via_qr(&mut s, "vi").await?;
            logged_in_now = true;
        } else {
            let arg_val = |name: &str| -> Option<String> {
                args.iter()
                    .position(|a| a == name)
                    .and_then(|i| args.get(i + 1))
                    .cloned()
            };

            let phone = match arg_val("--phone") {
                Some(v) => v,
                None => ui::prompt("Số điện thoại: ")?,
            };
            let password = match arg_val("--pass") {
                Some(v) => v,
                None => ui::prompt_password("Mật khẩu: ")?,
            };
            let iso = match arg_val("--iso") {
                Some(v) => v,
                None => ui::prompt_default("Mã quốc gia", "VN")?,
            };

            if !phone.trim().is_empty() && !password.is_empty() {
                println!("… Đang đăng nhập mật khẩu");
                let v1 = args.iter().any(|a| a == "--v1");
                let _ = if v1 {
                    login::login_by_password_v1(&mut s, phone.trim(), &password).await?
                } else {
                    login::login_by_password(&mut s, phone.trim(), &password, iso.trim()).await?
                };
                logged_in_now = true;
            }
        }
    }

    if logged_in_now {
        // First moment the previous `session.json` may be replaced (#21). `qr::login_via_qr`
        // already saved once; the password path never persisted before this.
        if let Err(e) = s.save_to_file("session.json") {
            eprintln!("! Không lưu được session.json: {e}");
        }
        server_ok = true;
    }

    // Fetch initial threads and hydrate with local SQLite history
    let tui_uin = s.login.as_ref().map(|l| l.uin.as_str()).unwrap_or("");
    account_manager::set_active_uin(tui_uin);
    let tui_db = store::db_path_for_account(tui_uin);
    if let Some(port) = api_port {
        let shared = std::sync::Arc::new(tokio::sync::Mutex::new(s.clone()));
        println!("🌐 REST API & MCP HTTP server đang lắng nghe tại http://127.0.0.1:{port}/api/v1/status");
        let api_db = tui_db.clone();
        tokio::spawn(async move {
            let _ = api_mcp::run_local_http_server(shared, port, api_db).await;
        });
    }
    let mut initial_threads = chat::load_threads_cache_for(tui_uin);
    store::load_history_into_threads(&tui_db, &mut initial_threads, 200);
    if s.login.is_some() && server_ok && !offline_mode {
        match chat::get_friends(&s).await {
            Ok(list) => {
                for ft in list {
                    if let Some(ex) = initial_threads.iter_mut().find(|t| t.id == ft.id) {
                        if !ft.name.is_empty() {
                            ex.name = ft.name;
                        }
                        ex.is_group = ex.is_group || ft.is_group;
                    } else {
                        initial_threads.push(ft);
                    }
                }
                let mut poll_state = chat::PollState::default();
                if let Err(e) =
                    chat::poll_new_messages(&s, &mut poll_state, &mut initial_threads).await
                {
                    crate::logger::log_error("main::poll_new_messages", &e.to_string());
                    eprintln!("! Lỗi tải tin nhắn gần nhất: {e}");
                }
            }
            Err(e) => {
                crate::logger::log_error("main::get_friends", &e.to_string());
                eprintln!("! Lỗi tải danh sách bạn bè: {e}");
            }
        }
    }

    let mut tui_app = tui::TuiApp::new(&mut s, initial_threads);
    if let Some(ref want) = thread_arg {
        if tui_app.select_thread_by_id(want) {
            println!("✓ Đã mở hội thoại: {want}");
        } else {
            eprintln!("! Không tìm thấy hội thoại: {want}");
        }
    }
    tui::run_tui(tui_app).await?;

    Ok(())
    })
}

fn perform_cli_logout_in(data_path: &std::path::Path) -> Result<usize> {
    let removed = account_manager::wipe_all_saved_session_credentials_in(data_path)?;
    account_manager::remove_legacy_shared_caches_in(data_path);
    Ok(removed)
}

/// Command-line modes that decide whether this launch ends in the GUI.
#[derive(Debug, Default, Clone, Copy)]
struct LaunchFlags {
    gui: bool,
    tui: bool,
    qr: bool,
    logout: bool,
    mcp: bool,
    migrate_zalo_pc: bool,
    agent: bool,
    tg_bridge: bool,
    /// `--api-only` with a port: the headless REST server, which returns before the GUI.
    headless_api: bool,
    phone: bool,
}

impl LaunchFlags {
    /// Whether `main` reaches the GUI branch, so this launch must hold the single-instance
    /// lock. Mirrors the early returns in `main`: agent, Telegram bridge, MCP and the
    /// headless API server return first whatever `--gui` says; a bare `--logout` returns
    /// after deleting the session.
    fn launches_gui(self) -> bool {
        if self.agent || self.tg_bridge || self.mcp || self.headless_api || self.migrate_zalo_pc {
            return false;
        }
        if self.logout && !self.gui && !self.tui && !self.qr {
            return false;
        }
        self.gui || !(self.tui || self.qr || self.phone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_stale_old_exe_removes_only_sibling_exe_old() {
        let dir = std::env::temp_dir().join(format!(
            "ctdozlite_main_old_exe_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("ctdozlite.exe");
        let old = exe.with_extension("exe.old");
        let keep = dir.join("keep.txt");
        std::fs::write(&exe, b"MZnew").unwrap();
        std::fs::write(&old, b"MZold").unwrap();
        std::fs::write(&keep, b"ok").unwrap();

        cleanup_stale_old_exe_at(&exe);
        assert!(!old.exists(), "stale .exe.old should be removed on startup");
        assert!(exe.exists(), "running .exe must stay untouched");
        assert!(keep.exists(), "unrelated sibling file must stay untouched");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn perform_cli_logout_wipes_all_saved_credentials_and_legacy_caches() {
        let dir = std::env::temp_dir().join(format!(
            "ctdozlite_cli_logout_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let accounts = dir.join("accounts");
        std::fs::create_dir_all(&accounts).unwrap();

        let session = dir.join("session.json");
        let app_lock = dir.join("app_lock.json");
        let acct1 = accounts.join("111.json");
        let acct2 = accounts.join("222.json");
        let acct1_threads = accounts.join("111_threads.json");
        let acct1_db = accounts.join("111_history.db");
        let legacy_threads = dir.join("threads_cache.json");
        let legacy_db = dir.join("zalo_history.db");

        for p in [
            &session,
            &app_lock,
            &acct1,
            &acct2,
            &acct1_threads,
            &acct1_db,
            &legacy_threads,
            &legacy_db,
        ] {
            std::fs::write(p, b"test").unwrap();
        }

        let removed = perform_cli_logout_in(&dir).unwrap();
        assert_eq!(removed, 4);
        assert!(!session.exists());
        assert!(!app_lock.exists());
        assert!(!acct1.exists());
        assert!(!acct2.exists());
        assert!(!legacy_threads.exists());
        assert!(!legacy_db.exists());
        assert!(acct1_threads.exists());
        assert!(acct1_db.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
