pub mod apply;
pub mod version;
pub mod zip;

use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{Local, TimeZone};
use serde::{Deserialize, Serialize};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL, WM_APP};

use crate::config::Prefs;
use crate::crypto::sha256_file;
use crate::http::{download_to_file, get_text_checked, HttpRequestError};
use version::{current_version, SemVer};

pub const WM_UPDATE_DONE: u32 = WM_APP + 18;
pub const WM_UPDATE_PROGRESS: u32 = WM_APP + 19;
pub const WM_UPDATE_APPLY_DONE: u32 = WM_APP + 20;

pub const RELEASES_PAGE_URL: &str = "https://github.com/yangxiaopeipei/statbar/releases";
const API_LATEST_URL: &str = "https://api.github.com/repos/yangxiaopeipei/statbar/releases/latest";
const API_LIST_URL: &str = "https://api.github.com/repos/yangxiaopeipei/statbar/releases?per_page=20";
const GITHUB_API_HEADERS: &str =
    "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n";

const STARTUP_CHECK_DELAY: Duration = Duration::from_secs(15);
const CHECK_INTERVAL_SECS: i64 = 24 * 60 * 60;
const RETRY_INTERVAL: Duration = Duration::from_secs(60 * 60);
const MAX_API_BYTES: usize = 2 * 1024 * 1024;
const MAX_SUMS_BYTES: usize = 64 * 1024;
const MAX_ZIP_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub download_url: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag_name: String,
    pub prerelease: bool,
    pub published_date: Option<String>,
    pub notes_summary: String,
    pub html_url: String,
    pub portable_asset: Option<ReleaseAsset>,
    pub checksum_asset: Option<ReleaseAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(ReleaseInfo),
    Downloading {
        release: ReleaseInfo,
        downloaded: u64,
        total: Option<u64>,
    },
    Verifying(ReleaseInfo),
    Applying(ReleaseInfo),
    Error {
        message: String,
        release: Option<ReleaseInfo>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateNotice {
    pub title: String,
    pub body: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct UpdateCache {
    last_checked_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_notified_version: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

#[derive(Debug)]
enum CheckOutcome {
    UpToDate,
    Available(Box<ReleaseInfo>),
    Error(String),
}

#[derive(Debug)]
enum DownloadProgress {
    Downloading(u64, Option<u64>),
    Verifying,
}

enum DownloadOutcome {
    Staged(PathBuf),
    Cancelled,
    Error(String),
}

pub struct UpdateModule {
    pub state: UpdateState,
    pub install_dir_writable: bool,
    cache: UpdateCache,
    started_at: Instant,
    next_retry_at: Option<Instant>,
    check_seq: u64,
    pending_check: Arc<Mutex<Option<(u64, bool, CheckOutcome)>>>,
    download_seq: u64,
    download_cancel: Option<Arc<AtomicBool>>,
    pending_progress: Arc<Mutex<Option<(u64, DownloadProgress)>>>,
    pending_download: Arc<Mutex<Option<(u64, DownloadOutcome)>>>,
}

impl UpdateModule {
    pub fn new() -> Self {
        let writable = std::env::current_exe()
            .map(|p| apply::is_install_dir_writable(&p))
            .unwrap_or(false);
        Self {
            state: UpdateState::Idle,
            install_dir_writable: writable,
            cache: load_cache(),
            started_at: Instant::now(),
            next_retry_at: None,
            check_seq: 0,
            pending_check: Arc::new(Mutex::new(None)),
            download_seq: 0,
            download_cancel: None,
            pending_progress: Arc::new(Mutex::new(None)),
            pending_download: Arc::new(Mutex::new(None)),
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self.state,
            UpdateState::Checking
                | UpdateState::Downloading { .. }
                | UpdateState::Verifying(_)
                | UpdateState::Applying(_)
        )
    }

    pub fn active_release(&self) -> Option<&ReleaseInfo> {
        match &self.state {
            UpdateState::Available(r)
            | UpdateState::Downloading { release: r, .. }
            | UpdateState::Verifying(r)
            | UpdateState::Applying(r) => Some(r),
            UpdateState::Error { release, .. } => release.as_ref(),
            _ => None,
        }
    }

    pub fn unskipped_available(&self, prefs: &Prefs) -> Option<&ReleaseInfo> {
        match &self.state {
            UpdateState::Available(r) if !prefs.is_version_skipped(&r.version) => Some(r),
            _ => None,
        }
    }

    pub fn can_self_update(&self, release: &ReleaseInfo) -> Result<(), &'static str> {
        if !self.install_dir_writable {
            return Err("当前文件夹没有写入权限，请前往下载页手动下载替换。");
        }
        if release.portable_asset.is_none() {
            return Err("未找到此版本的压缩包，请前往下载页手动下载。");
        }
        if release.checksum_asset.is_none() {
            return Err("此版本缺少安全校验文件，为保障安全请前往下载页手动下载。");
        }
        Ok(())
    }

    pub fn release_page_url(&self) -> &str {
        self.active_release()
            .map(|r| r.html_url.as_str())
            .filter(|u| is_allowed_release_page(u))
            .unwrap_or(RELEASES_PAGE_URL)
    }

    pub fn last_checked_label(&self) -> Option<String> {
        if self.cache.last_checked_at <= 0 {
            return None;
        }
        let today = Local::now().date_naive();
        Local
            .timestamp_opt(self.cache.last_checked_at, 0)
            .single()
            .map(|dt| {
                if dt.date_naive() == today {
                    format!("今天 {}", dt.format("%H:%M"))
                } else {
                    dt.format("%m/%d %H:%M").to_string()
                }
            })
    }

    pub fn poll_if_due(&mut self, host_hwnd: HWND, prefs: &Prefs) {
        if !prefs.auto_check_updates || self.is_busy() {
            return;
        }
        if self.started_at.elapsed() < STARTUP_CHECK_DELAY {
            return;
        }
        if self.next_retry_at.is_some_and(|t| Instant::now() < t) {
            return;
        }
        let now = now_unix();
        if self.cache.last_checked_at > 0 && now.saturating_sub(self.cache.last_checked_at) < CHECK_INTERVAL_SECS {
            return;
        }
        self.check_now(host_hwnd, prefs, false);
    }

    pub fn check_now(&mut self, host_hwnd: HWND, prefs: &Prefs, manual: bool) {
        if self.is_busy() {
            return;
        }
        if let Ok(exe) = std::env::current_exe() {
            self.install_dir_writable = apply::is_install_dir_writable(&exe);
        }
        self.check_seq = self.check_seq.wrapping_add(1);
        let seq = self.check_seq;
        let include_prerelease = prefs.include_prerelease;
        self.state = UpdateState::Checking;
        self.next_retry_at = None;
        let pending = Arc::clone(&self.pending_check);
        let raw_hwnd = host_hwnd.0 as isize;
        std::thread::spawn(move || {
            let outcome = fetch_latest_release(&current_version(), include_prerelease);
            if let Ok(mut guard) = pending.lock() {
                *guard = Some((seq, manual, outcome));
            }
            unsafe {
                let _ = PostMessageW(
                    HWND(raw_hwnd as *mut c_void),
                    WM_UPDATE_DONE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    pub fn on_check_done(&mut self, prefs: &Prefs) -> Option<UpdateNotice> {
        let item = self.pending_check.lock().ok().and_then(|mut g| g.take())?;
        let (seq, manual, outcome) = item;
        if seq != self.check_seq {
            return None;
        }
        match outcome {
            CheckOutcome::UpToDate => {
                self.cache.last_checked_at = now_unix();
                save_cache(&self.cache);
                self.next_retry_at = None;
                self.state = UpdateState::UpToDate;
                None
            }
            CheckOutcome::Available(release) => {
                let release = *release;
                self.cache.last_checked_at = now_unix();
                let should_notify = !manual
                    && !prefs.is_version_skipped(&release.version)
                    && self.cache.last_notified_version.as_deref() != Some(release.version.as_str());
                if should_notify {
                    self.cache.last_notified_version = Some(release.version.clone());
                }
                save_cache(&self.cache);
                self.next_retry_at = None;
                let notice = should_notify.then(|| {
                    let body = if self.can_self_update(&release).is_ok() {
                        "点击查看更新内容，支持自动下载并更新。"
                    } else {
                        "点击查看更新内容，并前往下载页手动下载。"
                    };
                    UpdateNotice {
                        title: format!("StatBar 发现新版本 v{}", release.version),
                        body: body.into(),
                    }
                });
                self.state = UpdateState::Available(release);
                notice
            }
            CheckOutcome::Error(message) => {
                self.next_retry_at = Some(Instant::now() + RETRY_INTERVAL);
                if manual {
                    self.state = UpdateState::Error {
                        message,
                        release: None,
                    };
                } else {
                    self.state = UpdateState::Idle;
                }
                None
            }
        }
    }

    pub fn on_channel_changed(&mut self, host_hwnd: HWND, prefs: &Prefs) {
        if matches!(
            self.state,
            UpdateState::Downloading { .. } | UpdateState::Verifying(_) | UpdateState::Applying(_)
        ) {
            return;
        }
        self.check_seq = self.check_seq.wrapping_add(1);
        self.state = UpdateState::Idle;
        if prefs.auto_check_updates {
            self.check_now(host_hwnd, prefs, false);
        }
    }

    pub fn start_download(&mut self, host_hwnd: HWND) {
        let Some(release) = self.active_release().cloned() else {
            return;
        };
        if matches!(
            self.state,
            UpdateState::Checking
                | UpdateState::Downloading { .. }
                | UpdateState::Verifying(_)
                | UpdateState::Applying(_)
        ) {
            return;
        }
        if let Ok(exe) = std::env::current_exe() {
            self.install_dir_writable = apply::is_install_dir_writable(&exe);
        }
        if let Err(reason) = self.can_self_update(&release) {
            self.state = UpdateState::Error {
                message: reason.into(),
                release: Some(release),
            };
            return;
        }
        let Some(zip_asset) = release.portable_asset.clone() else {
            return;
        };
        let Some(sums_asset) = release.checksum_asset.clone() else {
            return;
        };
        let Ok(current_exe) = std::env::current_exe() else {
            self.state = UpdateState::Error {
                message: "找不到当前程序位置，请前往下载页手动下载。".into(),
                release: Some(release),
            };
            return;
        };

        self.download_seq = self.download_seq.wrapping_add(1);
        let seq = self.download_seq;
        let cancel = Arc::new(AtomicBool::new(false));
        self.download_cancel = Some(Arc::clone(&cancel));
        self.state = UpdateState::Downloading {
            release: release.clone(),
            downloaded: 0,
            total: (zip_asset.size > 0).then_some(zip_asset.size),
        };
        let pending_progress = Arc::clone(&self.pending_progress);
        let pending_download = Arc::clone(&self.pending_download);
        let raw_hwnd = host_hwnd.0 as isize;
        let updates_dir = Prefs::config_dir().join("updates");

        std::thread::spawn(move || {
            let outcome = download_verify_and_stage(
                &zip_asset,
                &sums_asset,
                &current_exe,
                &updates_dir,
                &cancel,
                |progress| {
                    if let Ok(mut g) = pending_progress.lock() {
                        *g = Some((seq, progress));
                    }
                    unsafe {
                        let _ = PostMessageW(
                            HWND(raw_hwnd as *mut c_void),
                            WM_UPDATE_PROGRESS,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                },
            );
            if let Ok(mut g) = pending_download.lock() {
                *g = Some((seq, outcome));
            }
            unsafe {
                let _ = PostMessageW(
                    HWND(raw_hwnd as *mut c_void),
                    WM_UPDATE_APPLY_DONE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    pub fn cancel_download(&mut self) {
        if let Some(flag) = self.download_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.download_seq = self.download_seq.wrapping_add(1);
        if let UpdateState::Downloading { release, .. } = &self.state {
            self.state = UpdateState::Available(release.clone());
        }
    }

    pub fn on_progress(&mut self) {
        let Some((seq, progress)) = self.pending_progress.lock().ok().and_then(|mut g| g.take())
        else {
            return;
        };
        if seq != self.download_seq {
            return;
        }
        match (&mut self.state, progress) {
            (
                UpdateState::Downloading {
                    downloaded, total, ..
                },
                DownloadProgress::Downloading(dl, tot),
            ) => {
                *downloaded = dl;
                if tot.is_some() {
                    *total = tot;
                }
            }
            (UpdateState::Downloading { release, .. }, DownloadProgress::Verifying) => {
                self.state = UpdateState::Verifying(release.clone());
            }
            _ => {}
        }
    }

    /// Consumes the finished download/verify/stage result. Returns `Some(staged_exe)`
    /// when ready to swap and restart immediately on the UI thread.
    pub fn on_download_done(&mut self) -> Option<PathBuf> {
        let (seq, outcome) = self.pending_download.lock().ok().and_then(|mut g| g.take())?;
        if seq != self.download_seq {
            if let DownloadOutcome::Staged(path) = outcome {
                let _ = fs::remove_file(path);
            }
            return None;
        }
        self.download_cancel = None;
        let release = self.active_release().cloned();
        match outcome {
            DownloadOutcome::Staged(path) => {
                if let Some(rel) = release {
                    self.state = UpdateState::Applying(rel);
                }
                Some(path)
            }
            DownloadOutcome::Cancelled => {
                self.state = match release {
                    Some(r) => UpdateState::Available(r),
                    None => UpdateState::Idle,
                };
                None
            }
            DownloadOutcome::Error(message) => {
                self.state = UpdateState::Error { message, release };
                None
            }
        }
    }

    pub fn mark_apply_failed(&mut self, message: String) {
        let release = self.active_release().cloned();
        self.state = UpdateState::Error { message, release };
    }
}

fn download_verify_and_stage(
    zip_asset: &ReleaseAsset,
    sums_asset: &ReleaseAsset,
    current_exe: &Path,
    updates_dir: &Path,
    cancel: &AtomicBool,
    mut report: impl FnMut(DownloadProgress),
) -> DownloadOutcome {
    if !is_allowed_download_url(&sums_asset.download_url)
        || !is_allowed_download_url(&zip_asset.download_url)
    {
        return DownloadOutcome::Error("下载地址不在官方信任范围内，已取消下载。".into());
    }
    if cancel.load(Ordering::Relaxed) {
        return DownloadOutcome::Cancelled;
    }

    let sums_text = match get_text_checked(
        &sums_asset.download_url,
        "Accept: text/plain, application/octet-stream\r\n",
        15_000,
        MAX_SUMS_BYTES,
        is_allowed_download_url,
    ) {
        Ok(text) => text,
        Err(HttpRequestError::Cancelled) => return DownloadOutcome::Cancelled,
        Err(e) => return DownloadOutcome::Error(format!("下载校验文件失败：{}", friendly_http_error(&e))),
    };

    let expected_hash = match apply::parse_sha256sums(&sums_text, &zip_asset.name) {
        Ok(h) => h,
        Err(e) => return DownloadOutcome::Error(e),
    };

    let part_path = updates_dir.join(format!("{}.{}.part", zip_asset.name, std::process::id()));
    let mut last_report = Instant::now() - Duration::from_secs(1);
    let mut last_bytes = 0u64;
    let dl = download_to_file(
        &zip_asset.download_url,
        &part_path,
        "Accept: application/octet-stream\r\n",
        15_000,
        30_000,
        MAX_ZIP_BYTES,
        cancel,
        is_allowed_download_url,
        |downloaded, total| {
            let now = Instant::now();
            if downloaded == 0
                || total.is_some_and(|t| downloaded >= t)
                || now.duration_since(last_report) >= Duration::from_millis(90)
                || downloaded.saturating_sub(last_bytes) >= 128 * 1024
            {
                last_report = now;
                last_bytes = downloaded;
                report(DownloadProgress::Downloading(downloaded, total));
            }
        },
    );
    if let Err(err) = dl {
        let _ = fs::remove_file(&part_path);
        return match err {
            HttpRequestError::Cancelled => DownloadOutcome::Cancelled,
            other => DownloadOutcome::Error(format!("下载更新包失败：{}", friendly_http_error(&other))),
        };
    }

    if cancel.load(Ordering::Relaxed) {
        let _ = fs::remove_file(&part_path);
        return DownloadOutcome::Cancelled;
    }

    report(DownloadProgress::Verifying);

    let actual_hash = match sha256_file(&part_path) {
        Ok(h) => h,
        Err(e) => {
            let _ = fs::remove_file(&part_path);
            return DownloadOutcome::Error(format!("校验下载文件失败：{e}"));
        }
    };
    if actual_hash != expected_hash {
        let _ = fs::remove_file(&part_path);
        return DownloadOutcome::Error(
            "安全校验未通过：下载的安装包与官方校验信息不一致，已停止更新。".into(),
        );
    }

    let zip_bytes = match fs::read(&part_path) {
        Ok(b) => b,
        Err(e) => {
            let _ = fs::remove_file(&part_path);
            return DownloadOutcome::Error(format!("读取安装包失败：{e}"));
        }
    };
    let _ = fs::remove_file(&part_path);

    let exe_bytes = match zip::extract_portable_exe(&zip_bytes, "StatBar.exe") {
        Ok(b) => b,
        Err(e) => return DownloadOutcome::Error(e),
    };

    if cancel.load(Ordering::Relaxed) {
        return DownloadOutcome::Cancelled;
    }

    match apply::stage_exe(current_exe, &exe_bytes) {
        Ok(staged) => DownloadOutcome::Staged(staged),
        Err(e) => DownloadOutcome::Error(e),
    }
}

fn fetch_latest_release(current: &SemVer, include_prerelease: bool) -> CheckOutcome {
    if !include_prerelease {
        match get_text_checked(
            API_LATEST_URL,
            GITHUB_API_HEADERS,
            10_000,
            MAX_API_BYTES,
            is_allowed_api_url,
        ) {
            Ok(raw) => match serde_json::from_str::<GhRelease>(&raw) {
                Ok(rel) => select_release(current, vec![rel], false),
                Err(_) => CheckOutcome::Error("读取版本信息失败，请稍后重试。".into()),
            },
            Err(HttpRequestError::Status(404)) => CheckOutcome::UpToDate,
            Err(e) => CheckOutcome::Error(friendly_http_error(&e)),
        }
    } else {
        match get_text_checked(
            API_LIST_URL,
            GITHUB_API_HEADERS,
            10_000,
            MAX_API_BYTES,
            is_allowed_api_url,
        ) {
            Ok(raw) => match serde_json::from_str::<Vec<GhRelease>>(&raw) {
                Ok(list) => select_release(current, list, true),
                Err(_) => CheckOutcome::Error("读取版本列表失败，请稍后重试。".into()),
            },
            Err(e) => CheckOutcome::Error(friendly_http_error(&e)),
        }
    }
}

fn select_release(current: &SemVer, releases: Vec<GhRelease>, include_prerelease: bool) -> CheckOutcome {
    let mut best: Option<(SemVer, GhRelease)> = None;
    for rel in releases {
        if rel.draft {
            continue;
        }
        let Some(ver) = SemVer::parse(&rel.tag_name) else {
            continue;
        };
        let is_pre = rel.prerelease || ver.is_prerelease();
        if is_pre && !include_prerelease {
            continue;
        }
        if best.as_ref().is_none_or(|(best_ver, _)| ver > *best_ver) {
            best = Some((ver, rel));
        }
    }
    let Some((best_ver, rel)) = best else {
        return CheckOutcome::UpToDate;
    };
    if best_ver <= *current {
        return CheckOutcome::UpToDate;
    }
    CheckOutcome::Available(Box::new(convert_release(best_ver, rel)))
}

fn convert_release(ver: SemVer, rel: GhRelease) -> ReleaseInfo {
    let version = ver.to_string();
    let prerelease = rel.prerelease || ver.is_prerelease();
    let expected_zip = format!("StatBar_{version}_x64-portable.zip");
    let portable_asset = rel
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(&expected_zip))
        .or_else(|| {
            rel.assets.iter().find(|a| {
                let lower = a.name.to_ascii_lowercase();
                lower.starts_with("statbar_") && lower.ends_with("_x64-portable.zip")
            })
        })
        .filter(|a| is_allowed_download_url(&a.browser_download_url))
        .map(|a| ReleaseAsset {
            name: a.name.clone(),
            download_url: a.browser_download_url.clone(),
            size: a.size,
        });
    let checksum_asset = rel
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"))
        .filter(|a| is_allowed_download_url(&a.browser_download_url))
        .map(|a| ReleaseAsset {
            name: a.name.clone(),
            download_url: a.browser_download_url.clone(),
            size: a.size,
        });
    let html_url = if is_allowed_release_page(&rel.html_url) {
        rel.html_url
    } else {
        RELEASES_PAGE_URL.to_string()
    };
    let published_date = rel
        .published_at
        .as_deref()
        .and_then(|s| s.get(..10))
        .filter(|d| d.len() == 10 && d.as_bytes()[4] == b'-' && d.as_bytes()[7] == b'-')
        .map(str::to_string);
    let notes_summary = summarize_notes(rel.body.as_deref().unwrap_or(""));
    ReleaseInfo {
        version,
        tag_name: rel.tag_name,
        prerelease,
        published_date,
        notes_summary,
        html_url,
        portable_asset,
        checksum_asset,
    }
}

pub fn summarize_notes(body: &str) -> String {
    let mut lines = Vec::new();
    for raw in body.lines() {
        let trimmed = raw.trim();
        if trimmed == "---" || trimmed.starts_with("### 下载说明") || trimmed.starts_with("### Downloads") {
            break;
        }
        if trimmed.is_empty()
            || trimmed.starts_with("**Full Changelog**")
            || trimmed.starts_with("### 更新内容")
            || trimmed.starts_with("### What's Changed")
            || trimmed.starts_with("> ")
        {
            continue;
        }
        let cleaned = trimmed
            .trim_start_matches('#')
            .trim()
            .replace("**", "")
            .replace('`', "");
        if cleaned.is_empty() {
            continue;
        }
        lines.push(cleaned);
        if lines.len() >= 4 {
            break;
        }
    }
    if lines.is_empty() {
        return "点击查看发布页了解完整更新内容。".into();
    }
    let joined = lines.join("\n");
    truncate_chars(&joined, 220)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn extract_https_host(url: &str) -> Option<&str> {
    if url.bytes().any(|b| b.is_ascii_control() || b == b' ') {
        return None;
    }
    let rest = url.strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let host = authority.split(':').next()?;
    if host.is_empty() {
        None
    } else {
        Some(host)
    }
}

pub fn is_allowed_release_page(url: &str) -> bool {
    if url.bytes().any(|b| b.is_ascii_control() || b == b' ') {
        return false;
    }
    url.starts_with("https://github.com/yangxiaopeipei/statbar/")
        || url == "https://github.com/yangxiaopeipei/statbar"
}

pub fn open_release_page(url: &str) -> bool {
    let safe = if is_allowed_release_page(url) {
        url
    } else {
        RELEASES_PAGE_URL
    };
    let w = crate::ui::to_wide(safe);
    unsafe {
        ShellExecuteW(
            HWND::default(),
            windows::core::w!("open"),
            PCWSTR(w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
        .0 as isize
            > 32
    }
}

pub fn is_allowed_api_url(url: &str) -> bool {
    extract_https_host(url).is_some_and(|host| host.eq_ignore_ascii_case("api.github.com"))
}

pub fn is_allowed_download_url(url: &str) -> bool {
    extract_https_host(url).is_some_and(|host| {
        let h = host.to_ascii_lowercase();
        h == "github.com" || h == "api.github.com" || h.ends_with(".githubusercontent.com")
    })
}

fn friendly_http_error(err: &HttpRequestError) -> String {
    match err {
        HttpRequestError::Cancelled => "已取消".into(),
        HttpRequestError::Status(403 | 429) => {
            "请求过于频繁，请稍后再试，或前往发布页查看。".into()
        }
        HttpRequestError::Status(code) => format!("服务器出错（错误码 {code}），请稍后重试。"),
        HttpRequestError::Message(_) => "网络连接失败，请检查网络或代理设置后重试。".into(),
    }
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn load_cache() -> UpdateCache {
    let path = Prefs::config_dir().join("update.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_cache(cache: &UpdateCache) {
    let dir = Prefs::config_dir();
    let _ = fs::create_dir_all(&dir);
    let dest = dir.join("update.json");
    let tmp = dir.join(format!("update.{}.tmp", std::process::id()));
    if let Ok(json) = serde_json::to_string(cache) {
        if fs::write(&tmp, json).is_ok()
            && fs::rename(&tmp, &dest).is_err()
        {
            let _ = fs::remove_file(&dest);
            if fs::rename(&tmp, &dest).is_err() {
                let _ = fs::remove_file(&tmp);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gh_release(tag: &str, prerelease: bool, draft: bool) -> GhRelease {
        let ver = tag.trim_start_matches('v');
        GhRelease {
            tag_name: tag.into(),
            draft,
            prerelease,
            html_url: format!("https://github.com/yangxiaopeipei/statbar/releases/tag/{tag}"),
            body: Some("### 更新内容\n- 新增应用内自动更新\n---\n### 下载说明\nignored".into()),
            published_at: Some("2026-12-25T10:00:00Z".into()),
            assets: vec![
                GhAsset {
                    name: format!("StatBar_{ver}_x64-portable.zip"),
                    browser_download_url: format!(
                        "https://github.com/yangxiaopeipei/statbar/releases/download/{tag}/StatBar_{ver}_x64-portable.zip"
                    ),
                    size: 2_500_000,
                },
                GhAsset {
                    name: "SHA256SUMS.txt".into(),
                    browser_download_url: format!(
                        "https://github.com/yangxiaopeipei/statbar/releases/download/{tag}/SHA256SUMS.txt"
                    ),
                    size: 120,
                },
            ],
        }
    }

    #[test]
    fn selects_highest_eligible_release_by_channel() {
        let cur = SemVer::parse("0.1.0").unwrap();
        let list = vec![
            gh_release("v0.3.0", false, true),         // draft ignored
            gh_release("v0.2.0-beta.1", true, false),  // prerelease
            gh_release("v0.1.5", false, false),        // stable
            gh_release("v0.1.0", false, false),        // current
        ];

        match select_release(&cur, list, false) {
            CheckOutcome::Available(r) => {
                assert_eq!(r.version, "0.1.5");
                assert!(!r.prerelease);
                assert!(r.portable_asset.is_some());
                assert!(r.checksum_asset.is_some());
                assert_eq!(r.published_date.as_deref(), Some("2026-12-25"));
                assert_eq!(r.notes_summary, "- 新增应用内自动更新");
            }
            other => panic!("expected 0.1.5, got {other:?}"),
        }

        let list2 = vec![
            gh_release("v0.2.0-beta.1", true, false),
            gh_release("v0.1.5", false, false),
        ];
        match select_release(&cur, list2, true) {
            CheckOutcome::Available(r) => {
                assert_eq!(r.version, "0.2.0-beta.1");
                assert!(r.prerelease);
            }
            other => panic!("expected 0.2.0-beta.1, got {other:?}"),
        }
    }

    #[test]
    fn enforces_trusted_github_urls() {
        assert!(is_allowed_release_page(
            "https://github.com/yangxiaopeipei/statbar/releases/tag/v0.2.0"
        ));
        assert!(!is_allowed_release_page("https://github.com/evil/statbar/releases"));
        assert!(!is_allowed_release_page("http://github.com/yangxiaopeipei/statbar/releases"));

        assert!(is_allowed_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset/123"
        ));
        assert!(is_allowed_download_url(
            "https://release-assets.githubusercontent.com/abc"
        ));
        assert!(is_allowed_download_url(
            "https://github.com/yangxiaopeipei/statbar/releases/download/v0.2.0/StatBar.zip"
        ));
        assert!(!is_allowed_download_url("http://github.com/file.zip"));
        assert!(!is_allowed_download_url("https://githubusercontent.com.evil.example/file.zip"));
        assert!(!is_allowed_download_url("https://github.com@evil.example/file.zip"));
    }

    #[test]
    fn silent_check_notifies_once_and_respects_skipped_version() {
        let mut module = UpdateModule::new();
        module.install_dir_writable = true;
        module.cache = UpdateCache::default();
        let mut prefs = Prefs::default();
        let rel = convert_release(
            SemVer::parse("0.2.0").unwrap(),
            gh_release("v0.2.0", false, false),
        );

        // First silent check emits notification
        module.check_seq = 1;
        *module.pending_check.lock().unwrap() = Some((1, false, CheckOutcome::Available(Box::new(rel.clone()))));
        assert!(module.on_check_done(&prefs).is_some());
        assert!(module.unskipped_available(&prefs).is_some());

        // Second silent check for same version does not repeat balloon
        module.check_seq = 2;
        *module.pending_check.lock().unwrap() = Some((2, false, CheckOutcome::Available(Box::new(rel.clone()))));
        assert!(module.on_check_done(&prefs).is_none());

        // Skipped version never triggers notification and hides unskipped badge
        prefs.skipped_version = Some("0.2.0".into());
        module.cache.last_notified_version = None;
        module.check_seq = 3;
        *module.pending_check.lock().unwrap() = Some((3, false, CheckOutcome::Available(Box::new(rel))));
        assert!(module.on_check_done(&prefs).is_none());
        assert!(module.unskipped_available(&prefs).is_none());
    }
}
