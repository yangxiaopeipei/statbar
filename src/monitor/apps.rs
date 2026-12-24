use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::Arc;
use std::time::Instant;

use windows::core::{Owned, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_NO_MORE_FILES, FILETIME, HANDLE, MAX_PATH, WAIT_TIMEOUT};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, GdiFlush, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC, HGDIOBJ,
};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows::Win32::System::Threading::{
    GetProcessIoCounters, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW,
    WaitForSingleObject, IO_COUNTERS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::Shell::{
    ExtractIconExW, SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON,
};
use windows::Win32::UI::WindowsAndMessaging::{DrawIconEx, DI_NORMAL, HICON};

use super::stats::ft_to_u64;

#[derive(Debug, Clone)]
pub struct AppEntry {
    pub pid: u32,
    /// Process creation time in 100 ns FILETIME ticks, used together with the PID.
    pub created: u64,
    pub name: String,
    pub cpu_pct: Option<f64>,
    pub memory_bytes: u64,
    pub read_bps: Option<f64>,
    pub write_bps: Option<f64>,
    /// Premultiplied 16x16 BGRA icon pixels (1024 bytes) if extracted.
    pub icon_bgra: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RankMode {
    Cpu,
    Memory,
    DiskIo,
}

#[derive(Clone, Copy)]
struct ProcessCounters {
    created: u64,
    cpu_ticks: u64,
    io: Option<(u64, u64)>,
}

impl ProcessCounters {
    fn read(handle: HANDLE, mode: RankMode, snapshot_started: u64) -> Option<Self> {
        let mut created = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        unsafe { GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut user) }.ok()?;
        let created = ft_to_u64(created);
        // A newer process may have taken the snapshot entry's PID before OpenProcess.
        if created == 0 || created >= snapshot_started {
            return None;
        }
        let cpu_ticks = ft_to_u64(kernel).checked_add(ft_to_u64(user))?;
        let io = if mode == RankMode::DiskIo {
            let mut io = IO_COUNTERS::default();
            unsafe { GetProcessIoCounters(handle, &mut io) }
                .ok()
                .map(|()| (io.ReadTransferCount, io.WriteTransferCount))
        } else {
            None
        };
        Some(Self {
            created,
            cpu_ticks,
            io,
        })
    }

    fn delta(self, old: Self) -> Option<(u64, Option<(u64, u64)>)> {
        if self.created != old.created {
            return None;
        }
        let cpu_ticks = self.cpu_ticks.checked_sub(old.cpu_ticks)?;
        let io = match (self.io, old.io) {
            (Some((read, write)), Some((old_read, old_write))) => {
                read.checked_sub(old_read).zip(write.checked_sub(old_write))
            }
            _ => None,
        };
        Some((cpu_ticks, io))
    }
}

const ICON_PENDING_LIMIT: usize = 16;
const ICON_CACHE_LIMIT: usize = 128;
const MAX_IMAGE_PATH: usize = 32768;

type IconPath = Arc<[u16]>;
type IconResult = (IconPath, Option<Vec<u8>>);

struct IconWorker {
    requests: SyncSender<IconPath>,
    results: Receiver<IconResult>,
}

impl IconWorker {
    fn spawn() -> Option<Self> {
        let (requests, work) = mpsc::sync_channel::<IconPath>(ICON_PENDING_LIMIT);
        let (results, completed) = mpsc::sync_channel(ICON_PENDING_LIMIT);
        std::thread::Builder::new()
            .name("app-icons".into())
            .spawn(move || {
                if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
                    return;
                }
                while let Ok(path) = work.recv() {
                    let icon = extract_process_icon_16(&path);
                    if results.send((path, icon)).is_err() {
                        break;
                    }
                }
                unsafe { CoUninitialize() };
            })
            .ok()?;
        Some(Self {
            requests,
            results: completed,
        })
    }
}

#[derive(Default)]
struct IconCache {
    worker: Option<IconWorker>,
    pending: HashSet<IconPath>,
    cached: HashMap<IconPath, Option<Vec<u8>>>,
    order: VecDeque<IconPath>,
}

impl IconCache {
    fn poll(&mut self) {
        while let Some(worker) = &self.worker {
            match worker.results.try_recv() {
                Ok((path, icon)) => {
                    self.pending.remove(&path);
                    if self.order.len() == ICON_CACHE_LIMIT {
                        if let Some(oldest) = self.order.pop_front() {
                            self.cached.remove(&oldest);
                        }
                    }
                    self.order.push_back(path.clone());
                    self.cached.insert(path, icon);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.pending.clear();
                    self.worker = None;
                }
            }
        }
    }

