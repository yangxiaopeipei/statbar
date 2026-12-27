use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};

pub const AFTER_UPDATE_ARG: &str = "--after-update";
const TEMP_ATTEMPTS: u32 = 16;

pub fn is_install_dir_writable(exe_path: &Path) -> bool {
    let Some(dir) = exe_path.parent() else {
        return false;
    };
    let pid = std::process::id();
    for attempt in 0..8u32 {
        let probe = dir.join(format!(".statbar-write-probe.{pid}.{attempt}.tmp"));
        match OpenOptions::new().write(true).create_new(true).open(&probe) {
            Ok(file) => {
                drop(file);
                let _ = fs::remove_file(&probe);
                return true;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return false,
        }
    }
    false
}

/// Parses a standard `SHA256SUMS.txt` file and returns the 32-byte digest for `target_filename`.
pub fn parse_sha256sums(content: &str, target_filename: &str) -> Result<[u8; 32], String> {
    let clean = content.strip_prefix('\u{FEFF}').unwrap_or(content);
    let mut found: Option<[u8; 32]> = None;
    for raw_line in clean.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((hex_part, rest)) = line.split_once(|c: char| c.is_ascii_whitespace()) else {
            continue;
        };
        let filename = rest.trim_start();
        let filename = filename.strip_prefix('*').unwrap_or(filename).trim();
        if !filename.eq_ignore_ascii_case(target_filename) {
            continue;
        }
        let digest = decode_hex_32(hex_part)
            .ok_or_else(|| format!("安全校验文件中 {target_filename} 的记录格式无效"))?;
        if let Some(prev) = found {
            if prev != digest {
                return Err(format!("安全校验文件中存在冲突的 {target_filename} 记录"));
            }
        } else {
            found = Some(digest);
        }
    }
    found.ok_or_else(|| format!("安全校验文件中未找到 {target_filename} 的记录"))
}

fn decode_hex_32(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    let bytes = hex.as_bytes();
    for i in 0..32 {
        let hi = hex_nibble(bytes[i * 2])?;
        let lo = hex_nibble(bytes[i * 2 + 1])?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn create_update_temp(current_exe: &Path, kind: &str) -> Result<(PathBuf, fs::File), String> {
    let dir = current_exe.parent().ok_or("找不到当前程序所在的文件夹")?;
    let name = current_exe
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("无法识别当前程序文件名")?;
    let pid = std::process::id();
    for attempt in 0..TEMP_ATTEMPTS {
        let candidate = dir.join(format!("{name}.statbar-update.{kind}.{pid}.{attempt}"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("当前文件夹没有写入权限，无法保存更新文件：{e}")),
        }
    }
    Err("无法在当前文件夹保存更新文件".into())
}

pub fn stage_exe(current_exe: &Path, exe_bytes: &[u8]) -> Result<PathBuf, String> {
    let (path, mut file) = create_update_temp(current_exe, "new")?;
    let res = file.write_all(exe_bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(err) = res {
        let _ = fs::remove_file(&path);
        return Err(format!("写入新版本程序失败：{err}"));
    }
    Ok(path)
}

pub struct SwapTransaction {
    pub current_exe: PathBuf,
    pub backup_path: PathBuf,
    staged_new: PathBuf,
}

impl SwapTransaction {
    pub fn rollback(self) {
        let _ = fs::rename(&self.current_exe, &self.staged_new);
        let _ = fs::rename(&self.backup_path, &self.current_exe);
        let _ = fs::remove_file(&self.staged_new);
    }
}

/// Replaces `current_exe` with `staged_new` by renaming the running binary aside first.
/// On Windows, renaming a running executable within the same directory succeeds while
/// overwriting it directly fails with sharing violation.
pub fn swap_executables(current_exe: &Path, staged_new: &Path) -> Result<SwapTransaction, String> {
    // Reserve a fresh name so rename only replaces our own empty file.
    let (backup_path, placeholder) = create_update_temp(current_exe, "old").inspect_err(|_| {
        let _ = fs::remove_file(staged_new);
    })?;
    drop(placeholder);
    if let Err(err) = fs::rename(current_exe, &backup_path) {
        let _ = fs::remove_file(&backup_path);
        let _ = fs::remove_file(staged_new);
        return Err(format!(
            "无法备份当前程序（可能没有权限或文件被占用）：{err}"
        ));
    }
    if let Err(err) = fs::rename(staged_new, current_exe) {
        let _ = fs::rename(&backup_path, current_exe);
        let _ = fs::remove_file(staged_new);
        return Err(format!("替换程序失败，已自动恢复旧版：{err}"));
    }

    Ok(SwapTransaction {
        current_exe: current_exe.to_path_buf(),
        backup_path,
        staged_new: staged_new.to_path_buf(),
    })
}

pub fn spawn_updated_and_handoff(tx: SwapTransaction) -> Result<(), String> {
    let pid = std::process::id().to_string();
    match Command::new(&tx.current_exe)
        .arg(AFTER_UPDATE_ARG)
        .arg(pid)
        .spawn()
    {
        Ok(_) => Ok(()),
        Err(err) => {
            tx.rollback();
            Err(format!("启动新版本失败，已恢复旧版本：{err}"))
        }
    }
}

pub fn parse_after_update_pid(args: impl IntoIterator<Item = String>) -> Option<u32> {
    let mut iter = args.into_iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == AFTER_UPDATE_ARG {
            return iter.next()?.parse::<u32>().ok().filter(|&pid| pid > 0);
        }
    }
    None
}

pub fn wait_for_process_exit(pid: u32, timeout: Duration) {
    let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            if !handle.is_invalid() {
                let _ = WaitForSingleObject(handle, ms);
                let _ = CloseHandle(handle);
            }
        }
    }
}

