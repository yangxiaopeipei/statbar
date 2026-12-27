use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use serde::{Deserialize, Serialize};

use super::disks::PERF_MAX_AGE;
use super::stats::Snapshot;

const HISTORY_VERSION: u32 = 1;
const HISTORY_FILE: &str = "history.json";

/// Tier 1 (raw): retains ~6 min of raw samples for 30s / 1m / 5m windows.
pub const RAW_RETENTION_MS: i64 = 6 * 60 * 1000;
const RAW_MAX_POINTS: usize = 450;

/// Tier 2 (medium): 10s buckets, retains ~65 min for 15m / 30m / 1h windows.
pub const MEDIUM_STEP_MS: i64 = 10 * 1000;
pub const MEDIUM_RETENTION_MS: i64 = 65 * 60 * 1000;
const MEDIUM_MAX_POINTS: usize = 420;

/// Periodic background flush cadence.
const AUTO_SAVE_INTERVAL: Duration = Duration::from_secs(60);

pub fn now_unix_ms() -> i64 {
    Utc::now().timestamp_millis()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuPoint {
    pub luid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_max: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temp: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskPoint {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_max: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryPoint {
    pub ts: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_max: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kernel: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mem_pct: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mem_pct_max: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mem_bytes: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_max: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_temp: Option<f32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gpus: Vec<GpuPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_read: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_write: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_read_max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_write_max: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disks: Vec<DiskPoint>,
    #[serde(default)]
    pub net_up_hw: f64,
    #[serde(default)]
    pub net_down_hw: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net_up_hw_max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net_down_hw_max: Option<f64>,
    #[serde(default)]
    pub net_up_all: f64,
    #[serde(default)]
    pub net_down_all: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net_up_all_max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net_down_all_max: Option<f64>,
}

impl HistoryPoint {
    pub fn from_snapshot(snap: &Snapshot, ts_ms: i64) -> Self {
        let round1 = |v: f64| ((v * 10.0).round() / 10.0) as f32;
        let round_bytes = |v: f64| v.round();

        let disk_fresh = snap
            .disk_sample_at
            .is_some_and(|at| snap.at.saturating_duration_since(at) <= PERF_MAX_AGE);
        let disk_read = disk_fresh.then_some(snap.disk_read_bps).flatten().map(round_bytes);
        let disk_write = disk_fresh.then_some(snap.disk_write_bps).flatten().map(round_bytes);

        let disks = snap
            .disks
            .iter()
            .filter_map(|d| {
                let fresh = d
                    .sample_at
                    .is_some_and(|at| snap.at.saturating_duration_since(at) <= PERF_MAX_AGE);
                if !fresh || (d.read_bps.is_none() && d.write_bps.is_none()) {
                    return None;
                }
                let r = d.read_bps.map(round_bytes);
                let w = d.write_bps.map(round_bytes);
                Some(DiskPoint {
                    id: d.id.clone(),
                    read: r,
                    write: w,
                    read_max: None,
                    write_max: None,
                })
            })
            .collect();

        let gpus = snap
            .gpus
            .iter()
            .map(|g| GpuPoint {
                luid: g.luid.clone(),
                load: g.load.map(round1),
                load_max: None,
                temp: g.temp_c.map(round1),
            })
            .collect();

        let mem_pct = snap.memory_percent().map(round1);
        let mem_bytes = mem_pct.map(|_| round_bytes(snap.memory));

        Self {
            ts: ts_ms,
            cpu: snap.cpu.map(round1),
            cpu_max: None,
            user: snap.cpu.map(|_| round1(snap.user)),
            kernel: snap.cpu.map(|_| round1(snap.kernel)),
            mem_pct,
            mem_pct_max: None,
            mem_bytes,
            gpu: snap.gpu.map(round1),
            gpu_max: None,
            gpu_temp: snap.gpu_temp_c.map(round1),
            gpus,
            disk_read,
            disk_write,
            disk_read_max: None,
            disk_write_max: None,
            disks,
            net_up_hw: round_bytes(snap.effective_net_up(false)),
            net_down_hw: round_bytes(snap.effective_net_down(false)),
            net_up_hw_max: None,
            net_down_hw_max: None,
            net_up_all: round_bytes(snap.effective_net_up(true)),
            net_down_all: round_bytes(snap.effective_net_down(true)),
            net_up_all_max: None,
            net_down_all_max: None,
        }
    }

    pub fn cpu_peak(&self) -> Option<f64> {
        self.cpu_max.or(self.cpu).map(f64::from)
    }

    pub fn user_avg(&self) -> Option<f64> {
        self.user.map(f64::from)
    }

    pub fn kernel_avg(&self) -> Option<f64> {
        self.kernel.map(f64::from)
    }

    pub fn mem_pct_avg(&self) -> Option<f64> {
        self.mem_pct.map(f64::from)
    }

    pub fn mem_pct_peak(&self) -> Option<f64> {
        self.mem_pct_max.or(self.mem_pct).map(f64::from)
    }

    /// Returns `(avg_load, peak_load, temp_c)` for the requested adapter LUID (or legacy single GPU).
    pub fn gpu_readings(&self, luid: Option<&str>) -> (Option<f64>, Option<f64>, Option<f64>) {
        match luid {
            Some(id) => self.gpus.iter().find(|g| g.luid == id).map_or(
                (None, None, None),
                |g| {
                    (
                        g.load.map(f64::from),
                        g.load_max.or(g.load).map(f64::from),
                        g.temp.map(f64::from),
                    )
                },
            ),
            None if self.gpus.is_empty() => (
                self.gpu.map(f64::from),
                self.gpu_max.or(self.gpu).map(f64::from),
                self.gpu_temp.map(f64::from),
            ),
            None => (None, None, None),
        }
    }

    /// Returns `(read_avg, write_avg, read_peak, write_peak)`.
    pub fn disk_rates(&self, disk_id: Option<&str>) -> (Option<f64>, Option<f64>, Option<f64>, Option<f64>) {
        match disk_id {
            None => (
                self.disk_read,
                self.disk_write,
                self.disk_read_max.or(self.disk_read),
                self.disk_write_max.or(self.disk_write),
            ),
            Some(id) => self.disks.iter().find(|d| d.id == id).map_or(
                (None, None, None, None),
                |d| {
                    (
                        d.read,
                        d.write,
                        d.read_max.or(d.read),
                        d.write_max.or(d.write),
                    )
                },
            ),
        }
    }

    pub fn net_up(&self, include_virtual: bool) -> (f64, f64) {
        if include_virtual {
            (self.net_up_all, self.net_up_all_max.unwrap_or(self.net_up_all))
        } else {
            (self.net_up_hw, self.net_up_hw_max.unwrap_or(self.net_up_hw))
        }
    }

    pub fn net_down(&self, include_virtual: bool) -> (f64, f64) {
        if include_virtual {
            (self.net_down_all, self.net_down_all_max.unwrap_or(self.net_down_all))
        } else {
            (self.net_down_hw, self.net_down_hw_max.unwrap_or(self.net_down_hw))
        }
    }
}

#[derive(Debug, Clone, Default)]
struct StatAcc {
    sum: f64,
    max: f64,
    count: u32,
}

impl StatAcc {
    fn push(&mut self, val: f64) {
        if !val.is_finite() {
            return;
        }
        if self.count == 0 {
            self.max = val;
        } else {
            self.max = self.max.max(val);
        }
        self.sum += val;
        self.count += 1;
    }

    fn avg(&self) -> Option<f64> {
        (self.count > 0).then(|| self.sum / self.count as f64)
    }

    fn max_val(&self) -> Option<f64> {
        (self.count > 0).then_some(self.max)
    }
}

#[derive(Debug, Clone, Default)]
struct GpuAcc {
    load: StatAcc,
    temp: StatAcc,
}

#[derive(Debug, Clone, Default)]
struct DiskAcc {
    read: StatAcc,
    write: StatAcc,
}

#[derive(Debug, Clone)]
struct BucketAcc {
    bucket_id: i64,
    last_ts: i64,
    cpu: StatAcc,
    user: StatAcc,
    kernel: StatAcc,
    mem_pct: StatAcc,
    mem_bytes: StatAcc,
    gpu: StatAcc,
    gpu_temp: StatAcc,
    gpus: BTreeMap<String, GpuAcc>,
    disk_read: StatAcc,
    disk_write: StatAcc,
    disks: BTreeMap<String, DiskAcc>,
    net_up_hw: StatAcc,
    net_down_hw: StatAcc,
    net_up_all: StatAcc,
    net_down_all: StatAcc,
}

impl BucketAcc {
    fn new(bucket_id: i64, ts_ms: i64) -> Self {
        Self {
            bucket_id,
            last_ts: ts_ms,
            cpu: Default::default(),
            user: Default::default(),
            kernel: Default::default(),
            mem_pct: Default::default(),
            mem_bytes: Default::default(),
            gpu: Default::default(),
            gpu_temp: Default::default(),
            gpus: BTreeMap::new(),
            disk_read: Default::default(),
            disk_write: Default::default(),
            disks: BTreeMap::new(),
            net_up_hw: Default::default(),
            net_down_hw: Default::default(),
            net_up_all: Default::default(),
            net_down_all: Default::default(),
        }
    }

    fn push(&mut self, pt: &HistoryPoint) {
        self.last_ts = self.last_ts.max(pt.ts);
        if let Some(v) = pt.cpu { self.cpu.push(v as f64); }
        if let Some(v) = pt.user { self.user.push(v as f64); }
        if let Some(v) = pt.kernel { self.kernel.push(v as f64); }
        if let Some(v) = pt.mem_pct { self.mem_pct.push(v as f64); }
        if let Some(v) = pt.mem_bytes { self.mem_bytes.push(v); }
        if let Some(v) = pt.gpu { self.gpu.push(v as f64); }
        if let Some(v) = pt.gpu_temp { self.gpu_temp.push(v as f64); }
        for g in &pt.gpus {
            let acc = self.gpus.entry(g.luid.clone()).or_default();
            if let Some(v) = g.load { acc.load.push(v as f64); }
            if let Some(v) = g.temp { acc.temp.push(v as f64); }
        }
        if let Some(v) = pt.disk_read { self.disk_read.push(v); }
        if let Some(v) = pt.disk_write { self.disk_write.push(v); }
        for d in &pt.disks {
            let acc = self.disks.entry(d.id.clone()).or_default();
            if let Some(v) = d.read { acc.read.push(v); }
            if let Some(v) = d.write { acc.write.push(v); }
        }
        self.net_up_hw.push(pt.net_up_hw);
        self.net_down_hw.push(pt.net_down_hw);
        self.net_up_all.push(pt.net_up_all);
        self.net_down_all.push(pt.net_down_all);
    }

    fn to_point(&self) -> HistoryPoint {
        let round1 = |v: f64| ((v * 10.0).round() / 10.0) as f32;
        let round_bytes = |v: f64| v.round();

        let gpus = self
            .gpus
            .iter()
            .map(|(luid, acc)| GpuPoint {
                luid: luid.clone(),
                load: acc.load.avg().map(round1),
                load_max: acc.load.max_val().map(round1),
                temp: acc.temp.avg().map(round1),
            })
            .collect();

        let disks = self
            .disks
            .iter()
            .map(|(id, acc)| DiskPoint {
                id: id.clone(),
                read: acc.read.avg().map(round_bytes),
                write: acc.write.avg().map(round_bytes),
                read_max: acc.read.max_val().map(round_bytes),
                write_max: acc.write.max_val().map(round_bytes),
            })
            .collect();

        HistoryPoint {
            ts: self.last_ts,
            cpu: self.cpu.avg().map(round1),
            cpu_max: self.cpu.max_val().map(round1),
            user: self.user.avg().map(round1),
            kernel: self.kernel.avg().map(round1),
            mem_pct: self.mem_pct.avg().map(round1),
            mem_pct_max: self.mem_pct.max_val().map(round1),
            mem_bytes: self.mem_bytes.avg().map(round_bytes),
            gpu: self.gpu.avg().map(round1),
            gpu_max: self.gpu.max_val().map(round1),
            gpu_temp: self.gpu_temp.avg().map(round1),
            gpus,
            disk_read: self.disk_read.avg().map(round_bytes),
            disk_write: self.disk_write.avg().map(round_bytes),
            disk_read_max: self.disk_read.max_val().map(round_bytes),
            disk_write_max: self.disk_write.max_val().map(round_bytes),
            disks,
            net_up_hw: self.net_up_hw.avg().map_or(0.0, round_bytes),
            net_down_hw: self.net_down_hw.avg().map_or(0.0, round_bytes),
            net_up_hw_max: self.net_up_hw.max_val().map(round_bytes),
            net_down_hw_max: self.net_down_hw.max_val().map(round_bytes),
            net_up_all: self.net_up_all.avg().map_or(0.0, round_bytes),
            net_down_all: self.net_down_all.avg().map_or(0.0, round_bytes),
            net_up_all_max: self.net_up_all.max_val().map(round_bytes),
            net_down_all_max: self.net_down_all.max_val().map(round_bytes),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedHistory {
    version: u32,
    #[serde(default)]
    raw: Vec<HistoryPoint>,
    #[serde(default)]
    medium: Vec<HistoryPoint>,
}

pub struct SeriesQuery {
    pub points: Vec<HistoryPoint>,
    pub gap_ms: i64,
    pub now_ms: i64,
    pub target_window_secs: u64,
    pub effective_window_secs: u64,
    pub is_aggregated: bool,
    pub is_partial: bool,
}

pub struct HistoryStore {
    raw: VecDeque<HistoryPoint>,
    medium: VecDeque<HistoryPoint>,
    open_medium: Option<BucketAcc>,
    dirty: bool,
    last_saved: Option<Instant>,
    saving: Arc<AtomicBool>,
}

impl Default for HistoryStore {
    fn default() -> Self {
        Self::new()
    }
}

impl HistoryStore {
    pub fn new() -> Self {
        Self {
            raw: VecDeque::with_capacity(320),
            medium: VecDeque::with_capacity(400),
            open_medium: None,
            dirty: false,
            last_saved: None,
            saving: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn push_snapshot(&mut self, snap: &Snapshot, ts_ms: i64) {
        let pt = HistoryPoint::from_snapshot(snap, ts_ms);
        self.push_point(pt);
    }

    pub fn push_point(&mut self, pt: HistoryPoint) {
        let ts = pt.ts;
        // Guard against backward wall-clock jumps: keep monotonic order in raw tier.
        if self.raw.back().is_some_and(|back| ts < back.ts) {
            return;
        }
        self.raw.push_back(pt.clone());
        while self.raw.len() > RAW_MAX_POINTS {
            self.raw.pop_front();
        }
        prune_tier(&mut self.raw, ts, RAW_RETENTION_MS);

        push_into_tier(
            &mut self.medium,
            &mut self.open_medium,
            &pt,
            MEDIUM_STEP_MS,
            MEDIUM_RETENTION_MS,
        );
        self.dirty = true;
    }

    /// Queries the best tier for `window_secs` ending at `now_ms`.
    /// When recorded history is shorter than `window_secs`, adapts `effective_window_secs`
    /// and automatically picks the highest-resolution tier that covers the actual data span.
    pub fn query(&self, window_secs: u64, now_ms: i64, sample_interval_secs: u64) -> SeriesQuery {
        let target_secs = window_secs.max(1);
        let target_ms = (target_secs as i64) * 1000;
        let start_ms = now_ms - target_ms;
        let max_ts = now_ms + 5_000;

        let earliest_in_window = |mut iter: std::collections::vec_deque::Iter<'_, HistoryPoint>| {
            iter.find(|p| p.ts >= start_ms && p.ts <= max_ts).map(|p| p.ts)
        };
        let open_med_ts = self
            .open_medium
            .as_ref()
            .map(|b| b.last_ts)
            .filter(|&ts| ts >= start_ms && ts <= max_ts);

        let earliest_any = [
            earliest_in_window(self.medium.iter()),
            earliest_in_window(self.raw.iter()),
            open_med_ts,
        ]
        .into_iter()
        .flatten()
        .min();

        let (effective_secs, is_partial) = match earliest_any {
            Some(first_ts) => {
                let actual_ms = (now_ms - first_ts).max(0);
                // If >= 92% of the target window is already covered, lock to the target window.
                if actual_ms * 100 >= target_ms * 92 {
                    (target_secs, false)
                } else {
                    let floor_ms = 30_000i64.min(target_ms);
                    // Add ~4% left breathing room so the earliest point isn't glued to the border.
                    let padded_ms = ((actual_ms as f64) * 1.04).round() as i64;
                    let eff_ms = padded_ms.clamp(floor_ms, target_ms);
                    let eff_secs = ((eff_ms + 999) / 1000).max(1) as u64;
                    (eff_secs, eff_secs < target_secs)
                }
            }
            None => (target_secs, false),
        };

        let eff_start_ms = now_ms - (effective_secs as i64) * 1000;
        let raw_covers = self.raw.front().is_some_and(|p| {
            earliest_any.is_none_or(|e| p.ts <= e + 15_000)
        });

        let (points, gap_ms, is_aggregated) = if effective_secs <= 300 && !self.raw.is_empty() && raw_covers {
            let pts: Vec<HistoryPoint> = self
                .raw
                .iter()
                .filter(|p| p.ts >= eff_start_ms && p.ts <= max_ts)
                .cloned()
                .collect();
            let gap = ((sample_interval_secs.max(1) * 3).max(15) as i64) * 1000;
            (pts, gap, false)
        } else {
            let mut pts: Vec<HistoryPoint> = self
                .medium
                .iter()
                .filter(|p| p.ts >= eff_start_ms && p.ts <= max_ts)
                .cloned()
                .collect();
            if let Some(open) = &self.open_medium {
                let p = open.to_point();
                if p.ts >= eff_start_ms && p.ts <= max_ts && pts.last().is_none_or(|last| p.ts > last.ts) {
                    pts.push(p);
                }
            }
            (pts, MEDIUM_STEP_MS * 3, true)
        };

        SeriesQuery {
            points,
            gap_ms,
            now_ms,
            target_window_secs: target_secs,
            effective_window_secs: effective_secs,
            is_aggregated,
            is_partial,
        }
    }

    /// Returns the age of the oldest non-expired history point (in milliseconds), capped at 1h.
    pub fn recorded_span_ms(&self, now_ms: i64) -> Option<i64> {
        let candidates = [
            self.medium.front().map(|p| p.ts),
            self.raw.front().map(|p| p.ts),
            self.open_medium.as_ref().map(|b| b.last_ts),
        ];
        let earliest = candidates
            .into_iter()
            .flatten()
            .filter(|&ts| ts <= now_ms && now_ms - ts <= MEDIUM_RETENTION_MS)
            .min()?;
        Some((now_ms - earliest).clamp(0, 3_600_000))
    }

    pub fn load_from(&mut self, dir: &Path, now_ms: i64) {
        let path = dir.join(HISTORY_FILE);
        let Ok(bytes) = fs::read(&path) else {
            return;
        };
        let Ok(data) = serde_json::from_slice::<PersistedHistory>(&bytes) else {
            return;
        };
        if data.version != HISTORY_VERSION {
            return;
        }
        self.raw = clean_loaded_tier(data.raw, now_ms, RAW_RETENTION_MS, RAW_MAX_POINTS);
        self.medium = clean_loaded_tier(data.medium, now_ms, MEDIUM_RETENTION_MS, MEDIUM_MAX_POINTS);
        self.open_medium = None;
        self.dirty = false;
    }

    fn snapshot_persisted(&self) -> PersistedHistory {
        let mut medium: Vec<HistoryPoint> = self.medium.iter().cloned().collect();
        if let Some(open) = &self.open_medium {
            let p = open.to_point();
            if medium.last().is_none_or(|last| p.ts > last.ts) {
                medium.push(p);
            }
        }
        PersistedHistory {
            version: HISTORY_VERSION,
            raw: self.raw.iter().cloned().collect(),
            medium,
        }
    }

    /// Synchronous atomic save (used on graceful shutdown / Windows session end).
    pub fn save_to(&mut self, dir: &Path) -> io::Result<()> {
        if !self.dirty && self.raw.is_empty() && self.medium.is_empty() {
            return Ok(());
        }
        let payload = self.snapshot_persisted();
        write_persisted(dir, &payload)?;
        self.dirty = false;
        self.last_saved = Some(Instant::now());
        Ok(())
    }

    /// Non-blocking periodic save on a background thread when dirty and due.
    pub fn save_if_due_async(&mut self, dir: PathBuf) {
        if !self.dirty {
            return;
        }
        let due = self
            .last_saved
            .is_none_or(|at| at.elapsed() >= AUTO_SAVE_INTERVAL);
        if !due {
            return;
        }
        if self.saving.swap(true, Ordering::AcqRel) {
            return;
        }
        let payload = self.snapshot_persisted();
        self.dirty = false;
        self.last_saved = Some(Instant::now());
        let flag = Arc::clone(&self.saving);
        std::thread::spawn(move || {
            let _ = write_persisted(&dir, &payload);
            flag.store(false, Ordering::Release);
        });
    }
}

fn push_into_tier(
    tier: &mut VecDeque<HistoryPoint>,
    open: &mut Option<BucketAcc>,
    pt: &HistoryPoint,
    step_ms: i64,
    retention_ms: i64,
) {
    let bucket_id = pt.ts.div_euclid(step_ms);
    match open {
        Some(acc) if acc.bucket_id == bucket_id => {
            acc.push(pt);
        }
        Some(acc) if bucket_id > acc.bucket_id => {
            let finalized = acc.to_point();
            if tier.back().is_none_or(|last| finalized.ts > last.ts) {
                tier.push_back(finalized);
            }
            let mut next = BucketAcc::new(bucket_id, pt.ts);
            next.push(pt);
            *open = Some(next);
        }
        Some(_) => {
            // Backward jump: ignore older bucket.
            return;
        }
        None => {
            let mut next = BucketAcc::new(bucket_id, pt.ts);
            next.push(pt);
            *open = Some(next);
        }
    }
    prune_tier(tier, pt.ts, retention_ms);
}

fn prune_tier(tier: &mut VecDeque<HistoryPoint>, now_ms: i64, retention_ms: i64) {
    let cutoff = now_ms - retention_ms;
    while let Some(front) = tier.front() {
        if front.ts < cutoff {
            tier.pop_front();
        } else {
            break;
        }
    }
}

fn clean_loaded_tier(
    mut items: Vec<HistoryPoint>,
    now_ms: i64,
    retention_ms: i64,
    max_len: usize,
) -> VecDeque<HistoryPoint> {
    let cutoff = now_ms - retention_ms;
    let max_ts = now_ms + 60_000;
    items.retain(|p| p.ts >= cutoff && p.ts <= max_ts);
    items.sort_by_key(|p| p.ts);
    items.dedup_by_key(|p| p.ts);
    if items.len() > max_len {
        let drop_n = items.len() - max_len;
        items.drain(..drop_n);
    }
    items.into()
}

fn write_persisted(dir: &Path, payload: &PersistedHistory) -> io::Result<()> {
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let json = serde_json::to_vec(payload)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::create_dir_all(dir)?;
    let dest = dir.join(HISTORY_FILE);
    let (tmp, mut file) = loop {
        let n = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!("history.{}.{n}.tmp", std::process::id()));
        match fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let written = file.write_all(&json).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| fs::rename(&tmp, &dest));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_point(ts: i64, cpu: f32, net_down: f64) -> HistoryPoint {
        HistoryPoint {
            ts,
            cpu: Some(cpu),
            cpu_max: None,
            user: Some(cpu * 0.7),
            kernel: Some(cpu * 0.3),
            mem_pct: Some(50.0),
            mem_pct_max: None,
            mem_bytes: Some(8_000_000_000.0),
            gpu: Some(20.0),
            gpu_max: None,
            gpu_temp: Some(55.0),
            gpus: Vec::new(),
            disk_read: Some(1024.0),
            disk_write: Some(512.0),
            disk_read_max: None,
            disk_write_max: None,
            disks: Vec::new(),
            net_up_hw: 100.0,
            net_down_hw: net_down,
            net_up_hw_max: None,
            net_down_hw_max: None,
            net_up_all: 100.0,
            net_down_all: net_down,
            net_up_all_max: None,
            net_down_all_max: None,
        }
    }

    #[test]
    fn downsampling_preserves_peaks_and_spans_one_hour() {
        let mut store = HistoryStore::new();
        let base: i64 = 1_750_000_000_000;
        // Feed 70 minutes of samples every 5 seconds, with a sharp 98% CPU spike inside one 10s bucket.
        for step in 0..(70 * 12) {
            let ts = base + step * 5_000;
            let cpu = if step == 65 * 12 + 3 { 98.0 } else { 20.0 };
            store.push_point(sample_point(ts, cpu, 4096.0));
        }
        let now = base + (70 * 12 - 1) * 5_000;

        // 1h query uses Tier 2 (10s buckets) and retains the 98% peak in `cpu_max`.
        let q1h = store.query(3600, now, 2);
        assert!(q1h.points.len() >= 350 && q1h.points.len() <= 365);
        assert!(q1h.is_aggregated);
        let peak = q1h.points.iter().filter_map(|p| p.cpu_peak()).fold(0.0f64, f64::max);
        assert!((peak - 98.0).abs() < 0.2, "peak should preserve 98%, got {peak}");

        // Recorded span caps at 1h.
        assert_eq!(store.recorded_span_ms(now), Some(3_600_000));
    }

    #[test]
    fn persistence_roundtrips_and_prunes_expired_points() {
        let dir = std::env::temp_dir().join(format!("statbar_hist_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let now = 1_750_086_400_000i64;
        let mut store = HistoryStore::new();
        // Old point (2h ago -> pruned on retention)
        store.push_point(sample_point(now - 2 * 3600 * 1000, 10.0, 100.0));
        // Valid 25m ago point
        store.push_point(sample_point(now - 25 * 60 * 1000, 42.0, 2000.0));
        // Valid 20s ago point
        store.push_point(sample_point(now - 20_000, 77.0, 9000.0));
        store.save_to(&dir).unwrap();

        let mut loaded = HistoryStore::new();
        loaded.load_from(&dir, now);

        let q30s = loaded.query(30, now, 2);
        assert_eq!(q30s.points.len(), 1);
        assert_eq!(q30s.points[0].cpu, Some(77.0));

        let q30m = loaded.query(1800, now, 2);
        assert_eq!(q30m.points.len(), 2);
        assert_eq!(q30m.points[0].cpu, Some(42.0));
        assert_eq!(q30m.points[1].cpu, Some(77.0));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn partial_1h_window_adapts_span_and_uses_higher_resolution_tier() {
        let mut store = HistoryStore::new();
        let base = 1_750_000_000_000i64;
        // 3 minutes of 2-second samples (90 points)
        for i in 0..90 {
            store.push_point(sample_point(base + i * 2_000, 15.0 + (i % 10) as f32, 1024.0));
        }
        let now = base + 89 * 2_000;
        let q1h = store.query(3600, now, 2);
        assert!(q1h.is_partial);
        assert!(!q1h.is_aggregated, "3m of data in 1h view should stay on raw tier");
        assert!(q1h.effective_window_secs <= 200);
        assert_eq!(q1h.points.len(), 90);
    }
}
