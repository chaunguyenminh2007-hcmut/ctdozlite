use super::{has_explicit_data_dir, is_data_entry, prepare, write_private_atomic};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::{
    ffi::OsStrExt,
    fs::{MetadataExt, OpenOptionsExt},
};
use std::path::{Path, PathBuf};

#[derive(Default, Serialize, Deserialize)]
struct Settings {
    directory: Option<PathBuf>,
    remember_copy: Option<bool>,
}

fn settings_path() -> Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").context("Cần LOCALAPPDATA để lưu cấu hình")?;
    let base = PathBuf::from(base);
    if !base.is_absolute() {
        bail!("LOCALAPPDATA phải là đường dẫn tuyệt đối");
    }
    Ok(base.join("ctdozlite").join("storage.json"))
}

fn read_settings(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).context("Không đọc được cấu hình thư mục dữ liệu"),
    }
}

fn load(path: &Path) -> Result<Settings> {
    let Some(data) = read_settings(path)? else {
        return Ok(Settings::default());
    };
    let settings: Settings =
        serde_json::from_slice(&data).context("Không đọc được cấu hình thư mục dữ liệu")?;
    if settings
        .directory
        .as_ref()
        .is_some_and(|p| !p.is_absolute())
    {
        bail!("Thư mục dữ liệu đã lưu phải là đường dẫn tuyệt đối");
    }
    Ok(settings)
}

fn settings_for_write(path: &Path, directory: Option<PathBuf>) -> Result<Settings> {
    // Set and reset replace the old directory. Recover the preference independently.
    let remember_copy = read_settings(path)?
        .and_then(|data| serde_json::from_slice::<serde_json::Value>(&data).ok())
        .and_then(|value| {
            value
                .get("remember_copy")
                .and_then(serde_json::Value::as_bool)
        });
    Ok(Settings {
        directory,
        remember_copy,
    })
}

fn lock(config: &Path) -> Result<File> {
    let path = config.with_extension("lock");
    fs::create_dir_all(path.parent().context("Thiếu thư mục cấu hình")?)?;
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    file.try_lock().context(
        "Không khóa được cấu hình thư mục dữ liệu. Hãy đóng lần khởi chạy khác và thử lại",
    )?;
    Ok(file)
}

fn save(path: &Path, settings: &Settings) -> Result<()> {
    std::fs::create_dir_all(path.parent().context("Thiếu thư mục cấu hình")?)?;
    write_private_atomic(path, &serde_json::to_vec(settings)?)
}

pub(super) fn set_directory(args: &[String]) -> Result<bool> {
    if args.iter().any(|a| a == "--reset-data-dir") {
        if args.len() != 1 {
            bail!("Dùng riêng --reset-data-dir");
        }
        let config = settings_path()?;
        let _guard = lock(&config)?;
        save(&config, &settings_for_write(&config, None)?)?;
        return Ok(true);
    }
    let Some(index) = args.iter().position(|a| a == "--set-data-dir") else {
        return Ok(false);
    };
    if args.len() != 2 || index != 0 {
        bail!("Dùng riêng --set-data-dir <đường dẫn>");
    }
    let value = args
        .get(index + 1)
        .filter(|s| !s.is_empty() && !s.starts_with('-'))
        .context("--set-data-dir yêu cầu đường dẫn")?;
    let path = PathBuf::from(value);
    let path = if path.is_absolute() {
        path
    } else {
        std::env::current_dir()?.join(path)
    };
    if !path.is_absolute() {
        bail!("Thư mục dữ liệu phải là đường dẫn tuyệt đối hoặc tương đối với thư mục làm việc");
    }
    let config = settings_path()?;
    let _guard = lock(&config)?;
    let settings = settings_for_write(&config, Some(path.clone()))?;
    prepare(&path, true)?;
    save(&config, &settings)?;
    println!("{}", path.display());
    Ok(true)
}

pub(super) fn select(args: &[String], cwd: &Path, path: PathBuf, private: bool) -> Result<PathBuf> {
    let result = select_directory(args, cwd, path, private);
    if let Err(error) = &result {
        if matches!(prompt_mode(args), PromptMode::Gui) {
            use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
            let message = wide(&format!("{error:#}"));
            let title = wide("Không mở được thư mục dữ liệu");
            // SAFETY: The UTF-16 buffers are NUL terminated and live through the modal call.
            unsafe {
                MessageBoxW(
                    std::ptr::null_mut(),
                    message.as_ptr(),
                    title.as_ptr(),
                    MB_ICONERROR,
                )
            };
        }
    }
    result
}

