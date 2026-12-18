//! Photo, video, and general file attachment upload pipeline (standard & HD).

use anyhow::Result;
use serde_json::{json, Value};

use super::{
    is_authoritative_photo_url, next_client_message_id, pick_str, ChatMessage, MediaGroupLayout,
};
use crate::session::Session;

/// Format a byte count into a human-readable size string (e.g. `"1.4 MB"`, `"320.0 KB"`).
pub fn format_file_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

/// Compute the lowercase hex MD5 checksum of a file on disk by streaming in 64 KiB chunks.
pub fn md5_hex_file(path: &std::path::Path) -> std::io::Result<String> {
    use md5::{Digest, Md5};
    use std::io::Read;

    let mut file = std::fs::File::open(path)?;
    let mut h = Md5::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    let out = h.finalize();
    Ok(out.iter().fold(String::with_capacity(32), |mut acc, b| {
        use std::fmt::Write;
        let _ = write!(acc, "{b:02x}");
        acc
    }))
}

/// Read up to `max_len` bytes from `file` into `buf`, looping across short reads until
/// either `max_len` bytes are collected or EOF is reached.
pub fn read_file_chunk(
    file: &mut std::fs::File,
    buf: &mut Vec<u8>,
    max_len: usize,
) -> std::io::Result<usize> {
    use std::io::Read;

    buf.clear();
    if buf.capacity() < max_len {
        buf.reserve(max_len - buf.capacity());
    }
    buf.resize(max_len, 0);
    let mut total = 0usize;
    while total < max_len {
        let n = file.read(&mut buf[total..])?;
        if n == 0 {
            break;
        }
        total += n;
    }
    buf.truncate(total);
    Ok(total)
}

/// How long `send_attachment` waits for the `file_done` control event of an async file upload.
pub(super) const FILE_DONE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);
/// How long an unclaimed `file_done` event is kept for a waiter that registers late.
const FILE_DONE_EARLY_TTL: std::time::Duration = std::time::Duration::from_secs(120);

/// Async file uploads waiting for their `act_type: "file_done"` control event, keyed by `fileId`.
///
/// `asyncfile/upload` only returns a `fileId`; Zalo pushes the final `fileUrl` later over the
/// WebSocket (`cmd 601`) or `lp_control`, and `asyncfile/msg` is rejected without it.
#[derive(Default)]
struct FileDoneRegistry {
    waiters: std::collections::HashMap<String, tokio::sync::oneshot::Sender<String>>,
    /// Events that arrived before their waiter registered (`fileId` -> (`fileUrl`, received at)).
    early: std::collections::HashMap<String, (String, std::time::Instant)>,
}

static FILE_DONE_REGISTRY: std::sync::LazyLock<std::sync::Mutex<FileDoneRegistry>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(FileDoneRegistry::default()));

/// Timeout used when `send_attachment` spawns its own temporary passive WebSocket listener.
const FILE_DONE_STANDALONE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(25);

/// Set once any control-event consumer (WebSocket or `lp_control` poll) feeds `file_done` events,
/// so front-ends without one (TUI/CLI) can fall back to a temporary passive listener.
static FILE_DONE_LISTENER_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Mark whether an external control-event listener (GUI WebSocket or `lp_control` loop) is active.
pub fn set_file_done_listener_active(active: bool) {
    FILE_DONE_LISTENER_ACTIVE.store(active, std::sync::atomic::Ordering::Relaxed);
}

fn file_id_key(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Parse `act_type: "file_done"` items (`{fileId, data: {url}}`) into `(fileId, fileUrl)` pairs,
/// unwrapping up to two nested `data` objects (`{"data": {"controls": [...]}}`).
pub fn extract_file_done_controls(data_node: &Value) -> Vec<(String, String)> {
    let mut node = data_node;
    for _ in 0..2 {
        if node.get("controls").is_some() || node.is_array() {
            break;
        }
        if node.get("act_type").and_then(Value::as_str) == Some("file_done") {
            break;
        }
        if let Some(inner) = node
            .get("data")
            .filter(|v| v.is_object() || v.is_array())
        {
            node = inner;
        } else {
            break;
        }
    }

    let mut candidates: Vec<&Value> = Vec::new();
    if let Some(arr) = node.get("controls").and_then(Value::as_array) {
        candidates.extend(arr.iter());
    } else if let Some(arr) = node.as_array() {
        for item in arr {
            if let Some(sub) = item.get("controls").and_then(Value::as_array) {
                candidates.extend(sub.iter());
            } else {
                candidates.push(item);
            }
        }
    } else {
        candidates.push(node);
    }

    let mut out = Vec::new();
    for item in candidates {
        let c = item.get("content").unwrap_or(item);
        if c.get("act_type").and_then(Value::as_str) != Some("file_done") {
            continue;
        }
        let raw_data = c.get("data").unwrap_or(&Value::Null);
        let parsed_data: Value;
        let d = if let Some(s) = raw_data.as_str() {
            parsed_data = serde_json::from_str::<Value>(s).unwrap_or(Value::Null);
            &parsed_data
        } else {
            raw_data
        };
        let Some(file_id) = c
            .get("fileId")
            .or_else(|| d.get("fileId"))
            .and_then(file_id_key)
        else {
            continue;
        };
        let Some(url) = pick_str(d, &["url", "fileUrl", "href", "normalUrl", "hdUrl"])
            .or_else(|| pick_str(c, &["fileUrl", "url", "href"]))
        else {
            continue;
        };
        out.push((file_id, url));
    }
    out
}

fn record_file_done_controls(data_node: &Value) {
    let events = extract_file_done_controls(data_node);
    if events.is_empty() {
        return;
    }
    let Ok(mut reg) = FILE_DONE_REGISTRY.lock() else {
        crate::logger::log_error("chat::file_done", "registry mutex poisoned");
        return;
    };
    reg.early
        .retain(|_, (_, at)| at.elapsed() < FILE_DONE_EARLY_TTL);
    for (file_id, url) in events {
        match reg.waiters.remove(&file_id) {
            Some(tx) => {
                let _ = tx.send(url);
            }
            None => {
                reg.early.insert(file_id, (url, std::time::Instant::now()));
            }
        }
    }
}

/// Resolve pending async file uploads from a decrypted control payload (WebSocket `cmd 601` or
/// `lp_control`). Unclaimed events are kept briefly for uploads whose waiter registers late.
pub fn dispatch_file_done_controls(data_node: &Value) {
    FILE_DONE_LISTENER_ACTIVE.store(true, std::sync::atomic::Ordering::Relaxed);
    record_file_done_controls(data_node);
}

fn register_file_done_waiter(file_id: &str) -> tokio::sync::oneshot::Receiver<String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    match FILE_DONE_REGISTRY.lock() {
        Ok(mut reg) => match reg.early.remove(file_id) {
            Some((url, _)) => {
                let _ = tx.send(url);
            }
            None => {
                reg.waiters.insert(file_id.to_string(), tx);
            }
        },
        // Dropping `tx` makes the receiver resolve immediately with an error.
        Err(_) => crate::logger::log_error("chat::file_done", "registry mutex poisoned"),
    }
    rx
}

/// Register a waiter and resolve `file_done` via the active listener or, in standalone CLI/TUI
/// runs without a listener, a short-lived passive WebSocket when authenticated.
pub(super) async fn await_or_listen_file_done(
    s: &Session,
    file_id: &str,
    timeout: std::time::Duration,
) -> Option<String> {
    let rx = register_file_done_waiter(file_id);
    if FILE_DONE_LISTENER_ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
        let res = tokio::time::timeout(timeout, rx).await;
        if let Ok(mut reg) = FILE_DONE_REGISTRY.lock() {
            reg.waiters.remove(file_id);
        }
        return res.ok().and_then(Result::ok);
    }

    let has_sek = s.zpw_sek.as_deref().is_some_and(|k| !k.trim().is_empty());
    if s.login.is_none() || !has_sek {
        if let Ok(mut reg) = FILE_DONE_REGISTRY.lock() {
            reg.waiters.remove(file_id);
        }
        return None;
    }

    let mut ws_rx = crate::socket::spawn_passive(s.clone());
    let helper = tokio::spawn(async move {
        while let Some(ev) = ws_rx.recv().await {
            record_file_done_controls(&ev.payload);
        }
    });
    let stand_timeout = timeout.min(FILE_DONE_STANDALONE_TIMEOUT);
    let res = tokio::time::timeout(stand_timeout, rx).await;
    helper.abort();
    if let Ok(mut reg) = FILE_DONE_REGISTRY.lock() {
        reg.waiters.remove(file_id);
    }
    res.ok().and_then(Result::ok)
}

/// Upload and send a photo, video, or general file attachment to a 1-1 or group conversation.
///
/// Implements Zalo PC 26.10.11's two-stage chunked upload (`photo_original/upload` -> `photo_original/send`
/// for images; `asyncfile/upload` -> `asyncfile/msg` for videos/files) with automatic fallback to
/// single-shot `message/photo` (`11152`) and `message/sharefile_full` (`11146`).
pub async fn send_attachment(
    s: &Session,
    to_id: &str,
    is_group: bool,
    file_path: &std::path::Path,
    caption: &str,
) -> Result<(Value, ChatMessage)> {
    send_attachment_ext(s, to_id, is_group, file_path, caption, true).await
}