/// Only remove files named by this updater. Portable installs can share user directories.
pub fn cleanup_stale_files(current_exe: &Path, config_dir: &Path) {
    if let (Some(dir), Some(exe_name)) = (
        current_exe.parent(),
        current_exe.file_name().and_then(|n| n.to_str()),
    ) {
        let prefix = format!("{exe_name}.statbar-update.");
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let fname = entry.file_name();
                let Some(name) = fname.to_str() else { continue };
                if is_update_temp(name, &prefix) && entry.file_type().is_ok_and(|t| t.is_file()) {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }

    let updates_dir = config_dir.join("updates");
    if let Ok(entries) = fs::read_dir(&updates_dir) {
        for entry in entries.flatten() {
            if entry.file_name().to_str().is_some_and(is_partial_download)
                && entry.file_type().is_ok_and(|t| t.is_file())
            {
                let _ = fs::remove_file(entry.path());
            }
        }
        let _ = fs::remove_dir(&updates_dir);
    }
}

fn is_update_temp(name: &str, prefix: &str) -> bool {
    let Some((head, tail)) = name.split_at_checked(prefix.len()) else {
        return false;
    };
    let mut fields = tail.split('.');
    head.eq_ignore_ascii_case(prefix)
        && matches!(fields.next(), Some("old" | "new"))
        && fields.next().is_some_and(is_pid)
        && fields.next().is_some_and(|s| {
            s.parse::<u32>()
                .is_ok_and(|n| n < TEMP_ATTEMPTS && n.to_string() == s)
        })
        && fields.next().is_none()
}

fn is_pid(s: &str) -> bool {
    s.parse::<u32>().is_ok_and(|n| n > 0 && n.to_string() == s)
}

fn is_partial_download(name: &str) -> bool {
    let Some((version, pid)) = name
        .strip_prefix("StatBar_")
        .and_then(|s| s.strip_suffix(".part"))
        .and_then(|s| s.split_once("_x64-portable.zip."))
    else {
        return false;
    };
    is_pid(pid) && super::version::SemVer::parse(version).is_some_and(|v| v.to_string() == version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::{sha256, to_hex_lower};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "statbar-update-{tag}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn parses_sha256sums_with_bom_and_rejects_conflicts() {
        let digest = sha256(b"release-archive");
        let hex = to_hex_lower(&digest);
        let sums = format!(
            "\u{FEFF}{hex}  StatBar_0.2.0_x64-portable.zip\n\
             0000000000000000000000000000000000000000000000000000000000000000 *other.zip\n"
        );
        assert_eq!(
            parse_sha256sums(&sums, "StatBar_0.2.0_x64-portable.zip").unwrap(),
            digest
        );
        assert!(parse_sha256sums(&sums, "missing.zip").is_err());

        let conflict = format!(
            "{hex}  StatBar_0.2.0_x64-portable.zip\n\
             ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff  StatBar_0.2.0_x64-portable.zip\n"
        );
        assert!(parse_sha256sums(&conflict, "StatBar_0.2.0_x64-portable.zip").is_err());
    }

    #[test]
    fn swaps_rolls_back_and_cleans_only_update_leftovers() {
        let dir = TempDir::new("swap");
        let cfg = TempDir::new("cfg");
        let exe = dir.0.join("StatBar.exe");
        let user_file = dir.0.join("StatBar.exe.old");
        fs::write(&exe, b"old-binary").unwrap();
        fs::write(&user_file, b"keep-me").unwrap();
        assert!(is_install_dir_writable(&exe));

        let staged = stage_exe(&exe, b"new-binary").unwrap();
        let tx = swap_executables(&exe, &staged).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new-binary");
        assert_eq!(fs::read(&tx.backup_path).unwrap(), b"old-binary");
        assert_eq!(fs::read(&user_file).unwrap(), b"keep-me");

        // Rollback restores original binary and deletes staged copy.
        tx.rollback();
        assert_eq!(fs::read(&exe).unwrap(), b"old-binary");
        assert!(!staged.exists());

        // Forward swap + cleanup removes only the updater's backup, staging and partial files.
        let staged2 = stage_exe(&exe, b"new-binary-2").unwrap();
        let tx2 = swap_executables(&exe, &staged2).unwrap();
        let interrupted = stage_exe(&exe, b"partial").unwrap();
        let updates = cfg.0.join("updates");
        fs::create_dir_all(&updates).unwrap();
        fs::write(
            updates.join("StatBar_0.2.0-rc.1_x64-portable.zip.123.part"),
            b"part",
        )
        .unwrap();
        cleanup_stale_files(&exe, &cfg.0);
        assert_eq!(fs::read(&exe).unwrap(), b"new-binary-2");
        assert_eq!(fs::read(&user_file).unwrap(), b"keep-me");
        assert!(!tx2.backup_path.exists());
        assert!(!interrupted.exists());
        assert!(!updates.exists());
    }

    #[test]
    fn cleanup_preserves_unrelated_files_and_similar_names() {
        let dir = TempDir::new("preserve");
        let updates = dir.0.join("updates");
        fs::create_dir_all(&updates).unwrap();
        let user_files = [
            dir.0.join("StatBar.exe.old.123"),
            dir.0.join("StatBar.exe.new.123.1"),
            dir.0.join("StatBar.exe.statbar-update.old.123.1.bak"),
            dir.0.join("StatBar.exe.statbar-update.new.123..1"),
            updates.join("notes.txt"),
            updates.join("other.zip.part"),
            updates.join("StatBar_backup_x64-portable.zip.123.part"),
            updates.join("StatBar_0.2.0_x64-portable.zip.1.2.part"),
        ];
        for file in &user_files {
            fs::write(file, b"keep").unwrap();
        }
        cleanup_stale_files(&dir.0.join("StatBar.exe"), &dir.0);
        for file in &user_files {
            assert_eq!(fs::read(file).unwrap(), b"keep");
        }
    }

    #[test]
    fn parses_after_update_pid_argument() {
        assert_eq!(
            parse_after_update_pid(["StatBar.exe".into(), "--after-update".into(), "4321".into()]),
            Some(4321)
        );
        assert_eq!(parse_after_update_pid(["StatBar.exe".into()]), None);
        assert_eq!(
            parse_after_update_pid(["StatBar.exe".into(), "--after-update".into(), "0".into()]),
            None
        );
    }
}