fn select_directory(args: &[String], cwd: &Path, path: PathBuf, private: bool) -> Result<PathBuf> {
    if has_explicit_data_dir(args) {
        prepare(&path, private)?;
        return Ok(path);
    }
    let suffix = path
        .strip_prefix(cwd)
        .context("Không xác định được hồ sơ dữ liệu")?;
    let config = match settings_path() {
        Ok(config) => config,
        Err(_) if prepare(&path, private).is_ok() => return Ok(path),
        Err(e) => return Err(e),
    };
    // Even the writable default can be the destination of an in-progress migration.
    let _guard = lock(&config)?;
    let settings = load(&config)?;
    if let Some(base) = &settings.directory {
        return prepare_saved(base, suffix);
    }
    if prepare(&path, private).is_ok() {
        return Ok(path);
    }
    let base = config
        .parent()
        .and_then(Path::parent)
        .context("Thiếu LOCALAPPDATA")?
        .join("Programs")
        .join("ctdozlite");
    fallback(&config, settings, cwd, &base, suffix, |old, new| {
        ask(old, new, args)
    })
}

fn prepare_saved(base: &Path, suffix: &Path) -> Result<PathBuf> {
    prepare(base, false)?;
    let selected = base.join(suffix);
    if !suffix.as_os_str().is_empty() {
        prepare(&selected, true)?;
    }
    Ok(selected)
}

fn data_entries(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir).with_context(|| format!("Không đọc được {}", dir.display()))?
    {
        let entry = entry?;
        if entry.file_name().to_str().is_some_and(|name| {
            let name = name.to_ascii_lowercase();
            is_data_entry(&name) || matches!(name.as_str(), "zalo_history.db-journal" | "cache")
        }) {
            paths.push(entry.path());
        }
    }
    Ok(paths)
}

fn fallback(
    config: &Path,
    mut settings: Settings,
    old: &Path,
    base: &Path,
    suffix: &Path,
    prompt: impl FnOnce(&Path, &Path) -> Result<(bool, bool)>,
) -> Result<PathBuf> {
    let selected = base.join(suffix);
    let has_old_data = !data_entries(old)?.is_empty();
    let mut copy = false;
    if has_old_data {
        let (choice, remember) = match settings.remember_copy {
            Some(copy) => (copy, false),
            None => prompt(old, base)?,
        };
        copy = choice;
        if remember {
            settings.remember_copy = Some(copy);
        }
    }
    prepare(base, true)?;
    if has_old_data && !data_entries(base)?.is_empty() {
        bail!("Thư mục mới đã có dữ liệu. Dùng --set-data-dir để chọn thư mục");
    }
    settings.directory = Some(base.to_path_buf());
    if copy {
        // Closing the old app can checkpoint SQLite and remove its sidecars.
        let entries = data_entries(old)?;
        copy_entries(&entries, base, suffix, || save(config, &settings))
            .with_context(|| format!("Không sao chép được dữ liệu từ {}", old.display()))?;
    } else {
        prepare(&selected, true)?;
        save(config, &settings)?;
    }
    Ok(selected)
}

fn copy_entries(
    entries: &[PathBuf],
    target: &Path,
    suffix: &Path,
    finish: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let staging = target.join(format!(
        ".storage-copy-{}-{}",
        std::process::id(),
        super::NEXT_FILE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    fs::create_dir(&staging)?;
    let mut published = Vec::new();
    let result = (|| {
        copy_children(entries, &staging)?;
        // Publish newly created profile directories with the copy so rollback covers them.
        prepare(&staging.join(suffix), true)?;
        let staged = fs::read_dir(&staging)?.collect::<io::Result<Vec<_>>>()?;
        for entry in staged {
            let name = entry.file_name();
            move_new(&entry.path(), &target.join(&name))?;
            published.push(name);
        }
        finish()
    })();
    if let Err(error) = result {
        let mut remaining = Vec::new();
        for name in published.iter().rev() {
            let path = target.join(name);
            if let Err(rollback_error) = move_new(&path, &staging.join(name)) {
                remaining.push(format!("{} ({rollback_error})", path.display()));
            }
        }
        if !remaining.is_empty() {
            return Err(error).context(format!(
                "Không hoàn tác được các mục: {}. Dữ liệu tạm còn ở {}",
                remaining.join(", "),
                staging.display()
            ));
        }
        // Staged files are disposable. Preserve the original migration error.
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    // The committed directory is already available if removing the empty staging folder fails.
    let _ = fs::remove_dir(&staging);
    Ok(())
}

fn copy_children(entries: &[PathBuf], target: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};
    // A writer could change SQLite's database and WAL between their file copies.
    let _database_guards = entries
        .iter()
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("db"))
        })
        .map(|path| {
            OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(path)
        })
        .collect::<io::Result<Vec<_>>>()?;
    for source in entries {
        let name = source
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Thiếu tên tệp"))?;
        copy_tree(source, &target.join(name))?;
    }
    Ok(())
}