fn probe_mp4_metadata(bytes: &[u8]) -> Option<(u64, u32, u32)> {
    fn read_be_u32(b: &[u8], off: usize) -> Option<u32> {
        let s = b.get(off..off + 4)?;
        Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn read_be_u64(b: &[u8], off: usize) -> Option<u64> {
        let s = b.get(off..off + 8)?;
        Some(u64::from_be_bytes([
            s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
        ]))
    }
    fn iter_boxes(buf: &[u8], mut f: impl FnMut([u8; 4], &[u8])) {
        let mut pos = 0usize;
        while pos + 8 <= buf.len() {
            let Some(size32) = read_be_u32(buf, pos) else {
                break;
            };
            let fourcc = [buf[pos + 4], buf[pos + 5], buf[pos + 6], buf[pos + 7]];
            let (hdr, total) = if size32 == 1 {
                let Some(ext) = read_be_u64(buf, pos + 8) else {
                    break;
                };
                (16usize, usize::try_from(ext).unwrap_or(buf.len() - pos))
            } else if size32 == 0 {
                (8usize, buf.len() - pos)
            } else {
                (8usize, size32 as usize)
            };
            if total < hdr {
                break;
            }
            let end = pos.saturating_add(total).min(buf.len());
            if let Some(payload) = buf.get(pos + hdr..end) {
                f(fourcc, payload);
            }
            if end <= pos {
                break;
            }
            pos = end;
        }
    }

    let mut duration_ms = 0u64;
    let mut width = 0u32;
    let mut height = 0u32;
    iter_boxes(bytes, |fourcc, payload| {
        if &fourcc == b"moov" {
            iter_boxes(payload, |sub_id, sub_payload| {
                if &sub_id == b"mvhd" && !sub_payload.is_empty() {
                    let ver = sub_payload[0];
                    if ver == 0 {
                        if let (Some(ts), Some(dur)) =
                            (read_be_u32(sub_payload, 12), read_be_u32(sub_payload, 16))
                        {
                            if ts > 0 {
                                duration_ms = (dur as u64).saturating_mul(1000) / ts as u64;
                            }
                        }
                    } else if ver == 1 {
                        if let (Some(ts), Some(dur)) =
                            (read_be_u32(sub_payload, 20), read_be_u64(sub_payload, 24))
                        {
                            if ts > 0 {
                                duration_ms = dur.saturating_mul(1000) / ts as u64;
                            }
                        }
                    }
                } else if &sub_id == b"trak" && width == 0 && height == 0 {
                    iter_boxes(sub_payload, |trak_id, trak_payload| {
                        if &trak_id == b"tkhd" && !trak_payload.is_empty() && width == 0 {
                            let ver = trak_payload[0];
                            let off = if ver == 0 { 76 } else { 88 };
                            if let (Some(w_fx), Some(h_fx)) = (
                                read_be_u32(trak_payload, off),
                                read_be_u32(trak_payload, off + 4),
                            ) {
                                let w = w_fx >> 16;
                                let h = h_fx >> 16;
                                if w > 0 && h > 0 {
                                    width = w;
                                    height = h;
                                }
                            }
                        }
                    });
                }
            });
        }
    });

    if width > 0 && height > 0 || duration_ms > 0 {
        Some((duration_ms, width, height))
    } else {
        None
    }
}

/// Scan top-level MP4 boxes on disk without reading huge `mdat` payloads into RAM,
/// loading only the `moov` box (bounded at 8 MiB) for metadata parsing.
fn probe_mp4_metadata_from_file(path: &std::path::Path) -> Option<(u64, u32, u32)> {
    use std::io::{Read, Seek, SeekFrom};

    const MAX_MOOV_BYTES: u64 = 8 * 1024 * 1024;
    let mut file = std::fs::File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    let mut pos = 0u64;
    let mut header = [0u8; 8];
    let mut ext_hdr = [0u8; 8];

    while pos.saturating_add(8) <= file_len {
        file.seek(SeekFrom::Start(pos)).ok()?;
        file.read_exact(&mut header).ok()?;
        let size32 = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let fourcc = [header[4], header[5], header[6], header[7]];
        let (hdr_len, total_len) = if size32 == 1 {
            if pos.saturating_add(16) > file_len {
                break;
            }
            file.read_exact(&mut ext_hdr).ok()?;
            (16u64, u64::from_be_bytes(ext_hdr))
        } else if size32 == 0 {
            (8u64, file_len.saturating_sub(pos))
        } else {
            (8u64, size32 as u64)
        };
        if total_len < hdr_len {
            break;
        }
        let end = pos.saturating_add(total_len).min(file_len);
        let box_len = end.saturating_sub(pos);
        if &fourcc == b"moov" && box_len <= MAX_MOOV_BYTES {
            file.seek(SeekFrom::Start(pos)).ok()?;
            let mut moov_buf = vec![0u8; box_len as usize];
            file.read_exact(&mut moov_buf).ok()?;
            return probe_mp4_metadata(&moov_buf);
        }
        if end <= pos {
            break;
        }
        pos = end;
    }
    None
}

fn safe_media_cli_path(path: &std::path::Path) -> std::borrow::Cow<'_, std::path::Path> {
    if path.is_relative() && path.as_os_str().to_string_lossy().starts_with('-') {
        std::borrow::Cow::Owned(std::path::Path::new(".").join(path))
    } else {
        std::borrow::Cow::Borrowed(path)
    }
}

fn run_media_cmd_with_timeout(
    cmd: &mut std::process::Command,
    timeout: std::time::Duration,
) -> Option<Vec<u8>> {
    use std::io::Read;
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.take(8 * 1024 * 1024).read_to_end(&mut buf);
        buf
    });
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let buf = reader.join().ok()?;
                return if status.success() { Some(buf) } else { None };
            }
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = reader.join();
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return None;
            }
        }
    }
}

fn probe_video_metadata(path: &std::path::Path) -> (u64, u32, u32) {
    if let Some((dur, w, h)) = probe_mp4_metadata_from_file(path) {
        return (
            dur,
            if w > 0 { w } else { 1280 },
            if h > 0 { h } else { 720 },
        );
    }
    let safe_path = safe_media_cli_path(path);
    let mut cmd = std::process::Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=width,height",
        "-show_entries",
        "format=duration",
        "-of",
        "default=noprint_wrappers=1:nokey=1",
        "-i",
    ])
    .arg(safe_path.as_ref());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    if let Some(stdout) = run_media_cmd_with_timeout(&mut cmd, std::time::Duration::from_secs(8)) {
        let txt = String::from_utf8_lossy(&stdout);
        let mut nums = txt.lines().filter_map(|l| l.trim().parse::<f64>().ok());
        let w = nums.next().map(|v| v as u32).unwrap_or(0);
        let h = nums.next().map(|v| v as u32).unwrap_or(0);
        let dur = nums.next().map(|v| (v * 1000.0).max(0.0) as u64).unwrap_or(0);
        if w > 0 || h > 0 || dur > 0 {
            return (
                dur,
                if w > 0 { w } else { 1280 },
                if h > 0 { h } else { 720 },
            );
        }
    }
    (0, 1280, 720)
}

fn generate_video_thumbnail_jpeg(
    video_path: &std::path::Path,
    width: u32,
    height: u32,
) -> Option<Vec<u8>> {
    let safe_path = safe_media_cli_path(video_path);
    for ss in ["00:00:00.5", "0"] {
        let mut cmd = std::process::Command::new("ffmpeg");
        cmd.args(["-y", "-ss", ss, "-i"])
            .arg(safe_path.as_ref())
            .args([
                "-vframes",
                "1",
                "-vf",
                "scale=640:-2",
                "-f",
                "image2",
                "-vcodec",
                "mjpeg",
                "-q:v",
                "4",
                "pipe:1",
            ]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        if let Some(stdout) =
            run_media_cmd_with_timeout(&mut cmd, std::time::Duration::from_secs(8))
        {
            if !stdout.is_empty() {
                return Some(stdout);
            }
        }
    }

    let (tw, th) = if height > width { (270u32, 480u32) } else { (480u32, 270u32) };
    let mut img = image::RgbImage::from_pixel(tw, th, image::Rgb([24, 30, 42]));
    let cx = (tw / 2) as i32;
    let cy = (th / 2) as i32;
    let half_h = 26i32;
    for dy in -half_h..=half_h {
        let span = ((half_h - dy.abs()) * 42) / half_h.max(1);
        for dx in -12..=(-12 + span) {
            let px = cx + dx;
            let py = cy + dy;
            if px >= 0 && px < tw as i32 && py >= 0 && py < th as i32 {
                img.put_pixel(px as u32, py as u32, image::Rgb([238, 242, 248]));
            }
        }
    }
    let mut buf = Vec::new();
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Jpeg)
        .ok()?;
    Some(buf)
}

async fn upload_video_thumbnail(
    s: &Session,
    file_host: &str,
    clean_target: &str,
    is_group: bool,
    target_type: u8,
    client_id: u64,
    jpeg_bytes: &[u8],
) -> Option<String> {
    let upload_ep = if is_group {
        "/api/group/photo_original/upload"
    } else {
        "/api/message/photo_original/upload"
    };
    let mut m = serde_json::Map::new();
    m.insert("totalChunk".into(), json!(1));
    m.insert("fileName".into(), json!("video_thumb.jpg"));
    m.insert("clientId".into(), json!(client_id.saturating_add(1)));
    m.insert("totalSize".into(), json!(jpeg_bytes.len() as u64));
    m.insert("imei".into(), json!(s.imei));
    m.insert("isE2EE".into(), json!(0));
    m.insert("jxl".into(), json!(0));
    m.insert("chunkId".into(), json!(1));
    if is_group {
        m.insert("grid".into(), json!(clean_target));
    } else {
        m.insert("toid".into(), json!(clean_target));
    }
    let params = s.encoded_params(&Value::Object(m)).ok()?;
    let url = format!(
        "{file_host}{upload_ep}?{}&params={params}&type={target_type}",
        s.common_params()
    );
    let up_raw = s
        .post_multipart(&url, "chunkContent", "video_thumb.jpg", "image/jpeg", jpeg_bytes)
        .await
        .ok()?;
    let dec = s.maybe_decrypt(up_raw, s.session_key_bytes()).await;
    let data_node = dec.get("data").unwrap_or(&dec);
    pick_str(data_node, &["normalUrl", "thumbUrl", "hdUrl", "oriUrl", "url"])
}