    fn get_or_request(&mut self, path: &[u16]) -> Option<Vec<u8>> {
        if let Some(icon) = self.cached.get(path) {
            return icon.clone();
        }
        if self.pending.len() < ICON_PENDING_LIMIT && !self.pending.contains(path) {
            if let Some(worker) = &self.worker {
                let path = IconPath::from(path);
                if worker.requests.try_send(path.clone()).is_ok() {
                    self.pending.insert(path);
                }
            }
        }
        None
    }
}

pub struct AppSampler {
    previous: HashMap<u32, ProcessCounters>,
    icons: IconCache,
    last_at: Option<Instant>,
    cpu_count: f64,
}

impl AppSampler {
    pub fn new() -> Self {
        let count = std::thread::available_parallelism()
            .map(|n| n.get() as f64)
            .unwrap_or(1.0)
            .max(1.0);
        Self {
            previous: HashMap::new(),
            icons: IconCache {
                worker: IconWorker::spawn(),
                ..Default::default()
            },
            last_at: None,
            cpu_count: count,
        }
    }

    pub fn has_baseline(&self) -> bool {
        self.last_at.is_some()
    }

    pub fn reset(&mut self) {
        self.previous.clear();
        self.last_at = None;
    }

    pub fn sample_top(&mut self, mode: RankMode, count: usize) -> Vec<AppEntry> {
        self.icons.poll();
        let now = Instant::now();
        let elapsed = self
            .last_at
            .map(|t| now.saturating_duration_since(t).as_secs_f64())
            .unwrap_or(0.0);
        // Keep the start time and counter baseline together if the snapshot fails.
        let snapshot_started = ft_to_u64(unsafe { GetSystemTimePreciseAsFileTime() });
        let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
            return Vec::new();
        };
        let snap = unsafe { Owned::new(snap) };

        let mut next_prev = HashMap::new();
        let mut entries = Vec::new();
        let mut pe = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if unsafe { Process32FirstW(*snap, &mut pe) }.is_err() {
            return Vec::new();
        }
        loop {
            if let Some((counters, entry, handle)) =
                self.sample_process(&pe, mode, elapsed, snapshot_started)
            {
                next_prev.insert(entry.pid, counters);
                let rank = match mode {
                    RankMode::Cpu => entry.cpu_pct,
                    RankMode::Memory => {
                        (entry.memory_bytes > 0).then_some(entry.memory_bytes as f64)
                    }
                    RankMode::DiskIo => entry.read_bps.zip(entry.write_bps).map(|(r, w)| r + w),
                };
                if let Some(rank) = rank {
                    entries.push((rank, entry, handle));
                }
            }
            match unsafe { Process32NextW(*snap, &mut pe) } {
                Ok(()) => (),
                Err(err) if err.code() == ERROR_NO_MORE_FILES.to_hresult() => break,
                Err(_) => return Vec::new(),
            }
        }
        self.previous = next_prev;
        self.last_at = Some(now);