fn copy_tree(source: &Path, target: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    let metadata = fs::symlink_metadata(source)?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Không sao chép liên kết hoặc điểm nối",
        ));
    }
    if metadata.is_dir() {
        fs::create_dir(target)?;
        let children = fs::read_dir(source)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<io::Result<Vec<_>>>()?;
        copy_children(&children, target)?;
    } else {
        // Inherit the destination ACL and leave files writable by the current user.
        io::copy(&mut File::open(source)?, &mut File::create_new(target)?)?;
    }
    Ok(())
}

fn move_new(source: &Path, target: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    fn extended_path(path: &Path) -> io::Result<Vec<u16>> {
        let invalid = || {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Đường dẫn sao chép không hợp lệ",
            )
        };
        // Windows canonicalization adds the extended-length prefix. The destination entry
        // does not exist yet, so canonicalize its existing parent and append the filename.
        let parent = fs::canonicalize(path.parent().ok_or_else(invalid)?)?;
        let path = parent.join(path.file_name().ok_or_else(invalid)?);
        Ok(path.as_os_str().encode_wide().chain(Some(0)).collect())
    }
    let source = extended_path(source)?;
    let target = extended_path(target)?;
    // SAFETY: Both paths are NUL terminated and live through the call. Zero flags forbid replacement.
    if unsafe { MoveFileExW(source.as_ptr(), target.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

enum PromptMode {
    Gui,
    Terminal,
    Unavailable,
}

fn prompt_mode(args: &[String]) -> PromptMode {
    let has = |flag: &str| args.iter().any(|a| a == flag);
    if [
        "--mcp",
        "--agent",
        "--tg-bridge",
        "--auth",
        "--print-data-dir",
    ]
    .into_iter()
    .any(has)
        || (has("--api-only") && super::api_port(args).is_some())
        || (has("--logout") && !has("--gui") && !has("--tui") && !has("--qr"))
    {
        return PromptMode::Unavailable;
    }
    if !has("--gui")
        && (has("--tui") || has("--qr") || args.iter().any(|a| a.starts_with("--phone")))
    {
        return PromptMode::Terminal;
    }
    PromptMode::Gui
}

fn ask(old: &Path, new: &Path, args: &[String]) -> Result<(bool, bool)> {
    use std::io::{IsTerminal, Write};
    let mode = prompt_mode(args);
    if matches!(mode, PromptMode::Unavailable) {
        bail!("Cần chọn cách xử lý dữ liệu cũ. Mở giao diện hoặc dùng --set-data-dir");
    }
    if matches!(mode, PromptMode::Terminal) {
        if !std::io::stdin().is_terminal() {
            bail!("Cần giao diện để chọn sao chép dữ liệu; dùng --set-data-dir để chọn thư mục");
        }
        eprintln!(
            "Không ghi được {}. Chuyển sang {}. Sao chép dữ liệu [y] hay bắt đầu mới [n]? Có thể đổi thư mục bằng --set-data-dir.",
            old.display(),
            new.display()
        );
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        let copy = match answer.trim().to_ascii_lowercase().as_str() {
            "y" => true,
            "n" => false,
            _ => bail!("Lựa chọn không hợp lệ"),
        };
        eprint!("Không hỏi lại? [y/n] ");
        std::io::stderr().flush()?;
        answer.clear();
        std::io::stdin().read_line(&mut answer)?;
        return match answer.trim().to_ascii_lowercase().as_str() {
            "y" => Ok((copy, true)),
            "n" => Ok((copy, false)),
            _ => bail!("Lựa chọn không hợp lệ"),
        };
    }
    dialog(old, new)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

const SE_FILE_OBJECT: i32 = 1;
const SDDL_REVISION_1: u32 = 1;

#[link(name = "advapi32")]
extern "system" {
    fn ConvertSidToStringSidW(
        sid: windows_sys::Win32::Security::PSID,
        string_sid: *mut *mut u16,
    ) -> i32;
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        string_security_descriptor: *const u16,
        string_sd_revision: u32,
        security_descriptor: *mut windows_sys::Win32::Security::PSECURITY_DESCRIPTOR,
        security_descriptor_size: *mut u32,
    ) -> i32;
    fn SetNamedSecurityInfoW(
        p_object_name: *const u16,
        object_type: i32,
        security_info: u32,
        psid_owner: windows_sys::Win32::Security::PSID,
        psid_group: windows_sys::Win32::Security::PSID,
        p_dacl: *const windows_sys::Win32::Security::ACL,
        p_sacl: *const windows_sys::Win32::Security::ACL,
    ) -> u32;
}

struct HandleGuard(windows_sys::Win32::Foundation::HANDLE);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            /* SAFETY: `self.0` is an open Win32 token handle returned by `OpenProcessToken`. */
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

struct LocalMemGuard<T>(*mut T);

impl<T> Drop for LocalMemGuard<T> {
    fn drop(&mut self) {
        if !self.0.is_null() {
            /* SAFETY: `self.0` was allocated by a Win32 security API and must be freed with `LocalFree`. */
            unsafe {
                windows_sys::Win32::Foundation::LocalFree(self.0.cast());
            }
        }
    }
}

/// Apply a protected NTFS DACL granting Full Access only to `SYSTEM`, `Administrators`,
/// and the current process user SID while stripping inherited ACEs.
///
/// # Errors
/// Returns an `io::Error` if the process token SID cannot be queried or `SetNamedSecurityInfoW` fails.
pub(super) fn restrict_path_to_current_user(path: &Path) -> io::Result<()> {
    use windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
    use windows_sys::Win32::Security::{
        GetSecurityDescriptorDacl, GetTokenInformation, TokenUser, ACL, DACL_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut token: windows_sys::Win32::Foundation::HANDLE = std::ptr::null_mut();
    /* SAFETY: `GetCurrentProcess()` returns the current process pseudo-handle and `token` is a valid out-pointer. */
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _token_guard = HandleGuard(token);

    let mut needed: u32 = 0;
    /* SAFETY: Probing required `TOKEN_USER` buffer size with a null buffer and zero length. */
    let probe_ok = unsafe {
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed)
    };
    let probe_err = io::Error::last_os_error();
    if probe_ok != 0
        || probe_err.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32)
        || needed < std::mem::size_of::<TOKEN_USER>() as u32
    {
        return Err(if probe_err.raw_os_error() == Some(0) {
            io::Error::other("GetTokenInformation returned invalid TokenUser size")
        } else {
            probe_err
        });
    }

    let word_len = (needed as usize).div_ceil(std::mem::size_of::<usize>());
    let mut buf = vec![0usize; word_len];
    let buf_bytes = word_len * std::mem::size_of::<usize>();
    let buf_u32 = u32::try_from(buf_bytes)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "TokenUser buffer overflow"))?;
    /* SAFETY: `buf` is `usize`-aligned and sized for at least `needed` bytes. */
    if unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            buf_u32,
            &mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }

    /* SAFETY: `GetTokenInformation` succeeded and initialized a valid `TOKEN_USER` at the start of `buf`. */
    let token_user = unsafe { &*buf.as_ptr().cast::<TOKEN_USER>() };
    let user_sid = token_user.User.Sid;
    if user_sid.is_null() {
        return Err(io::Error::other("TokenUser returned a null SID"));
    }

    let mut sid_ptr: *mut u16 = std::ptr::null_mut();
    /* SAFETY: `user_sid` points inside `buf` and `sid_ptr` receives a `LocalAlloc` UTF-16 SID string. */
    if unsafe { ConvertSidToStringSidW(user_sid, &mut sid_ptr) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _sid_guard = LocalMemGuard(sid_ptr);
    if sid_ptr.is_null() {
        return Err(io::Error::other("ConvertSidToStringSidW returned null"));
    }

    let mut sid_len = 0usize;
    /* SAFETY: `ConvertSidToStringSidW` returns a NUL-terminated UTF-16 string within bounded length. */
    unsafe {
        while sid_len < 512 && *sid_ptr.add(sid_len) != 0 {
            sid_len += 1;
        }
    }
    if sid_len == 0 || sid_len == 512 {
        return Err(io::Error::other("Invalid SID string length"));
    }
    /* SAFETY: `sid_ptr` points to `sid_len` valid `u16` code units. */
    let sid_slice = unsafe { std::slice::from_raw_parts(sid_ptr, sid_len) };
    let sid_str =
        String::from_utf16(sid_slice).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    let sddl = wide(&format!(
        "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;{sid_str})"
    ));
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    /* SAFETY: `sddl` is a NUL-terminated UTF-16 SDDL string and `sd` receives a `LocalAlloc` descriptor. */
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let _sd_guard = LocalMemGuard(sd);
    if sd.is_null() {
        return Err(io::Error::other(
            "ConvertStringSecurityDescriptorToSecurityDescriptorW returned null",
        ));
    }

    let mut dacl_present = 0i32;
    let mut dacl_defaulted = 0i32;
    let mut dacl: *mut ACL = std::ptr::null_mut();
    /* SAFETY: `sd` is a valid security descriptor owned by `_sd_guard` for the rest of this function. */
    if unsafe { GetSecurityDescriptorDacl(sd, &mut dacl_present, &mut dacl, &mut dacl_defaulted) }
        == 0
    {
        return Err(io::Error::last_os_error());
    }
    if dacl_present == 0 || dacl.is_null() {
        return Err(io::Error::other("SDDL security descriptor has no DACL"));
    }

    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let wide_path: Vec<u16> = target.as_os_str().encode_wide().chain(Some(0)).collect();
    /* SAFETY: `wide_path` is NUL-terminated and `dacl` points inside `sd`, which stays alive across the call. */
    let status = unsafe {
        SetNamedSecurityInfoW(
            wide_path.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            dacl,
            std::ptr::null(),
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    Ok(())
}

fn dialog(old: &Path, new: &Path) -> Result<(bool, bool)> {
    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    use windows_sys::Win32::UI::Controls::{
        TASKDIALOGCONFIG, TASKDIALOG_BUTTON, TDF_ALLOW_DIALOG_CANCELLATION,
    };
    let title = wide("Thư mục dữ liệu");
    let heading = wide("Không thể ghi vào thư mục dữ liệu cũ");
    let text = wide(&format!(
        "Thư mục cũ: {}\nThư mục dự phòng: {}\n\nĐóng các phiên ctdozlite khác trước khi sao chép. \
         Bạn muốn sao chép dữ liệu hay bắt đầu mới? \
         Bạn có thể đổi thư mục sau bằng --set-data-dir <đường dẫn>.",
        old.display(),
        new.display()
    ));
    let copy = wide("Sao chép dữ liệu");
    let fresh = wide("Bắt đầu mới");
    let remember = wide("Không hỏi lại");
    let buttons = [
        TASKDIALOG_BUTTON {
            nButtonID: 100,
            pszButtonText: copy.as_ptr(),
        },
        TASKDIALOG_BUTTON {
            nButtonID: 101,
            pszButtonText: fresh.as_ptr(),
        },
    ];
    let config = TASKDIALOGCONFIG {
        cbSize: std::mem::size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION,
        pszWindowTitle: title.as_ptr(),
        pszMainInstruction: heading.as_ptr(),
        pszContent: text.as_ptr(),
        cButtons: 2,
        pButtons: buttons.as_ptr(),
        pszVerificationText: remember.as_ptr(),
        ..Default::default()
    };
    let mut button = 0;
    let mut checked = 0;
    type TaskDialog =
        unsafe extern "system" fn(*const TASKDIALOGCONFIG, *mut i32, *mut i32, *mut i32) -> i32;
    let library_name = wide("comctl32.dll");
    // SAFETY: TaskDialogIndirect has the declared system ABI. The terminated strings,
    // config, button array and out-pointers live through the call, as does the DLL handle.
    let result = unsafe {
        let library = LoadLibraryExW(
            library_name.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if library.is_null() {
            bail!("Không tải được thư viện hộp thoại; dùng --set-data-dir");
        }
        let proc = GetProcAddress(library, c"TaskDialogIndirect".as_ptr().cast());
        let result = proc.map(|proc| {
            let show: TaskDialog = std::mem::transmute(proc);
            show(&config, &mut button, std::ptr::null_mut(), &mut checked)
        });
        FreeLibrary(library);
        result
    }
    .context("Không có hộp thoại dữ liệu; dùng --set-data-dir")?;
    if result < 0 {
        bail!("Không mở được hộp thoại dữ liệu ({result:#x}); dùng --set-data-dir");
    }
    match button {
        100 => Ok((true, checked != 0)),
        101 => Ok((false, checked != 0)),
        _ => bail!("Đã hủy chọn thư mục dữ liệu"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
    use windows_sys::Win32::Security::{
        AclSizeInformation, GetAclInformation, GetFileSecurityW, GetSecurityDescriptorControl,
        GetSecurityDescriptorDacl, ACL, ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, SE_DACL_PRESENT, SE_DACL_PROTECTED,
    };

    static ACL_TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempAclDir(PathBuf);

    impl TempAclDir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "ctdozlite-acl-test-{}-{}",
                std::process::id(),
                ACL_TEST_SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempAclDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn assert_protected_owner_dacl(path: &Path) {
        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let wide_path: Vec<u16> = canonical.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut needed: u32 = 0;
        /* SAFETY: Probing buffer length for DACL security descriptor on an existing path. */
        let probe = unsafe {
            GetFileSecurityW(
                wide_path.as_ptr(),
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                0,
                &mut needed,
            )
        };
        assert_eq!(probe, 0);
        assert_eq!(
            io::Error::last_os_error().raw_os_error(),
            Some(ERROR_INSUFFICIENT_BUFFER as i32)
        );

        let word_len = (needed as usize).div_ceil(std::mem::size_of::<usize>());
        let mut buf = vec![0usize; word_len];
        let sd: PSECURITY_DESCRIPTOR = buf.as_mut_ptr().cast();
        /* SAFETY: `buf` is aligned and sized to `needed` bytes for `GetFileSecurityW`. */
        let ok = unsafe {
            GetFileSecurityW(
                wide_path.as_ptr(),
                DACL_SECURITY_INFORMATION,
                sd,
                (word_len * std::mem::size_of::<usize>()) as u32,
                &mut needed,
            )
        };
        assert_ne!(ok, 0, "GetFileSecurityW failed: {}", io::Error::last_os_error());

        let mut control: u16 = 0;
        let mut revision: u32 = 0;
        /* SAFETY: `sd` holds a valid self-relative security descriptor. */
        assert_ne!(
            unsafe { GetSecurityDescriptorControl(sd, &mut control, &mut revision) },
            0
        );
        assert_ne!(control & SE_DACL_PRESENT, 0);
        assert_ne!(control & SE_DACL_PROTECTED, 0);

        let mut present = 0i32;
        let mut defaulted = 0i32;
        let mut dacl: *mut ACL = std::ptr::null_mut();
        /* SAFETY: `sd` remains valid while inspecting its DACL pointer. */
        assert_ne!(
            unsafe { GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted) },
            0
        );
        assert_ne!(present, 0);
        assert!(!dacl.is_null());

        let mut size_info = ACL_SIZE_INFORMATION::default();
        /* SAFETY: `dacl` points to a valid ACL inside `sd`. */
        assert_ne!(
            unsafe {
                GetAclInformation(
                    dacl,
                    (&mut size_info as *mut ACL_SIZE_INFORMATION).cast(),
                    std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                    AclSizeInformation,
                )
            },
            0
        );
        assert_eq!(size_info.AceCount, 3);
    }

    #[test]
    fn prepare_and_write_private_atomic_apply_protected_owner_dacl() {
        let root = TempAclDir::new();
        let private_dir = root.0.join("private_data");
        prepare(&private_dir, true).unwrap();
        assert_protected_owner_dacl(&private_dir);

        let secret_file = private_dir.join("session.json");
        write_private_atomic(&secret_file, br#"{"ok":true}"#).unwrap();
        assert_protected_owner_dacl(&secret_file);
        assert_eq!(fs::read(&secret_file).unwrap(), br#"{"ok":true}"#);
    }
}