#[allow(clippy::too_many_arguments)]
fn build_native_video_forward_params(
    clean_target: &str,
    is_group: bool,
    client_id: u64,
    imei: &str,
    video_url: &str,
    thumb_url: &str,
    duration_ms: u64,
    width: u32,
    height: u32,
    file_size: u64,
    caption: &str,
) -> Value {
    let msg_info = json!({
        "videoUrl": video_url,
        "thumbUrl": thumb_url,
        "duration": duration_ms,
        "width": width,
        "height": height,
        "fileSize": file_size,
        "properties": {
            "color": -1,
            "size": -1,
            "type": 1003,
            "subType": 0,
            "ext": {
                "sSrcType": -1,
                "sSrcStr": "",
                "msg_warning_type": 0
            }
        },
        "title": caption.trim(),
    });
    let mut params = serde_json::Map::new();
    if is_group {
        params.insert("grid".into(), json!(clean_target));
        params.insert("visibility".into(), json!(0));
    } else {
        params.insert("toId".into(), json!(clean_target));
    }
    params.insert("clientId".into(), json!(client_id.to_string()));
    params.insert("ttl".into(), json!(0));
    params.insert("zsource".into(), json!(704));
    params.insert("msgType".into(), json!(5));
    params.insert("msgInfo".into(), json!(msg_info.to_string()));
    params.insert("imei".into(), json!(imei));
    Value::Object(params)
}

const STANDARD_PHOTO_MAX_SIDE: u32 = 1920;
const STANDARD_PHOTO_JPEG_QUALITY: u8 = 92;
const STANDARD_FALLBACK_JPEG_QUALITY: u8 = 85;
const STANDARD_JPEG_REENCODE_MIN_BYTES: u64 = 1_048_576;
const STANDARD_LOSSLESS_KEEP_MAX_BYTES: u64 = 2 * 1024 * 1024;
const ZALO_PHOTO_MAX_BYTES: u64 = 25 * 1024 * 1024;
const HD_FALLBACK_JPEG_QUALITY: u8 = 92;
const IMAGE_DECODE_MAX_ALLOC_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
enum PreparedImageSource {
    OriginalFile,
    EncodedBytes(Vec<u8>),
}

#[derive(Debug)]
struct PreparedImageUpload {
    source: PreparedImageSource,
    file_name: String,
    mime: &'static str,
    width: u32,
    height: u32,
    total_size: u64,
    is_hd: bool,
}

struct PhotoSendUrls<'a> {
    normal_url: &'a str,
    hd_url: &'a str,
    ori_url: &'a str,
    thumb_url: &'a str,
}

fn image_mime_for_ext(ext: &str) -> &'static str {
    match ext {
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        _ => "image/jpeg",
    }
}

fn replace_file_extension(file_name: &str, new_ext: &str) -> String {
    let stem = std::path::Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("photo");
    format!("{stem}.{new_ext}")
}

fn decode_image_bounded(file_path: &std::path::Path) -> Option<image::DynamicImage> {
    let mut reader = image::ImageReader::open(file_path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(IMAGE_DECODE_MAX_ALLOC_BYTES);
    reader.limits(limits);
    reader.decode().ok()
}

fn has_non_opaque_alpha(img: &image::DynamicImage) -> bool {
    if !img.color().has_alpha() {
        return false;
    }
    match img {
        image::DynamicImage::ImageRgba8(rgba) => rgba.pixels().any(|p| p.0[3] < 255),
        image::DynamicImage::ImageLumaA8(la) => la.pixels().any(|p| p.0[1] < 255),
        _ => img.to_rgba8().pixels().any(|p| p.0[3] < 255),
    }
}

fn flatten_rgb8_on_white(img: &image::DynamicImage) -> image::RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut out = image::RgbImage::new(w, h);
    for (src, dst) in rgba.pixels().zip(out.pixels_mut()) {
        let [r, g, b, a] = src.0;
        let a16 = u16::from(a);
        let inv = 255u16 - a16;
        dst.0 = [
            ((u16::from(r) * a16 + 255 * inv + 127) / 255) as u8,
            ((u16::from(g) * a16 + 255 * inv + 127) / 255) as u8,
            ((u16::from(b) * a16 + 255 * inv + 127) / 255) as u8,
        ];
    }
    out
}

fn encode_jpeg_bytes(img: &image::DynamicImage, quality: u8) -> Option<Vec<u8>> {
    let rgb = flatten_rgb8_on_white(img);
    let mut buf = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality);
    enc.encode(
        rgb.as_raw(),
        rgb.width(),
        rgb.height(),
        image::ExtendedColorType::Rgb8,
    )
    .ok()?;
    Some(buf)
}

fn encode_png_bytes(img: &image::DynamicImage) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
        .ok()?;
    Some(buf)
}

fn fit_image_within_max_bytes(
    img: &image::DynamicImage,
    max_bytes: u64,
    orig_w: u32,
    orig_h: u32,
) -> Option<(Vec<u8>, u32, u32, bool)> {
    for q in [HD_FALLBACK_JPEG_QUALITY, STANDARD_FALLBACK_JPEG_QUALITY] {
        if let Some(bytes) = encode_jpeg_bytes(img, q) {
            if bytes.len() as u64 <= max_bytes {
                return Some((bytes, orig_w, orig_h, true));
            }
        }
    }
    let longest = orig_w.max(orig_h);
    for side in [4096u32, 2560, STANDARD_PHOTO_MAX_SIDE, 1280] {
        if side >= longest {
            continue;
        }
        let resized = img.resize(side, side, image::imageops::FilterType::Lanczos3);
        let (rw, rh) = (resized.width(), resized.height());
        if let Some(bytes) = encode_jpeg_bytes(&resized, STANDARD_FALLBACK_JPEG_QUALITY) {
            if bytes.len() as u64 <= max_bytes {
                return Some((bytes, rw, rh, false));
            }
        }
    }
    None
}

fn reencode_photo_for_server_compat(
    file_path: &std::path::Path,
    file_name: &str,
    is_hd: bool,
    prefer_lossless_png: bool,
    max_bytes: u64,
) -> Option<PreparedImageUpload> {
    let img = decode_image_bounded(file_path)?;
    let (w, h) = (img.width(), img.height());
    if is_hd || prefer_lossless_png || has_non_opaque_alpha(&img) {
        if let Some(png) = encode_png_bytes(&img) {
            if png.len() as u64 <= max_bytes {
                let size = png.len() as u64;
                return Some(PreparedImageUpload {
                    source: PreparedImageSource::EncodedBytes(png),
                    file_name: replace_file_extension(file_name, "png"),
                    mime: "image/png",
                    width: w,
                    height: h,
                    total_size: size,
                    is_hd,
                });
            }
        }
    }
    let (jpeg, fw, fh, kept_dims) = fit_image_within_max_bytes(&img, max_bytes, w, h)?;
    let size = jpeg.len() as u64;
    Some(PreparedImageUpload {
        source: PreparedImageSource::EncodedBytes(jpeg),
        file_name: replace_file_extension(file_name, "jpg"),
        mime: "image/jpeg",
        width: fw,
        height: fh,
        total_size: size,
        is_hd: is_hd && kept_dims,
    })
}

fn prepare_image_upload_with_cap(
    file_path: &std::path::Path,
    file_name: &str,
    ext: &str,
    orig_size: u64,
    is_original_hd: bool,
    max_bytes: u64,
) -> PreparedImageUpload {
    let (orig_w, orig_h) = image::image_dimensions(file_path).unwrap_or((800, 600));
    let orig_mime = image_mime_for_ext(ext);
    let original = || PreparedImageUpload {
        source: PreparedImageSource::OriginalFile,
        file_name: file_name.to_string(),
        mime: orig_mime,
        width: orig_w,
        height: orig_h,
        total_size: orig_size,
        is_hd: is_original_hd,
    };

    if ext == "gif" {
        return original();
    }

    if is_original_hd {
        if ext == "bmp" {
            return reencode_photo_for_server_compat(file_path, file_name, true, true, max_bytes)
                .unwrap_or_else(original);
        }
        if orig_size <= max_bytes {
            return original();
        }
        if let Some(img) = decode_image_bounded(file_path) {
            let (dw, dh) = (img.width(), img.height());
            if let Some((jpeg, fw, fh, kept_dims)) =
                fit_image_within_max_bytes(&img, max_bytes, dw, dh)
            {
                let size = jpeg.len() as u64;
                return PreparedImageUpload {
                    source: PreparedImageSource::EncodedBytes(jpeg),
                    file_name: replace_file_extension(file_name, "jpg"),
                    mime: "image/jpeg",
                    width: fw,
                    height: fh,
                    total_size: size,
                    is_hd: kept_dims,
                };
            }
        }
        return original();
    }

    let needs_resize = orig_w.max(orig_h) > STANDARD_PHOTO_MAX_SIDE;
    let small_screen_budget =
        !needs_resize && orig_size <= max_bytes.min(STANDARD_LOSSLESS_KEEP_MAX_BYTES);
    if small_screen_budget && matches!(ext, "png" | "webp" | "jpg" | "jpeg") {
        return original();
    }
    if !needs_resize && ext == "bmp" {
        let bmp_png_cap = max_bytes.min(STANDARD_LOSSLESS_KEEP_MAX_BYTES);
        if let Some(compat) =
            reencode_photo_for_server_compat(file_path, file_name, false, true, bmp_png_cap)
        {
            return compat;
        }
    }

    let is_jpeg = matches!(ext, "jpg" | "jpeg");
    let should_inspect = needs_resize
        || ext == "bmp"
        || orig_size > max_bytes
        || !is_jpeg
        || orig_size > STANDARD_JPEG_REENCODE_MIN_BYTES;
    if !should_inspect {
        return original();
    }
    let Some(img) = decode_image_bounded(file_path) else {
        return original();
    };
    let (decoded_w, decoded_h) = (img.width(), img.height());
    let working = if decoded_w.max(decoded_h) > STANDARD_PHOTO_MAX_SIDE {
        img.resize(
            STANDARD_PHOTO_MAX_SIDE,
            STANDARD_PHOTO_MAX_SIDE,
            image::imageops::FilterType::Lanczos3,
        )
    } else {
        img
    };
    let (out_w, out_h) = (working.width(), working.height());
    let resized = out_w != decoded_w || out_h != decoded_h;

    if has_non_opaque_alpha(&working) {
        if resized || orig_size > max_bytes {
            if let Some(png) = encode_png_bytes(&working) {
                if png.len() as u64 <= max_bytes {
                    let size = png.len() as u64;
                    return PreparedImageUpload {
                        source: PreparedImageSource::EncodedBytes(png),
                        file_name: replace_file_extension(file_name, "png"),
                        mime: "image/png",
                        width: out_w,
                        height: out_h,
                        total_size: size,
                        is_hd: false,
                    };
                }
            }
            if orig_size > max_bytes {
                if let Some((jpeg, fw, fh, _)) =
                    fit_image_within_max_bytes(&working, max_bytes, out_w, out_h)
                {
                    let size = jpeg.len() as u64;
                    return PreparedImageUpload {
                        source: PreparedImageSource::EncodedBytes(jpeg),
                        file_name: replace_file_extension(file_name, "jpg"),
                        mime: "image/jpeg",
                        width: fw,
                        height: fh,
                        total_size: size,
                        is_hd: false,
                    };
                }
            }
        }
        return original();
    }

    if let Some(jpeg) = encode_jpeg_bytes(&working, STANDARD_PHOTO_JPEG_QUALITY) {
        let jlen = jpeg.len() as u64;
        if jlen <= max_bytes
            && (resized || ext == "bmp" || orig_size > max_bytes || jlen < orig_size)
        {
            return PreparedImageUpload {
                source: PreparedImageSource::EncodedBytes(jpeg),
                file_name: replace_file_extension(file_name, "jpg"),
                mime: "image/jpeg",
                width: out_w,
                height: out_h,
                total_size: jlen,
                is_hd: false,
            };
        }
        if jlen > max_bytes {
            if let Some((bytes, fw, fh, _)) =
                fit_image_within_max_bytes(&working, max_bytes, out_w, out_h)
            {
                let size = bytes.len() as u64;
                return PreparedImageUpload {
                    source: PreparedImageSource::EncodedBytes(bytes),
                    file_name: replace_file_extension(file_name, "jpg"),
                    mime: "image/jpeg",
                    width: fw,
                    height: fh,
                    total_size: size,
                    is_hd: false,
                };
            }
        }
    }
    original()
}