        entries.sort_by(|a, b| b.0.total_cmp(&a.0));
        entries.truncate(count);
        if entries.is_empty() {
            return Vec::new();
        }
        // SHGetFileInfoW accepts at most MAX_PATH characters including the terminator.
        let mut path_buf = [0; MAX_PATH as usize];
        entries
            .into_iter()
            .map(|(_, mut app, handle)| {
                // Resolve just the ranked processes, with the same handles used for counters.
                // The worker only receives paths, so it cannot reopen a recycled PID.
                if let Some(path) = query_image_path(*handle, &mut path_buf) {
                    app.icon_bgra = self.icons.get_or_request(path);
                }
                app
            })
            .collect()
    }

    fn sample_process(
        &self,
        pe: &PROCESSENTRY32W,
        mode: RankMode,
        elapsed: f64,
        snapshot_started: u64,
    ) -> Option<(ProcessCounters, AppEntry, Owned<HANDLE>)> {
        let pid = pe.th32ProcessID;
        if pid == 0 {
            return None;
        }
        let handle = unsafe {
            Owned::new(
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                    false,
                    pid,
                )
                .ok()?,
            )
        };
        let counters = ProcessCounters::read(*handle, mode, snapshot_started)?;
        let mut pmc = PROCESS_MEMORY_COUNTERS {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            ..Default::default()
        };
        let cb = pmc.cb;
        let mem = unsafe { GetProcessMemoryInfo(*handle, &mut pmc, cb) }
            .ok()
            .map_or(0, |()| pmc.WorkingSetSize as u64);
        if unsafe { WaitForSingleObject(*handle, 0) } != WAIT_TIMEOUT {
            return None;
        }

        let mut cpu_pct = None;
        let mut read_bps = None;
        let mut write_bps = None;
        if elapsed > 0.0 {
            if let Some((ticks, io)) = self.previous.get(&pid).and_then(|old| counters.delta(*old))
            {
                // 100ns ticks -> 10_000_000 ticks/sec.
                cpu_pct = Some(
                    (100.0 * ticks as f64 / (elapsed * 10_000_000.0 * self.cpu_count))
                        .clamp(0.0, 100.0),
                );
                if let Some((read, write)) = io {
                    read_bps = Some(read as f64 / elapsed);
                    write_bps = Some(write as f64 / elapsed);
                }
            }
        }
        let end = pe
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(pe.szExeFile.len());
        let raw_name = OsString::from_wide(&pe.szExeFile[..end]);
        let raw_name = raw_name.to_string_lossy();
        let name = raw_name
            .strip_suffix(".exe")
            .or_else(|| raw_name.strip_suffix(".EXE"))
            .unwrap_or(&raw_name)
            .to_owned();
        let entry = AppEntry {
            pid,
            created: counters.created,
            name,
            cpu_pct,
            memory_bytes: mem,
            read_bps,
            write_bps,
            icon_bgra: None,
        };
        Some((counters, entry, handle))
    }
}

#[cfg(test)]
fn process_path(pid: u32) -> Option<Vec<u16>> {
    let handle =
        unsafe { Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?) };
    read_image_path(*handle)
}

pub fn process_path_at(pid: u32, created: u64) -> Option<Vec<u16>> {
    if created == 0 {
        return None;
    }
    let handle = unsafe {
        Owned::new(
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                pid,
            )
            .ok()?,
        )
    };
    let mut actual = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe { GetProcessTimes(*handle, &mut actual, &mut exit, &mut kernel, &mut user) }.ok()?;
    if ft_to_u64(actual) != created {
        return None;
    }
    // Use the same handle for identity and path, then reject an exited process.
    let path = read_image_path(*handle)?;
    (unsafe { WaitForSingleObject(*handle, 0) } == WAIT_TIMEOUT).then_some(path)
}

fn read_image_path(handle: HANDLE) -> Option<Vec<u16>> {
    let mut path_buf = vec![0u16; MAX_IMAGE_PATH];
    let len = query_image_path(handle, &mut path_buf)?.len();
    path_buf.truncate(len);
    Some(path_buf)
}

fn query_image_path(handle: HANDLE, path_buf: &mut [u16]) -> Option<&[u16]> {
    let mut len = path_buf.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(path_buf.as_mut_ptr()),
            &mut len,
        )
    }
    .ok()?;
    let path = path_buf.get(..=len as usize)?;
    if len == 0 || path.last() != Some(&0) || path.starts_with(&[b'\\' as u16; 2]) {
        return None;
    }
    Some(path)
}