#[allow(clippy::too_many_arguments)]
fn build_photo_upload_params(
    clean_target: &str,
    is_group: bool,
    file_name: &str,
    client_id: u64,
    total_size: u64,
    total_chunks: u64,
    chunk_id: u64,
    imei: &str,
) -> serde_json::Map<String, Value> {
    let mut m = serde_json::Map::new();
    m.insert("totalChunk".into(), json!(total_chunks));
    m.insert("fileName".into(), json!(file_name));
    m.insert("clientId".into(), json!(client_id));
    m.insert("totalSize".into(), json!(total_size));
    m.insert("imei".into(), json!(imei));
    m.insert("isE2EE".into(), json!(0));
    m.insert("jxl".into(), json!(0));
    m.insert("chunkId".into(), json!(chunk_id));
    if is_group {
        m.insert("grid".into(), json!(clean_target));
    } else {
        m.insert("toid".into(), json!(clean_target));
    }
    m
}

#[allow(clippy::too_many_arguments)]
fn build_photo_send_params(
    clean_target: &str,
    is_group: bool,
    photo_id: &str,
    client_id: u64,
    caption: &str,
    width: u32,
    height: u32,
    hd_size: u64,
    is_hd: bool,
    urls: PhotoSendUrls<'_>,
    layout: Option<&MediaGroupLayout>,
    imei: &str,
    mention_info_json: Option<&str>,
) -> (serde_json::Map<String, Value>, bool) {
    let pid_val = photo_id
        .parse::<u64>()
        .map(|n| json!(n))
        .unwrap_or_else(|_| json!(photo_id));
    let mut send_obj = serde_json::Map::new();
    send_obj.insert("photoId".into(), pid_val);
    send_obj.insert("clientId".into(), json!(client_id));
    send_obj.insert("desc".into(), json!(caption));
    send_obj.insert("width".into(), json!(width));
    send_obj.insert("height".into(), json!(height));
    send_obj.insert("rawUrl".into(), json!(urls.normal_url));
    send_obj.insert("hdUrl".into(), json!(urls.hd_url));
    send_obj.insert("thumbUrl".into(), json!(urls.thumb_url));
    send_obj.insert(
        "oriUrl".into(),
        json!(if is_hd {
            urls.ori_url
        } else {
            urls.normal_url
        }),
    );
    send_obj.insert("normalUrl".into(), json!(urls.normal_url));
    send_obj.insert("hdSize".into(), json!(if is_hd { hd_size } else { 0 }));
    send_obj.insert("isHD".into(), json!(if is_hd { 1 } else { 0 }));
    send_obj.insert("hd".into(), json!(if is_hd { 1 } else { 0 }));
    send_obj.insert("isOriginal".into(), json!(if is_hd { 1 } else { 0 }));
    send_obj.insert("zsource".into(), json!(-1));
    send_obj.insert("jcp".into(), json!("{\"convertible\":true}"));
    send_obj.insert("imei".into(), json!(imei));
    let mut joined_album = false;
    if let Some(layout) = layout {
        layout.apply_to(&mut send_obj);
        joined_album = true;
    }
    if is_group {
        send_obj.insert("grid".into(), json!(clean_target));
        send_obj.insert("visibility".into(), json!(0));
        if !joined_album {
            if let Some(info) = mention_info_json.filter(|s| !s.is_empty()) {
                send_obj.insert("mentionInfo".into(), json!(info));
            }
        }
    } else {
        send_obj.insert("toid".into(), json!(clean_target));
    }
    (send_obj, joined_album)
}

#[allow(clippy::too_many_arguments)]
async fn upload_photo_chunks(
    s: &Session,
    file_host: &str,
    upload_ep: &str,
    clean_target: &str,
    is_group: bool,
    target_type: u8,
    client_id: u64,
    prepared: &PreparedImageUpload,
    upload_file: &mut std::fs::File,
    chunk_size: usize,
) -> Result<Value> {
    use std::io::{Seek, SeekFrom};

    let total_chunks = prepared.total_size.div_ceil(chunk_size as u64).max(1);
    let mut last_up_dec = Value::Null;
    match &prepared.source {
        PreparedImageSource::OriginalFile => {
            upload_file.seek(SeekFrom::Start(0))?;
            let mut chunk_buf = Vec::new();
            for chunk_id in 1..=total_chunks {
                let read_len = read_file_chunk(upload_file, &mut chunk_buf, chunk_size)?;
                if read_len == 0 {
                    break;
                }
                let m = build_photo_upload_params(
                    clean_target,
                    is_group,
                    &prepared.file_name,
                    client_id,
                    prepared.total_size,
                    total_chunks,
                    chunk_id,
                    &s.imei,
                );
                let params = s.encoded_params(&Value::Object(m))?;
                let url = format!(
                    "{file_host}{upload_ep}?{}&params={params}&type={target_type}",
                    s.common_params()
                );
                let up_raw = s
                    .post_multipart(
                        &url,
                        "chunkContent",
                        &prepared.file_name,
                        prepared.mime,
                        &chunk_buf,
                    )
                    .await?;
                last_up_dec = s.maybe_decrypt(up_raw, s.session_key_bytes()).await;
            }
        }
        PreparedImageSource::EncodedBytes(bytes) => {
            for (idx, chunk) in bytes.chunks(chunk_size).enumerate() {
                let chunk_id = idx as u64 + 1;
                let m = build_photo_upload_params(
                    clean_target,
                    is_group,
                    &prepared.file_name,
                    client_id,
                    prepared.total_size,
                    total_chunks,
                    chunk_id,
                    &s.imei,
                );
                let params = s.encoded_params(&Value::Object(m))?;
                let url = format!(
                    "{file_host}{upload_ep}?{}&params={params}&type={target_type}",
                    s.common_params()
                );
                let up_raw = s
                    .post_multipart(
                        &url,
                        "chunkContent",
                        &prepared.file_name,
                        prepared.mime,
                        chunk,
                    )
                    .await?;
                last_up_dec = s.maybe_decrypt(up_raw, s.session_key_bytes()).await;
            }
        }
    }
    Ok(last_up_dec)
}

fn resolve_uploaded_photo_urls(
    upload_data: &Value,
    send_data: Option<&Value>,
    file_path: &std::path::Path,
    is_hd: bool,
) -> (String, String, Option<String>) {
    let normal_url =
        pick_str(upload_data, &["normalUrl", "hdUrl", "oriUrl", "url"]).unwrap_or_default();
    let hd_url = pick_str(upload_data, &["hdUrl", "oriUrl", "normalUrl"])
        .unwrap_or_else(|| normal_url.clone());
    let ori_url = pick_str(upload_data, &["oriUrl", "hdUrl", "normalUrl"])
        .unwrap_or_else(|| normal_url.clone());
    let thumb_url = pick_str(upload_data, &["thumbUrl", "normalUrl", "hdUrl"])
        .unwrap_or_else(|| normal_url.clone());
    let server_ori = pick_str(upload_data, &["oriUrl", "hdUrl"])
        .or_else(|| send_data.and_then(|d| pick_str(d, &["oriUrl", "hdUrl", "hd"])))
        .filter(|u| is_authoritative_photo_url(u));
    let final_thumb = if !thumb_url.is_empty() {
        thumb_url
    } else {
        format!("local://{}", file_path.display())
    };
    let final_url = if is_hd && !ori_url.is_empty() {
        ori_url
    } else if !hd_url.is_empty() {
        hd_url
    } else if !normal_url.is_empty() {
        normal_url
    } else {
        file_path.display().to_string()
    };
    let photo_original_url = if is_hd {
        server_ori
    } else {
        server_ori.filter(|u| u != &final_url)
    };
    (final_url, final_thumb, photo_original_url)
}

/// [`send_attachment`] with an explicit HD flag and no album membership.
pub async fn send_attachment_ext(
    s: &Session,
    to_id: &str,
    is_group: bool,
    file_path: &std::path::Path,
    caption: &str,
    is_original_hd: bool,
) -> Result<(Value, ChatMessage)> {
    send_attachment_in_layout(s, to_id, is_group, file_path, caption, is_original_hd, None).await
}

/// Upload and send one attachment; when `layout` is set and the file is a photo sent via
/// `photo_original/send`, it joins that album. Videos, files and the single-shot photo
/// fallback ignore `layout`.
///
/// # Errors
/// Returns an error when not logged in, the file is unreadable or empty, or every upload
/// and send path fails.
pub async fn send_attachment_in_layout(
    s: &Session,
    to_id: &str,
    is_group: bool,
    file_path: &std::path::Path,
    caption: &str,
    is_original_hd: bool,
    layout: Option<&MediaGroupLayout>,
) -> Result<(Value, ChatMessage)> {
    send_attachment_in_layout_with_client_id(
        s,
        to_id,
        is_group,
        file_path,
        caption,
        is_original_hd,
        layout,
        None,
    )
    .await
}

/// Upload and send one attachment with an explicit caller-provided `client_id` so the GUI can
/// correlate an optimistic pending card with the acknowledged server message.
#[allow(clippy::too_many_arguments)]
pub async fn send_attachment_in_layout_with_client_id(
    s: &Session,
    to_id: &str,
    is_group: bool,
    file_path: &std::path::Path,
    caption: &str,
    is_original_hd: bool,
    layout: Option<&MediaGroupLayout>,
    client_id_override: Option<u64>,
) -> Result<(Value, ChatMessage)> {
    send_attachment_in_layout_with_client_id_and_mentions(
        s,
        to_id,
        is_group,
        file_path,
        caption,
        is_original_hd,
        layout,
        client_id_override,
        &[],
    )
    .await
}