fn extract_process_icon_16(path: &[u16]) -> Option<Vec<u8>> {
    if !(2..=MAX_PATH as usize).contains(&path.len()) || path.last() != Some(&0) {
        return None;
    }
    // Prefer the executable's own icon: a busy Shell can report success with a null HICON.
    let mut small = HICON::default();
    let count = unsafe { ExtractIconExW(PCWSTR(path.as_ptr()), 0, None, Some(&mut small), 1) };
    let small = unsafe { Owned::new(small) };
    if count == 1 && !small.is_invalid() {
        if let Some(pixels) = render_hicon_bgra_16(*small) {
            return Some(pixels);
        }
    }
    let mut shfi = SHFILEINFOW::default();
    let res = unsafe {
        SHGetFileInfoW(
            PCWSTR(path.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut shfi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_SMALLICON,
        )
    };
    let icon = unsafe { Owned::new(shfi.hIcon) };
    if res == 0 || icon.is_invalid() {
        return None;
    }
    render_hicon_bgra_16(*icon)
}

const ICON_SIZE: i32 = 16;
const ICON_BYTES: usize = (ICON_SIZE * ICON_SIZE * 4) as usize;

fn render_hicon_bgra_16(hicon: HICON) -> Option<Vec<u8>> {
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: ICON_SIZE,
                biHeight: -ICON_SIZE,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bmp = Owned::new(
            CreateDIBSection(HDC::default(), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?,
        );
        if bmp.is_invalid() || bits.is_null() {
            return None;
        }
        let dc = CreateCompatibleDC(HDC::default());
        if dc.is_invalid() {
            return None;
        }
        let old = SelectObject(dc, HGDIOBJ(bmp.0));
        let out = if old.is_invalid() {
            None
        } else {
            let draw_over = |background| {
                bits.cast::<u8>().write_bytes(background, ICON_BYTES);
                let drawn =
                    DrawIconEx(dc, 0, 0, hicon, ICON_SIZE, ICON_SIZE, 0, None, DI_NORMAL).is_ok();
                let flushed = GdiFlush().as_bool();
                let mut pixels = [0u8; ICON_BYTES];
                if drawn && flushed {
                    std::ptr::copy_nonoverlapping(
                        bits.cast::<u8>(),
                        pixels.as_mut_ptr(),
                        ICON_BYTES,
                    );
                    Some(pixels)
                } else {
                    None
                }
            };
            let out = draw_over(0)
                .zip(draw_over(255))
                .and_then(|(black, white)| recover_icon_bgra(black, white));
            SelectObject(dc, old);
            out
        };
        let _ = DeleteDC(dc);
        out
    }
}

fn recover_icon_bgra(mut black: [u8; ICON_BYTES], white: [u8; ICON_BYTES]) -> Option<Vec<u8>> {
    let mut visible = false;
    for (px, light) in black.chunks_exact_mut(4).zip(white.chunks_exact(4)) {
        // Drawing against black gives the premultiplied colors; the difference
        // on white gives transparency, including for legacy AND-masked black pixels.
        let gaps = [
            light[0].checked_sub(px[0])?,
            light[1].checked_sub(px[1])?,
            light[2].checked_sub(px[2])?,
        ];
        let min = *gaps.iter().min()?;
        let max = *gaps.iter().max()?;
        if max - min > 1 {
            return None; // Not representable as a source-over bitmap (legacy XOR).
        }
        let alpha = 255 - min;
        px[3] = alpha;
        for channel in &mut px[..3] {
            *channel = (*channel).min(alpha);
        }
        visible |= alpha != 0;
    }
    visible.then(|| black.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_process_sampler_returns_top_memory_processes() {
        let mut sampler = AppSampler::new();
        let top = sampler.sample_top(RankMode::Memory, 3);
        assert!(!top.is_empty());
        assert!(top.len() <= 3);
        let path = process_path(std::process::id()).unwrap();
        assert_eq!(path.last(), Some(&0));
        assert!(top[0].memory_bytes > 0);
    }

    #[test]
    fn process_path_at_requires_matching_creation_time() {
        let pid = std::process::id();
        let mut sampler = AppSampler::new();
        let top = sampler.sample_top(RankMode::Memory, usize::MAX);
        let entry = top
            .iter()
            .find(|app| app.pid == pid)
            .expect("sample this process");
        let path = process_path(pid).expect("resolve this executable path");
        assert_eq!(process_path_at(pid, entry.created), Some(path));
        assert!(process_path_at(pid, entry.created + 1).is_none());
        assert!(process_path_at(pid, 0).is_none());
    }

    #[test]
    fn counter_deltas_require_matching_process_and_monotonic_readings() {
        let old = ProcessCounters {
            created: 1,
            cpu_ticks: 20,
            io: Some((30, 40)),
        };
        let next = ProcessCounters {
            created: 1,
            cpu_ticks: 25,
            io: Some((33, 47)),
        };
        assert_eq!(next.delta(old), Some((5, Some((3, 7)))));
        assert_eq!(ProcessCounters { created: 2, ..next }.delta(old), None);
        assert_eq!(
            ProcessCounters {
                cpu_ticks: 19,
                ..next
            }
            .delta(old),
            None
        );
        assert_eq!(
            ProcessCounters { io: None, ..next }.delta(old),
            Some((5, None))
        );
        assert_eq!(
            next.delta(ProcessCounters { io: None, ..old }),
            Some((5, None))
        );
        assert_eq!(
            ProcessCounters {
                io: Some((29, 47)),
                ..next
            }
            .delta(old),
            Some((5, None))
        );
    }

    fn fake_icon_cache(capacity: usize) -> (IconCache, Receiver<IconPath>, SyncSender<IconResult>) {
        let (requests, work) = mpsc::sync_channel(capacity);
        let (complete, results) = mpsc::sync_channel(capacity);
        let cache = IconCache {
            worker: Some(IconWorker { requests, results }),
            ..Default::default()
        };
        (cache, work, complete)
    }

    #[test]
    fn icons_default_until_polled_and_deduplicate_by_full_path() {
        let (mut cache, work, complete) = fake_icon_cache(2);
        let a: Vec<_> = "C:\\a\\app.exe\0".encode_utf16().collect();
        let b: Vec<_> = "C:\\b\\app.exe\0".encode_utf16().collect();
        assert_eq!(cache.get_or_request(&a), None);
        assert_eq!(cache.get_or_request(&a), None);
        assert_eq!(cache.get_or_request(&b), None);
        let first = work.try_recv().unwrap();
        let second = work.try_recv().unwrap();
        assert_eq!(&*first, &a);
        assert_eq!(&*second, &b);
        assert_eq!(work.try_recv(), Err(TryRecvError::Empty));
        let icon = vec![255; ICON_BYTES];
        complete.try_send((first, Some(icon.clone()))).unwrap();
        complete.try_send((second, None)).unwrap();
        assert_eq!(cache.get_or_request(&a), None);
        cache.poll();
        assert_eq!(cache.get_or_request(&a), Some(icon));
        assert_eq!(cache.get_or_request(&b), None);
        assert_eq!(work.try_recv(), Err(TryRecvError::Empty));
    }

    #[test]
    fn icons_limit_outstanding_work_and_retry_when_space_is_available() {
        let (mut cache, work, complete) = fake_icon_cache(ICON_PENDING_LIMIT);
        let keys: Vec<Vec<u16>> = (0..=ICON_PENDING_LIMIT)
            .map(|i| format!("C:\\{i}.exe\0").encode_utf16().collect())
            .collect();
        for key in &keys {
            assert_eq!(cache.get_or_request(key), None);
        }
        assert_eq!(cache.pending.len(), ICON_PENDING_LIMIT);
        let rejected = &keys[ICON_PENDING_LIMIT];
        assert!(!cache.pending.contains(rejected.as_slice()));
        let first = work.try_recv().unwrap();
        assert_eq!(cache.get_or_request(rejected), None);
        assert!(!cache.pending.contains(rejected.as_slice()));
        complete.try_send((first, None)).unwrap();
        cache.poll();
        assert_eq!(cache.get_or_request(rejected), None);
        assert!(cache.pending.contains(rejected.as_slice()));
    }

    #[test]
    fn icon_worker_extracts_pixels_and_rejects_an_invalid_path() {
        let worker = IconWorker::spawn().expect("start COM icon worker");
        let valid =
            IconPath::from(process_path(std::process::id()).expect("resolve test executable path"));
        let missing = IconPath::from(&[0u16][..]);
        worker.requests.try_send(valid.clone()).unwrap();
        worker.requests.try_send(missing.clone()).unwrap();
        let timeout = std::time::Duration::from_secs(5);
        let (path, pixels) = worker.results.recv_timeout(timeout).unwrap();
        assert_eq!(path, valid);
        let pixels = pixels.expect("render the executable's shell icon");
        assert_eq!(pixels.len(), ICON_BYTES);
        assert!(pixels.chunks_exact(4).any(|px| px[3] > 0));
        assert!(pixels
            .chunks_exact(4)
            .all(|px| px[..3].iter().all(|&c| c <= px[3])));
        assert_eq!(
            worker.results.recv_timeout(timeout).unwrap(),
            (missing, None)
        );
    }

    #[test]
    fn icon_pixels_preserve_black_and_premultiplied_alpha_and_reject_invalid_draws() {
        let mut black = [0; ICON_BYTES];
        let mut white = [255; ICON_BYTES];
        white[..3].fill(0); // Opaque black, not transparent.
        black[4..7].copy_from_slice(&[20, 40, 60]);
        white[4..7].copy_from_slice(&[147, 167, 187]);
        let bgra = recover_icon_bgra(black, white).unwrap();
        assert_eq!(&bgra[..12], &[0, 0, 0, 255, 20, 40, 60, 128, 0, 0, 0, 0]);
        assert!(recover_icon_bgra([0; ICON_BYTES], [255; ICON_BYTES]).is_none());
        white[5] = 0;
        assert!(recover_icon_bgra(black, white).is_none());
    }
}