/// Upload and send one attachment with an explicit caller-provided `client_id` and group mentions.
#[allow(clippy::too_many_arguments)]
pub async fn send_attachment_in_layout_with_client_id_and_mentions(
    s: &Session,
    to_id: &str,
    is_group: bool,
    file_path: &std::path::Path,
    caption: &str,
    is_original_hd: bool,
    layout: Option<&MediaGroupLayout>,
    client_id_override: Option<u64>,
    mentions: &[crate::chat::MentionTarget],
) -> Result<(Value, ChatMessage)> {
    if s.login.is_none() {
        anyhow::bail!("chưa đăng nhập");
    }
    let mut upload_file = std::fs::File::open(file_path)?;
    let total_size = upload_file.metadata()?.len();
    if total_size == 0 {
        anyhow::bail!("Tập tin rỗng (0 byte)");
    }
    let file_name = file_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("attachment.bin")
        .to_string();
    let ext = file_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let is_image = matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
    );
    let is_video = matches!(ext.as_str(), "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v");

    let file_host = if s.domains.file.is_empty() {
        "https://tt-files-wpa.zaloapp.com"
    } else {
        s.domains.file.trim_end_matches('/')
    };
    let clean_target = if is_group {
        to_id
            .trim_start_matches("group_")
            .trim_start_matches('g')
            .trim_start_matches('G')
    } else {
        to_id
    };
    let client_id = client_id_override.unwrap_or_else(next_client_message_id);
    let chunk_size: usize = 1_048_576;
    let total_chunks = total_size.div_ceil(chunk_size as u64).max(1);
    let target_type = if is_group { 11 } else { 2 };

    if is_image {
        let mut prepared = prepare_image_upload_with_cap(
            file_path,
            &file_name,
            &ext,
            total_size,
            is_original_hd,
            ZALO_PHOTO_MAX_BYTES,
        );
        let upload_ep = if is_group {
            "/api/group/photo_original/upload"
        } else {
            "/api/message/photo_original/upload"
        };

        let mut last_up_dec = upload_photo_chunks(
            s,
            file_host,
            upload_ep,
            clean_target,
            is_group,
            target_type,
            client_id,
            &prepared,
            &mut upload_file,
            chunk_size,
        )
        .await?;

        let has_upload_urls = |dec: &Value| -> bool {
            let d = dec.get("data").unwrap_or(dec);
            pick_str(d, &["photoId", "clientFileId"]).is_some()
                && pick_str(d, &["normalUrl", "hdUrl", "oriUrl", "url"])
                    .is_some_and(|u| !u.is_empty())
        };
        if !has_upload_urls(&last_up_dec) && matches!(prepared.mime, "image/webp" | "image/bmp") {
            if let Some(compat) = reencode_photo_for_server_compat(
                file_path,
                &file_name,
                is_original_hd,
                true,
                ZALO_PHOTO_MAX_BYTES,
            ) {
                prepared = compat;
                last_up_dec = upload_photo_chunks(
                    s,
                    file_host,
                    upload_ep,
                    clean_target,
                    is_group,
                    target_type,
                    client_id,
                    &prepared,
                    &mut upload_file,
                    chunk_size,
                )
                .await?;
            }
        }

        let data_node = last_up_dec.get("data").unwrap_or(&last_up_dec);
        let photo_id = pick_str(data_node, &["photoId", "clientFileId"]);
        let normal_url =
            pick_str(data_node, &["normalUrl", "hdUrl", "oriUrl", "url"]).unwrap_or_default();
        let hd_url = pick_str(data_node, &["hdUrl", "oriUrl", "normalUrl"])
            .unwrap_or_else(|| normal_url.clone());
        let ori_url = pick_str(data_node, &["oriUrl", "hdUrl", "normalUrl"])
            .unwrap_or_else(|| normal_url.clone());
        let thumb_url = pick_str(data_node, &["thumbUrl", "normalUrl", "hdUrl"])
            .unwrap_or_else(|| normal_url.clone());
        let server_hd_size = data_node
            .get("hdSize")
            .and_then(|v| v.as_u64().or_else(|| v.as_str()?.trim().parse().ok()))
            .filter(|&n| n > 0)
            .unwrap_or(prepared.total_size);
        let small_lossless_preserved = prepared.width.max(prepared.height)
            <= STANDARD_PHOTO_MAX_SIDE
            && prepared.total_size <= STANDARD_LOSSLESS_KEEP_MAX_BYTES
            && (matches!(prepared.source, PreparedImageSource::OriginalFile)
                || prepared.mime == "image/png");
        let effective_hd = (is_original_hd && prepared.is_hd) || small_lossless_preserved;

        let mut joined_album = false;
        let send_resp = if let Some(pid) = photo_id.filter(|_| !normal_url.is_empty()) {
            let send_ep = if is_group {
                "/api/group/photo_original/send"
            } else {
                "/api/message/photo_original/send"
            };
            let wire_mentions = if is_group && layout.is_none() {
                crate::chat::resolve_outgoing_mentions(caption, mentions)
            } else {
                Vec::new()
            };
            let mention_info_json = (!wire_mentions.is_empty())
                .then(|| crate::chat::format_mention_info_json(&wire_mentions));
            let (send_obj, album_ok) = build_photo_send_params(
                clean_target,
                is_group,
                &pid,
                client_id,
                caption,
                prepared.width,
                prepared.height,
                server_hd_size,
                effective_hd,
                PhotoSendUrls {
                    normal_url: &normal_url,
                    hd_url: &hd_url,
                    ori_url: &ori_url,
                    thumb_url: &thumb_url,
                },
                layout,
                &s.imei,
                mention_info_json.as_deref(),
            );
            joined_album = album_ok;
            let params = s.encoded_params(&Value::Object(send_obj))?;
            let url = format!("{file_host}{send_ep}?{}", s.common_params());
            let r = s.post_form(&url, format!("params={params}")).await?;
            s.maybe_decrypt(r, s.session_key_bytes()).await
        } else {
            let single_ep = if is_group {
                "/api/group/sendpt"
            } else {
                "/api/message/photo"
            };
            let mut body_obj = serde_json::Map::new();
            body_obj.insert("clientId".into(), json!(client_id));
            body_obj.insert("desc".into(), json!(caption));
            body_obj.insert("width".into(), json!(prepared.width));
            body_obj.insert("height".into(), json!(prepared.height));
            body_obj.insert("imei".into(), json!(s.imei));
            if is_group {
                body_obj.insert("grid".into(), json!(clean_target));
                body_obj.insert("visibility".into(), json!(0));
            } else {
                body_obj.insert("toid".into(), json!(clean_target));
            }
            let params = s.encoded_params(&Value::Object(body_obj))?;
            let url = format!(
                "{file_host}{single_ep}?{}&params={params}&type={target_type}",
                s.common_params()
            );
            let fallback_owned;
            let fallback_bytes: &[u8] = match &prepared.source {
                PreparedImageSource::OriginalFile => {
                    fallback_owned = std::fs::read(file_path)?;
                    &fallback_owned
                }
                PreparedImageSource::EncodedBytes(bytes) => bytes.as_slice(),
            };
            let r = s
                .post_multipart(
                    &url,
                    "fileContent",
                    &prepared.file_name,
                    prepared.mime,
                    fallback_bytes,
                )
                .await?;
            s.maybe_decrypt(r, s.session_key_bytes()).await
        };

        if let Some(code) = send_resp.get("error_code").and_then(Value::as_i64) {
            if code != 0 {
                let msg = send_resp
                    .get("error_message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                return Err(crate::session::SessionError::new(code, msg).into());
            }
        }

        let (final_url, final_thumb, photo_original_url) = resolve_uploaded_photo_urls(
            data_node,
            send_resp.get("data"),
            file_path,
            effective_hd,
        );
        let cache_key = format!("thumb_{}", crate::crypto::md5_hex(&final_thumb));
        let cache_dest =
            crate::account_manager::ensure_media_cache_dir().join(format!("{cache_key}.png"));
        let photos_dir = crate::storage_manager::ensure_media_category_dir(
            s.login
                .as_ref()
                .map(|l| l.uin.as_str())
                .unwrap_or_default(),
            crate::storage_manager::MediaCategory::Photos,
        );
        let write_prepared_cache = |dest: std::path::PathBuf| match &prepared.source {
            PreparedImageSource::OriginalFile => {
                let _ = std::fs::copy(file_path, dest);
            }
            PreparedImageSource::EncodedBytes(bytes) => {
                let _ = std::fs::write(dest, bytes);
            }
        };
        write_prepared_cache(cache_dest);
        for hd_url in [Some(final_url.as_str()), photo_original_url.as_deref()]
            .into_iter()
            .flatten()
            .filter(|u| is_authoritative_photo_url(u))
        {
            let hd_key = format!("hd_{}", crate::crypto::md5_hex(hd_url));
            let hd_dest = photos_dir.join(format!("{hd_key}.png"));
            if !hd_dest.exists() {
                write_prepared_cache(hd_dest);
            }
        }

        let msg_id = send_resp
            .get("data")
            .and_then(|d| pick_str(d, &["msgId"]))
            .unwrap_or_else(|| format!("out_{client_id}"));
        let now_str = crate::ui::clock();
        let display_text = if !caption.trim().is_empty() {
            caption.trim().to_string()
        } else {
            "[Hình ảnh]".to_string()
        };
        let (width, height, uploaded_size) = (prepared.width, prepared.height, prepared.total_size);
        let clean_title = if file_name.starts_with("clipboard_")
            || file_name.starts_with("msedge_")
            || file_name.starts_with("ctdozlite_")
        {
            format!(
                "Hình ảnh ({width}×{height} · {})",
                format_file_size(uploaded_size)
            )
        } else {
            format!(
                "{file_name} ({width}×{height} · {})",
                format_file_size(uploaded_size)
            )
        };
        let mut cm = ChatMessage {
            id: msg_id,
            client_message_id: client_id.to_string(),
            sender: "Tôi".into(),
            text: display_text,
            time: now_str,
            is_outgoing: true,
            ts: client_id as i64,
            delivery: crate::message_model::DeliveryState::ServerAccepted,
            link_url: Some(final_url),
            link_title: Some(clean_title),
            link_desc: if caption.trim().is_empty() {
                None
            } else {
                Some(caption.trim().to_string())
            },
            link_thumb: Some(final_thumb),
            photo_original_url,
            link_src: Some("Hình ảnh Zalo".into()),
            media_group: layout.filter(|_| joined_album).cloned(),
            media_size: Some([width, height]).filter(|&[w, h]| w > 0 && h > 0),
            file_size: Some(uploaded_size),
            local_path: Some(file_path.display().to_string()),
            ..Default::default()
        };
        if is_group && !joined_album && !caption.trim().is_empty() && !mentions.is_empty() {
            crate::chat::apply_mention_targets_to_message(&mut cm, mentions);
        }
        return Ok((send_resp, cm));
    }

    // Video / Audio / Document / Archive upload (`asyncfile/upload` -> `asyncfile/msg`)
    // Zalo server processes the uploaded file asynchronously and emits a WebSocket notification
    // (`cmd = 601`, `subCmd = 0`, `act_type = "file_done"`) containing the CDN fileUrl.
    // That fileUrl is mandatory for `/api/message/asyncfile/msg` (or `/api/group/asyncfile/msg`).
    let mime = match ext.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "txt" | "md" | "log" => "text/plain",
        _ => "application/octet-stream",
    };
    let checksum = md5_hex_file(file_path)?;
    let upload_ep = if is_group {
        "/api/group/asyncfile/upload"
    } else {
        "/api/message/asyncfile/upload"
    };

    let mut raw_file_id: Option<Value> = None;
    let mut file_id: Option<String> = None;
    let mut client_file_id_opt: Option<Value> = None;
    let mut file_url = String::new();
    let mut chunk_buf = Vec::new();
    for chunk_id in 1..=total_chunks {
        let read_len = read_file_chunk(&mut upload_file, &mut chunk_buf, chunk_size)?;
        if read_len == 0 {
            break;
        }
        let mut m = serde_json::Map::new();
        m.insert("totalChunk".into(), json!(total_chunks));
        m.insert("fileName".into(), json!(file_name));
        m.insert("clientId".into(), json!(client_id));
        m.insert("totalSize".into(), json!(total_size));
        m.insert("imei".into(), json!(s.imei));
        m.insert("isE2EE".into(), json!(0));
        m.insert("jxl".into(), json!(0));
        m.insert("chunkId".into(), json!(chunk_id));
        if is_group {
            m.insert("grid".into(), json!(clean_target));
        } else {
            m.insert("toid".into(), json!(clean_target));
        }
        let params = s.encoded_params(&Value::Object(m))?;
        let url = format!(
            "{file_host}{upload_ep}?{}&params={params}&type={target_type}",
            s.common_params()
        );
        let up_raw = s
            .post_multipart(&url, "chunkContent", &file_name, mime, &chunk_buf)
            .await
            .map_err(|e| anyhow::anyhow!("tải lên phần {chunk_id}/{total_chunks} thất bại: {e}"))?;
        let up_dec = s.maybe_decrypt(up_raw, s.session_key_bytes()).await;
        if let Some(code) = up_dec.get("error_code").and_then(Value::as_i64) {
            if code != 0 {
                let msg = up_dec
                    .get("error_message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                return Err(crate::session::SessionError::new(code, msg).into());
            }
        }
        let chunk_data = up_dec.get("data").unwrap_or(&up_dec);
        if let Some(fid_val) = chunk_data.get("fileId").filter(|v| {
            file_id_key(v).is_some_and(|s| s != "-1")
        }) {
            raw_file_id = Some(fid_val.clone());
            file_id = file_id_key(fid_val);
        } else if file_id.is_none() {
            if let Some(fid_s) = pick_str(chunk_data, &["fileId", "clientFileId"]).filter(|id| id != "-1") {
                file_id = Some(fid_s);
            }
        }
        if client_file_id_opt.is_none() {
            if let Some(cf) = chunk_data.get("clientFileId").filter(|v| {
                !v.is_null() && file_id_key(v).is_some_and(|s| s != "-1")
            }) {
                client_file_id_opt = Some(cf.clone());
            }
        }
        if file_url.is_empty() {
            if let Some(u) = pick_str(chunk_data, &["fileUrl", "url", "normalUrl"]) {
                file_url = u;
            }
        }
    }

    let client_file_id = client_file_id_opt.unwrap_or_else(|| json!(client_id));
    if file_url.is_empty() {
        if let Some(fid) = file_id.as_deref() {
            match await_or_listen_file_done(s, fid, FILE_DONE_TIMEOUT).await {
                Some(url) => file_url = url,
                None => {
                    crate::logger::log_error(
                        "chat::send_attachment",
                        &format!("no file_done event for fileId {fid} within {FILE_DONE_TIMEOUT:?}"),
                    );
                    anyhow::bail!(
                        "Máy chủ Zalo chưa cấp đường dẫn tệp sau khi tải lên (hết thời gian chờ file_done)"
                    );
                }
            }
        }
    }

    if is_video && !file_url.is_empty() {
        let (duration_ms, vid_w, vid_h) = probe_video_metadata(file_path);
        let thumb_url = match generate_video_thumbnail_jpeg(file_path, vid_w, vid_h) {
            Some(jpeg) => upload_video_thumbnail(
                s,
                file_host,
                clean_target,
                is_group,
                target_type,
                client_id,
                &jpeg,
            )
            .await
            .unwrap_or_default(),
            None => String::new(),
        };
        let fwd_ep = if is_group {
            "/api/group/forward"
        } else {
            "/api/message/forward"
        };
        let fwd_params = build_native_video_forward_params(
            clean_target,
            is_group,
            client_id,
            &s.imei,
            &file_url,
            &thumb_url,
            duration_ms,
            vid_w,
            vid_h,
            total_size,
            caption,
        );
        if let Ok(enc) = s.encoded_params(&fwd_params) {
            let fwd_url = format!("{file_host}{fwd_ep}?{}", s.common_params());
            match s.post_form(&fwd_url, format!("params={enc}")).await {
                Ok(raw) => {
                    let fwd_resp = s.maybe_decrypt(raw, s.session_key_bytes()).await;
                    let code = fwd_resp
                        .get("error_code")
                        .and_then(Value::as_i64)
                        .unwrap_or(-1);
                    if code == 0 {
                        let msg_id = fwd_resp
                            .get("data")
                            .and_then(|d| pick_str(d, &["msgId"]))
                            .unwrap_or_else(|| format!("out_{client_id}"));
                        let display_text = if !caption.trim().is_empty() {
                            caption.trim().to_string()
                        } else {
                            format!("[Video] {file_name}")
                        };
                        let cm = ChatMessage {
                            id: msg_id,
                            client_message_id: client_id.to_string(),
                            sender: "Tôi".into(),
                            text: display_text,
                            time: crate::ui::clock(),
                            is_outgoing: true,
                            ts: client_id as i64,
                            delivery: crate::message_model::DeliveryState::ServerAccepted,
                            kind: crate::message_model::MessageKind::Video,
                            link_url: Some(file_url),
                            link_thumb: (!thumb_url.is_empty()).then_some(thumb_url),
                            link_title: Some(file_name.clone()),
                            link_desc: (!caption.trim().is_empty())
                                .then(|| caption.trim().to_string()),
                            link_src: Some("Video Zalo".into()),
                            media_size: Some([vid_w, vid_h]).filter(|&[w, h]| w > 0 && h > 0),
                            file_size: Some(total_size),
                            local_path: Some(file_path.display().to_string()),
                            ..Default::default()
                        };
                        return Ok((fwd_resp, cm));
                    }
                    crate::logger::log_error(
                        "chat::send_video_forward",
                        &format!("forward returned error_code={code}: {fwd_resp:?}"),
                    );
                }
                Err(e) => {
                    crate::logger::log_error(
                        "chat::send_video_forward",
                        &format!("forward request failed: {e}"),
                    );
                }
            }
        }
    }

    let send_resp = if let Some(fid) = file_id {
        let msg_ep = if is_group {
            "/api/group/asyncfile/msg"
        } else {
            "/api/message/asyncfile/msg"
        };
        let fid_val = raw_file_id.unwrap_or_else(|| json!(fid));
        let mut msg_obj = serde_json::Map::new();
        msg_obj.insert("fileId".into(), fid_val);
        msg_obj.insert("checksum".into(), json!(checksum));
        msg_obj.insert("checksumSha".into(), json!(""));
        msg_obj.insert("extention".into(), json!(ext));
        msg_obj.insert("totalSize".into(), json!(total_size));
        msg_obj.insert("fileName".into(), json!(file_name));
        msg_obj.insert("clientId".into(), client_file_id);
        msg_obj.insert("fType".into(), json!(1));
        msg_obj.insert("fileCount".into(), json!(0));
        msg_obj.insert("fdata".into(), json!("{}"));
        if is_group {
            msg_obj.insert("grid".into(), json!(clean_target));
        } else {
            msg_obj.insert("toid".into(), json!(clean_target));
        }
        msg_obj.insert("fileUrl".into(), json!(file_url));
        msg_obj.insert("zsource".into(), json!(-1));
        msg_obj.insert("ttl".into(), json!(0));

        let params = s.encoded_params(&Value::Object(msg_obj))?;
        let url = format!("{file_host}{msg_ep}?{}&nretry=0", s.common_params());
        let r = s.post_form(&url, format!("params={params}")).await?;
        s.maybe_decrypt(r, s.session_key_bytes()).await
    } else {
        json!({ "error_code": -1, "error_message": "Không nhận được fileId từ máy chủ Zalo" })
    };

    if send_resp
        .get("error_code")
        .and_then(Value::as_i64)
        .unwrap_or(-1)
        != 0
    {
        eprintln!("[send_attachment] asyncfile/msg failed: {send_resp:?}");
    }

    if let Some(code) = send_resp.get("error_code").and_then(Value::as_i64) {
        if code != 0 {
            let msg = send_resp
                .get("error_message")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            return Err(crate::session::SessionError::new(code, msg).into());
        }
    }

    let final_url = if !file_url.is_empty() {
        file_url
    } else {
        send_resp
            .get("data")
            .and_then(|d| pick_str(d, &["fileUrl", "url", "href"]))
            .unwrap_or_default()
    };
    let msg_id = send_resp
        .get("data")
        .and_then(|d| pick_str(d, &["msgId"]))
        .unwrap_or_else(|| format!("out_{client_id}"));
    let kind_label = if is_video { "Video" } else { "Tập tin" };
    let display_text = if !caption.trim().is_empty() {
        caption.trim().to_string()
    } else {
        format!("[{kind_label}] {file_name}")
    };
    let cm = ChatMessage {
        id: msg_id,
        client_message_id: client_id.to_string(),
        sender: "Tôi".into(),
        text: display_text,
        time: crate::ui::clock(),
        is_outgoing: true,
        ts: client_id as i64,
        delivery: crate::message_model::DeliveryState::ServerAccepted,
        kind: if is_video {
            crate::message_model::MessageKind::Video
        } else {
            crate::message_model::MessageKind::File
        },
        link_url: if final_url.is_empty() {
            None
        } else {
            Some(final_url)
        },
        link_title: Some(file_name),
        link_desc: if caption.trim().is_empty() {
            None
        } else {
            Some(caption.trim().to_string())
        },
        link_src: Some(format!("{kind_label} Zalo")),
        file_size: Some(total_size),
        local_path: Some(file_path.display().to_string()),
        ..Default::default()
    };
    Ok((send_resp, cm))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TempFileGuard(std::path::PathBuf);

    impl Drop for TempFileGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn unique_temp_path(name: &str) -> TempFileGuard {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        TempFileGuard(std::env::temp_dir().join(format!("ctdozlite_test_{pid}_{n}_{name}")))
    }

    #[test]
    fn prepare_image_upload_preserves_original_when_hd_and_downscales_standard() {
        let tmp = unique_temp_path("big.png");
        let img = image::RgbImage::from_fn(2000, 1000, |x, y| {
            image::Rgb([
                ((x * 255) / 2000) as u8,
                ((y * 255) / 1000) as u8,
                (((x + y) * 127) / 1500) as u8,
            ])
        });
        image::DynamicImage::ImageRgb8(img)
            .save_with_format(&tmp.0, image::ImageFormat::Png)
            .expect("write test png");
        let orig_bytes = std::fs::read(&tmp.0).expect("read test png");
        let orig_size = orig_bytes.len() as u64;

        let hd = prepare_image_upload_with_cap(
            &tmp.0,
            "big.png",
            "png",
            orig_size,
            true,
            ZALO_PHOTO_MAX_BYTES,
        );
        assert_eq!(hd.source, PreparedImageSource::OriginalFile);
        assert_eq!((hd.width, hd.height), (2000, 1000));
        assert_eq!(hd.total_size, orig_size);
        assert_eq!(hd.mime, "image/png");
        assert_eq!(hd.file_name, "big.png");
        assert!(hd.is_hd);
        assert_eq!(std::fs::read(&tmp.0).expect("reread"), orig_bytes);

        let std_up = prepare_image_upload_with_cap(
            &tmp.0,
            "big.png",
            "png",
            orig_size,
            false,
            ZALO_PHOTO_MAX_BYTES,
        );
        assert_eq!((std_up.width, std_up.height), (1920, 960));
        assert_eq!(std_up.mime, "image/jpeg");
        assert_eq!(std_up.file_name, "big.jpg");
        assert!(!std_up.is_hd);
        let PreparedImageSource::EncodedBytes(ref jpeg_bytes) = std_up.source else {
            panic!("expected re-encoded standard JPEG bytes");
        };
        assert_eq!(std_up.total_size, jpeg_bytes.len() as u64);
        let decoded = image::load_from_memory(jpeg_bytes).expect("valid standard jpeg");
        assert_eq!((decoded.width(), decoded.height()), (1920, 960));
    }

    #[test]
    fn prepare_image_upload_hd_converts_bmp_losslessly_and_respects_size_cap() {
        let bmp_tmp = unique_temp_path("sample.bmp");
        let bmp = image::RgbImage::from_fn(64, 48, |x, y| {
            image::Rgb([(x * 4) as u8, (y * 5) as u8, ((x ^ y) * 3) as u8])
        });
        image::DynamicImage::ImageRgb8(bmp.clone())
            .save_with_format(&bmp_tmp.0, image::ImageFormat::Bmp)
            .expect("write test bmp");
        let bmp_size = std::fs::metadata(&bmp_tmp.0).expect("meta").len();

        let hd_bmp = prepare_image_upload_with_cap(
            &bmp_tmp.0,
            "sample.bmp",
            "bmp",
            bmp_size,
            true,
            ZALO_PHOTO_MAX_BYTES,
        );
        assert_eq!(hd_bmp.mime, "image/png");
        assert_eq!(hd_bmp.file_name, "sample.png");
        assert_eq!((hd_bmp.width, hd_bmp.height), (64, 48));
        assert!(hd_bmp.is_hd);
        let PreparedImageSource::EncodedBytes(ref png_bytes) = hd_bmp.source else {
            panic!("expected lossless PNG conversion for BMP");
        };
        let roundtrip = image::load_from_memory(png_bytes)
            .expect("valid png")
            .to_rgb8();
        assert_eq!(roundtrip.get_pixel(17, 29), bmp.get_pixel(17, 29));

        let png_tmp = unique_temp_path("dense.png");
        let dense = image::RgbImage::from_fn(320, 240, |x, y| {
            let dither = ((x.wrapping_mul(17) ^ y.wrapping_mul(31)) & 0x0f) as u8;
            image::Rgb([
                (((x * 240) / 320) as u8).saturating_add(dither),
                (((y * 240) / 240) as u8).saturating_add(dither ^ 0x05),
                ((((x + y) * 200) / 560) as u8).saturating_add(dither ^ 0x0a),
            ])
        });
        let dyn_dense = image::DynamicImage::ImageRgb8(dense);
        dyn_dense
            .save_with_format(&png_tmp.0, image::ImageFormat::Png)
            .expect("write dense png");
        let dense_size = std::fs::metadata(&png_tmp.0).expect("meta").len();
        let ref_jpeg_size = encode_jpeg_bytes(&dyn_dense, HD_FALLBACK_JPEG_QUALITY)
            .expect("encode ref jpeg")
            .len() as u64;
        assert!(
            ref_jpeg_size < dense_size,
            "expected ref jpeg ({ref_jpeg_size}) < png ({dense_size})"
        );
        let cap = dense_size - 1;
        let capped =
            prepare_image_upload_with_cap(&png_tmp.0, "dense.png", "png", dense_size, true, cap);
        assert_eq!(capped.mime, "image/jpeg");
        assert_eq!(capped.file_name, "dense.jpg");
        assert_eq!((capped.width, capped.height), (320, 240));
        assert!(capped.total_size <= cap);
        assert!(capped.is_hd);
    }

    #[test]
    fn prepare_image_upload_preserves_small_screenshots_losslessly_in_standard_mode() {
        let small_png = unique_temp_path("small_table.png");
        let img = image::RgbImage::from_fn(420, 140, |x, y| {
            if (x % 12 < 2) || (y % 18 == 9 && x > 20 && x < 400) {
                image::Rgb([220, 40, 40])
            } else {
                image::Rgb([248, 249, 252])
            }
        });
        image::DynamicImage::ImageRgb8(img)
            .save_with_format(&small_png.0, image::ImageFormat::Png)
            .expect("write small screenshot png");
        let orig_size = std::fs::metadata(&small_png.0).expect("meta").len();

        let std_small = prepare_image_upload_with_cap(
            &small_png.0,
            "small_table.png",
            "png",
            orig_size,
            false,
            ZALO_PHOTO_MAX_BYTES,
        );
        assert_eq!(std_small.source, PreparedImageSource::OriginalFile);
        assert_eq!(std_small.mime, "image/png");
        assert_eq!((std_small.width, std_small.height), (420, 140));

        let small_bmp = unique_temp_path("small_snip.bmp");
        let bmp = image::RgbImage::from_pixel(120, 60, image::Rgb([32, 96, 224]));
        image::DynamicImage::ImageRgb8(bmp.clone())
            .save_with_format(&small_bmp.0, image::ImageFormat::Bmp)
            .expect("write small bmp");
        let bmp_size = std::fs::metadata(&small_bmp.0).expect("bmp meta").len();
        let std_bmp = prepare_image_upload_with_cap(
            &small_bmp.0,
            "small_snip.bmp",
            "bmp",
            bmp_size,
            false,
            ZALO_PHOTO_MAX_BYTES,
        );
        assert_eq!(std_bmp.mime, "image/png");
        assert_eq!((std_bmp.width, std_bmp.height), (120, 60));
        let PreparedImageSource::EncodedBytes(ref png_bytes) = std_bmp.source else {
            panic!("expected lossless PNG conversion for small standard BMP");
        };
        let roundtrip = image::load_from_memory(png_bytes)
            .expect("decode png")
            .to_rgb8();
        assert_eq!(roundtrip.get_pixel(10, 10), bmp.get_pixel(10, 10));
    }

    #[test]
    fn prepare_image_upload_preserves_gif_and_transparent_png_alpha() {
        let gif_tmp = unique_temp_path("anim.gif");
        let frame = image::RgbaImage::from_pixel(16, 16, image::Rgba([20, 40, 60, 255]));
        image::DynamicImage::ImageRgba8(frame)
            .save_with_format(&gif_tmp.0, image::ImageFormat::Gif)
            .expect("write gif");
        let gif_size = std::fs::metadata(&gif_tmp.0).expect("meta").len();
        let prep_gif = prepare_image_upload_with_cap(
            &gif_tmp.0,
            "anim.gif",
            "gif",
            gif_size,
            false,
            ZALO_PHOTO_MAX_BYTES,
        );
        assert_eq!(prep_gif.source, PreparedImageSource::OriginalFile);
        assert_eq!(prep_gif.mime, "image/gif");

        let alpha_tmp = unique_temp_path("alpha.png");
        let mut rgba = image::RgbaImage::from_pixel(2000, 1000, image::Rgba([10, 120, 220, 255]));
        rgba.put_pixel(100, 100, image::Rgba([10, 120, 220, 80]));
        image::DynamicImage::ImageRgba8(rgba)
            .save_with_format(&alpha_tmp.0, image::ImageFormat::Png)
            .expect("write alpha png");
        let alpha_size = std::fs::metadata(&alpha_tmp.0).expect("meta").len();
        let prep_alpha = prepare_image_upload_with_cap(
            &alpha_tmp.0,
            "alpha.png",
            "png",
            alpha_size,
            false,
            ZALO_PHOTO_MAX_BYTES,
        );
        assert_eq!(prep_alpha.mime, "image/png");
        assert_eq!((prep_alpha.width, prep_alpha.height), (1920, 960));
        let PreparedImageSource::EncodedBytes(ref png_bytes) = prep_alpha.source else {
            panic!("expected resized PNG for oversized transparent image");
        };
        let decoded = image::load_from_memory(png_bytes).expect("valid resized alpha png");
        assert!(has_non_opaque_alpha(&decoded));
    }

    #[test]
    fn photo_send_params_and_url_resolution_distinguish_hd_vs_standard() {
        let urls = PhotoSendUrls {
            normal_url: "https://f42.dlfl.vn/normal.jpg",
            hd_url: "https://f42.dlfl.vn/hd.jpg",
            ori_url: "https://f42.dlfl.vn/ori.jpg",
            thumb_url: "https://f42.dlfl.vn/thumb.jpg",
        };
        let layout = MediaGroupLayout::new("1700000000123", 1, 3);
        let (hd_params, joined) = build_photo_send_params(
            "987654",
            true,
            "555001",
            1700000000124,
            "full res",
            4000,
            3000,
            4_200_000,
            true,
            urls,
            Some(&layout),
            "test-imei",
            Some(r#"[{"pos":0,"len":4,"uid":"-1","type":1}]"#),
        );
        assert!(joined);
        assert!(
            !hd_params.contains_key("mentionInfo"),
            "album photos must not carry per-photo mentionInfo"
        );
        assert_eq!(hd_params.get("isHD"), Some(&json!(1)));
        assert_eq!(hd_params.get("hd"), Some(&json!(1)));
        assert_eq!(hd_params.get("isOriginal"), Some(&json!(1)));
        assert_eq!(hd_params.get("hdSize"), Some(&json!(4_200_000)));
        assert_eq!(hd_params.get("oriUrl"), Some(&json!("https://f42.dlfl.vn/ori.jpg")));
        assert_eq!(hd_params.get("width"), Some(&json!(4000)));
        assert_eq!(hd_params.get("height"), Some(&json!(3000)));
        assert_eq!(hd_params.get("grid"), Some(&json!("987654")));
        assert_eq!(hd_params.get("groupLayoutId"), Some(&json!("1700000000123")));
        assert_eq!(hd_params.get("isGroupLayout"), Some(&json!(1)));
        assert_eq!(hd_params.get("idInGroup"), Some(&json!(1)));
        assert_eq!(hd_params.get("totalItemInGroup"), Some(&json!(3)));

        let std_urls = PhotoSendUrls {
            normal_url: "https://f42.dlfl.vn/normal.jpg",
            hd_url: "https://f42.dlfl.vn/hd.jpg",
            ori_url: "https://f42.dlfl.vn/ori.jpg",
            thumb_url: "https://f42.dlfl.vn/thumb.jpg",
        };
        let (std_params, joined_std) = build_photo_send_params(
            "123456",
            false,
            "555002",
            1700000000125,
            "",
            1920,
            1080,
            450_000,
            false,
            std_urls,
            None,
            "test-imei",
            None,
        );
        assert!(!joined_std);
        assert!(!std_params.contains_key("mentionInfo"));
        assert_eq!(std_params.get("isHD"), Some(&json!(0)));
        assert_eq!(std_params.get("hd"), Some(&json!(0)));
        assert_eq!(std_params.get("isOriginal"), Some(&json!(0)));
        assert_eq!(std_params.get("hdSize"), Some(&json!(0)));
        assert_eq!(
            std_params.get("oriUrl"),
            Some(&json!("https://f42.dlfl.vn/normal.jpg"))
        );
        assert_eq!(std_params.get("toid"), Some(&json!("123456")));

        let upload_data = json!({
            "normalUrl": "https://f42.dlfl.vn/normal.jpg",
            "hdUrl": "https://f42.dlfl.vn/hd.jpg",
            "oriUrl": "https://f42.dlfl.vn/ori.jpg",
            "thumbUrl": "https://f42.dlfl.vn/thumb.jpg",
        });
        let dummy_path = std::path::Path::new("photo.jpg");
        let (final_hd, thumb_hd, orig_hd) =
            resolve_uploaded_photo_urls(&upload_data, None, dummy_path, true);
        assert_eq!(final_hd, "https://f42.dlfl.vn/ori.jpg");
        assert_eq!(thumb_hd, "https://f42.dlfl.vn/thumb.jpg");
        assert_eq!(orig_hd.as_deref(), Some("https://f42.dlfl.vn/ori.jpg"));

        let (final_std, _, orig_std) =
            resolve_uploaded_photo_urls(&upload_data, None, dummy_path, false);
        assert_eq!(final_std, "https://f42.dlfl.vn/hd.jpg");
        assert_eq!(orig_std.as_deref(), Some("https://f42.dlfl.vn/ori.jpg"));

        let single_send = json!({ "oriUrl": "https://f42.dlfl.vn/fallback_ori.jpg" });
        let (_, _, orig_fallback) =
            resolve_uploaded_photo_urls(&Value::Null, Some(&single_send), dummy_path, true);
        assert_eq!(
            orig_fallback.as_deref(),
            Some("https://f42.dlfl.vn/fallback_ori.jpg")
        );
    }

    #[test]
    fn safe_media_cli_path_prefixes_leading_dash_relative_paths() {
        let evil = std::path::Path::new("-evil.mp4");
        let safe = safe_media_cli_path(evil);
        assert_eq!(safe.as_ref(), std::path::Path::new(".").join("-evil.mp4"));
        let normal = std::path::Path::new("clip.mp4");
        let safe_normal = safe_media_cli_path(normal);
        assert!(matches!(safe_normal, std::borrow::Cow::Borrowed(_)));
    }

    #[test]
    fn run_media_cmd_with_timeout_kills_stalled_child() {
        let started = std::time::Instant::now();
        #[cfg(windows)]
        let mut cmd = {
            let mut c = std::process::Command::new("ping");
            c.args(["-n", "10", "127.0.0.1"]);
            c
        };
        #[cfg(not(windows))]
        let mut cmd = {
            let mut c = std::process::Command::new("sleep");
            c.arg("10");
            c
        };
        let out = run_media_cmd_with_timeout(&mut cmd, std::time::Duration::from_millis(150));
        assert!(out.is_none(), "stalled child should be killed on timeout");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(3),
            "timeout wait took too long: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn build_photo_send_params_includes_mention_info_for_single_group_photo() {
        let urls = PhotoSendUrls {
            normal_url: "https://f42.dlfl.vn/normal.jpg",
            hd_url: "https://f42.dlfl.vn/hd.jpg",
            ori_url: "https://f42.dlfl.vn/ori.jpg",
            thumb_url: "https://f42.dlfl.vn/thumb.jpg",
        };
        let mention_json = r#"[{"pos":0,"len":16,"uid":"2001","type":0}]"#;
        let (grp_params, joined) = build_photo_send_params(
            "987654",
            true,
            "555003",
            1700000000126,
            "@Lê Nguyên Khang xem ảnh",
            1280,
            720,
            120_000,
            false,
            urls,
            None,
            "test-imei",
            Some(mention_json),
        );
        assert!(!joined);
        assert_eq!(grp_params.get("mentionInfo"), Some(&json!(mention_json)));

        let dm_urls = PhotoSendUrls {
            normal_url: "https://f42.dlfl.vn/normal.jpg",
            hd_url: "https://f42.dlfl.vn/hd.jpg",
            ori_url: "https://f42.dlfl.vn/ori.jpg",
            thumb_url: "https://f42.dlfl.vn/thumb.jpg",
        };
        let (dm_params, _) = build_photo_send_params(
            "123456",
            false,
            "555004",
            1700000000127,
            "@An xem ảnh",
            1280,
            720,
            120_000,
            false,
            dm_urls,
            None,
            "test-imei",
            Some(mention_json),
        );
        assert!(!dm_params.contains_key("mentionInfo"));
    }
}
