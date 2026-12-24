use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use super::topology::{self, DiskNotification, Targets};
use super::worker::{Probes, Worker};
use super::{
    probe_volume, DiskPdh, DiskPerf, PhysicalDiskInfo, Snapshot, VolumeInfo, VolumeTarget,
};

const SCAN_INTERVAL: Duration = Duration::from_secs(1);
const PROBE_INTERVAL: Duration = Duration::from_secs(10);
const VOLUME_MAX_AGE: Duration = Duration::from_secs(30);
// At most 26 drive letters plus four lanes for obsolete blocked probes after remounts.
const VOLUME_LANES: usize = 30;
const DEVICE_LANES: usize = 4;
pub(crate) const PERF_MAX_AGE: Duration = Duration::from_secs(12);
const RESUME_GAP: Duration = Duration::from_secs(15);

type Topology = (u64, u64);
type Generation = (u64, Topology);
type Scan = Worker<Generation, (Instant, bool, Targets)>;
type DiskJob = (u64, String);
type VolumeJob = (Generation, VolumeTarget);

#[derive(Default)]
pub(in crate::monitor) struct DiskSampler {
    notifications: [Option<DiskNotification>; 2],
    registered: bool,
    changes: Topology,
    revision: u64,
    session: u64,
    last_update: Option<Instant>,
    scan: Option<Scan>,
    scanned: Option<Instant>,
    targets: Targets,
    device_workers: Option<Probes<DiskJob, PhysicalDiskInfo>>,
    devices: BTreeMap<String, PhysicalDiskInfo>,
    device_attempts: BTreeMap<String, Instant>,
    volume_workers: Option<Probes<VolumeJob, VolumeInfo>>,
    volumes: BTreeMap<char, VolumeInfo>,
    volume_attempts: BTreeMap<char, Instant>,
    perf_worker: Option<Worker<u64, (Instant, DiskPerf)>>,
    perf: Option<(Instant, DiskPerf)>,
}

impl DiskSampler {
    fn reset_perf(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.perf = None;
    }

    pub(in crate::monitor) fn pause(&mut self) {
        if self.last_update.take().is_some() {
            self.session = self.session.wrapping_add(1);
            self.reset_perf();
            self.volumes.clear();
            self.targets.volumes.clear();
            self.volume_attempts.clear();
            self.scanned = None;
        }
    }

    fn begin(&mut self, now: Instant) {
        if self
            .last_update
            .is_some_and(|prev| now.duration_since(prev) > RESUME_GAP)
        {
            self.pause();
        }
        self.last_update = Some(now);
        if !self.registered {
            self.notifications = [
                DiskNotification::register_disks(),
                DiskNotification::register_volumes(),
            ];
            self.registered = true;
        }
    }

    fn update_topology(&mut self, changes: Topology) {
        if changes != self.changes {
            self.reset_perf();
            self.scanned = None;
            self.targets.volumes.clear();
            self.volumes.clear();
            self.volume_attempts.clear();
        }
        if changes.0 != self.changes.0 {
            self.targets.disks.clear();
            self.devices.clear();
            self.device_attempts.clear();
        }
        self.changes = changes;
    }

    pub(in crate::monitor) fn update(&mut self, snap: &mut Snapshot) {
        let now = Instant::now();
        self.begin(now);
        self.update_topology(topology::changes());
        self.scan_targets(now);
        self.update_devices(now);
        self.update_volumes(now);
        self.update_perf(now);
        self.publish(snap, now);
    }

    fn scan_targets(&mut self, now: Instant) {
        if self.scan.is_none() {
            self.scan = Worker::spawn("disk-topology", topology::enumerate);
        }
        if let Some(scan) = &mut self.scan {
            let mut found = None;
            let connected = scan.poll(|session, targets| {
                if *session == (self.session, self.changes) {
                    found = Some(targets);
                }
            });
            if !connected {
                self.scan = None;
            }
            if let Some((at, disks_ok, targets)) = found {
                self.scanned = Some(at);
                if disks_ok && targets.disks != self.targets.disks {
                    self.reset_perf();
                    self.devices.retain(|path, _| targets.disks.contains(path));
                    self.device_attempts
                        .retain(|path, _| targets.disks.contains(path));
                    self.targets.disks = targets.disks;
                }
                let keep = |letter| {
                    self.targets
                        .volumes
                        .iter()
                        .find(|v| v.letter == letter)
                        .is_some_and(|old| targets.volumes.contains(old))
                };
                self.volumes.retain(|&letter, _| keep(letter));
                self.volume_attempts.retain(|&letter, _| keep(letter));
                self.targets.volumes = targets.volumes;
            }
            if let Some(scan) = &mut self.scan {
                if self
                    .scanned
                    .is_none_or(|at| now.saturating_duration_since(at) >= SCAN_INTERVAL)
                {
                    scan.submit((self.session, self.changes));
                }
            }
        }
    }

    fn update_devices(&mut self, now: Instant) {
        let pool = self.device_workers.get_or_insert_with(|| {
            Probes::new("disk-device", DEVICE_LANES, |(session, path), publish| {
                topology::probe_device(path, *session, publish);
            })
        });
        let mut changed = false;
        pool.poll(|(session, path), disk| {
            if *session == self.changes.0 && self.targets.disks.contains(path) {
                changed |= self
                    .devices
                    .get(path)
                    .is_none_or(|old| old.id != disk.id || old.number != disk.number);
                // The early identity result must not erase an already known model of this same device.
                if let Some(old) = self.devices.get(path).filter(|old| old.id == disk.id) {
                    if disk.model.is_none() && disk.kind == Default::default() {
                        let mut disk = disk;
                        disk.model.clone_from(&old.model);
                        disk.kind = old.kind;
                        self.devices.insert(path.clone(), disk);
                        return;
                    }
                }
                self.devices.insert(path.clone(), disk);
            }
        });
        let mut jobs: Vec<_> = self
            .targets
            .disks
            .iter()
            .filter(|path| {
                !pool.lanes.iter().any(|w| {
                    w.active.as_ref().is_some_and(|(change, active)| {
                        *change == self.changes.0 && active == *path
                    })
                })
            })
            .filter(|path| {
                self.device_attempts
                    .get(*path)
                    .is_none_or(|at| now.duration_since(*at) >= PROBE_INTERVAL)
            })
            .collect();
        jobs.sort_by_key(|path| self.device_attempts.get(*path));
        for (_, path) in pool.submit(jobs.into_iter().map(|path| (self.changes.0, path.clone()))) {
            self.device_attempts.insert(path, now);
        }
        if changed {
            self.reset_perf();
        }
    }

    fn update_volumes(&mut self, now: Instant) {
        let generation = (self.session, self.changes);
        let pool = self.volume_workers.get_or_insert_with(|| {
            Probes::new(
                "disk-volume",
                VOLUME_LANES,
                |((_, changes), target), publish| {
                    probe_volume(target, *changes, publish);
                },
            )
        });
        pool.poll(|(generation_at_start, target), volume| {
            if *generation_at_start == generation
                && self.targets.volumes.contains(target)
                && fresh(now, volume.sampled_at, VOLUME_MAX_AGE)
            {
                self.volumes.insert(target.letter, volume);
            }
        });
        let mut jobs: Vec<_> = self
            .targets
            .volumes
            .iter()
            .filter(|target| {
                let active = pool
                    .lanes
                    .iter()
                    .filter_map(|w| w.active.as_ref())
                    .filter(|(_, active)| active.letter == target.letter);
                // Allow a replacement past one stuck predecessor without exhausting lanes on a flapping mount.
                active.clone().take(2).count() < 2
                    && !active
                        .clone()
                        .any(|(started, active)| *started == generation && active == *target)
            })
            .filter(|target| {
                self.volume_attempts
                    .get(&target.letter)
                    .is_none_or(|at| now.duration_since(*at) >= PROBE_INTERVAL)
            })
            .collect();
        jobs.sort_by_key(|target| (self.volume_attempts.get(&target.letter), !target.is_system));
        for (_, target) in pool.submit(jobs.into_iter().map(|target| (generation, target.clone())))
        {
            self.volume_attempts.insert(target.letter, now);
        }
    }

    fn update_perf(&mut self, now: Instant) {
        if self.perf_worker.is_none() {
            let mut last = None;
            let mut counters = None;
            self.perf_worker = Worker::spawn("disk-pdh", move |revision: &u64, publish| {
                let now = Instant::now();
                if last.is_none_or(|(prev, at)| {
                    prev != *revision || now.duration_since(at) > PERF_MAX_AGE
                }) {
                    counters = DiskPdh::open();
                }
                if let Some(sample) = counters.as_mut().and_then(DiskPdh::sample) {
                    last = Some((*revision, sample.0));
                    publish(sample);
                } else {
                    last = None;
                }
            });
        }
        if let Some(worker) = &mut self.perf_worker {
            let revision = self.revision;
            if worker.poll(|request, sample| {
                if *request == revision && fresh(now, sample.0, PERF_MAX_AGE) {
                    self.perf = Some(sample);
                }
            }) {
                worker.submit(revision);
            } else {
                self.perf_worker = None;
                self.perf = None;
            }
        }
    }

    fn publish(&self, snap: &mut Snapshot, now: Instant) {
        if topology::changes() != self.changes {
            return;
        }
        snap.volumes_at = self.scanned;
        snap.volumes.extend(
            self.volumes
                .values()
                .filter(|v| fresh(now, v.sampled_at, VOLUME_MAX_AGE))
                .cloned(),
        );
        let mut devices = BTreeMap::new();
        for disk in self.devices.values() {
            // A number must resolve to exactly one current interface before PDH can be attributed.
            devices
                .entry(disk.number)
                .and_modify(|d| *d = None)
                .or_insert(Some(disk));
        }
        let perf = self
            .perf
            .as_ref()
            .filter(|(at, _)| fresh(now, *at, PERF_MAX_AGE));
        if let Some((at, perf)) = perf {
            if perf.read_bps.is_some() || perf.write_bps.is_some() {
                snap.disk_sample_at = Some(*at);
                snap.disk_read_bps = perf.read_bps;
                snap.disk_write_bps = perf.write_bps;
            }
        }
        snap.disks
            .extend(devices.into_values().flatten().map(|device| {
                let Some((_, perf)) = perf else {
                    return device.clone();
                };
                let Some(sample) = perf.disks.iter().find(|d| d.number == device.number) else {
                    return device.clone();
                };
                PhysicalDiskInfo {
                    id: device.id.clone(),
                    model: device.model.clone(),
                    kind: device.kind,
                    ..sample.clone()
                }
            }));
        if topology::changes() != self.changes {
            // A notification can arrive while assembling the snapshot, not only while probing.
            snap.volumes.clear();
            snap.volumes_at = None;
            snap.disks.clear();
            snap.disk_read_bps = None;
            snap.disk_write_bps = None;
            snap.disk_sample_at = None;
        }
    }
}

fn fresh(now: Instant, at: Instant, max_age: Duration) -> bool {
    now.saturating_duration_since(at) <= max_age
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    #[test]
    fn replacement_at_same_number_clears_pending_identity_model_and_rates() {
        let now = Instant::now();
        let mut sampler = DiskSampler::default();
        sampler.devices.insert(
            "old-path".into(),
            PhysicalDiskInfo {
                number: 3,
                id: "old-device".into(),
                model: Some("old-model".into()),
                ..Default::default()
            },
        );
        sampler.perf = Some((
            now,
            DiskPerf {
                read_bps: Some(9.0),
                ..Default::default()
            },
        ));
        sampler.volumes.insert('D', fake_volume("old-volume"));
        let old_revision = sampler.revision;
        sampler.update_topology((1, 0));
        assert!(sampler.devices.is_empty());
        assert!(sampler.volumes.is_empty());
        assert!(sampler.perf.is_none());
        assert_ne!(sampler.revision, old_revision);
    }

    #[test]
    fn pause_is_idempotent_and_long_gap_invalidates_pending_results() {
        let now = Instant::now();
        let mut sampler = DiskSampler {
            last_update: Some(now),
            registered: true,
            ..Default::default()
        };
        sampler.perf = Some((now, DiskPerf::default()));
        sampler.begin(now + RESUME_GAP + Duration::from_secs(1));
        assert!(sampler.perf.is_none());
        assert_eq!((sampler.session, sampler.revision), (1, 1));
        sampler.pause();
        let paused = (sampler.session, sampler.revision);
        sampler.pause();
        assert_eq!((sampler.session, sampler.revision), paused);
    }

    fn fake_volume(id: &str) -> VolumeInfo {
        VolumeInfo {
            name: "D:".into(),
            volume_id: id.into(),
            sampled_at: Instant::now(),
            used: 10,
            total: 20,
            label: None,
            file_system: None,
            is_system: false,
            disk_numbers: Vec::new(),
        }
    }

    #[test]
    fn new_volume_can_use_free_lane_while_old_probe_of_same_letter_is_stuck() {
        let blocked = Arc::new(Barrier::new(2));
        let gate = Arc::clone(&blocked);
        let mut slow = Worker::spawn("old-D", move |_, publish| {
            gate.wait();
            publish(fake_volume("old-guid"));
        })
        .unwrap();
        let mut workers = Probes::new("new-D", 2, |_, publish| publish(fake_volume("new-guid")));
        let target = VolumeTarget {
            letter: 'D',
            is_system: false,
            dos_target: None,
        };
        slow.submit(((0, (0, 0)), target.clone()));
        workers.lanes.push(slow);
        let mut sampler = DiskSampler {
            volume_workers: Some(workers),
            ..Default::default()
        };
        sampler.update_topology((1, 0));
        sampler.targets.volumes = vec![target];
        let deadline = Instant::now() + Duration::from_secs(2);
        while sampler.volumes.is_empty() && Instant::now() < deadline {
            sampler.update_volumes(Instant::now());
            std::thread::sleep(Duration::from_millis(1));
        }
        let status = sampler.volumes.get(&'D').map(|v| v.volume_id.clone());
        assert_eq!(sampler.volume_workers.as_ref().unwrap().lanes.len(), 2);
        blocked.wait();
        assert_eq!(status.as_deref(), Some("new-guid"));
        let deadline = Instant::now() + Duration::from_secs(2);
        while sampler.volume_workers.as_ref().unwrap().lanes[0]
            .active
            .is_some()
            && Instant::now() < deadline
        {
            sampler.update_volumes(Instant::now());
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(sampler.volumes[&'D'].volume_id, "new-guid");
    }

    #[test]
    fn slow_extent_does_not_delay_its_capacity_or_another_volume() {
        let blocked = Arc::new(Barrier::new(2));
        let gate = Arc::clone(&blocked);
        let mut slow = Worker::spawn("slow-volume", move |_: &(), publish| {
            publish("capacity of slow volume");
            gate.wait();
        })
        .unwrap();
        let mut pool = Probes::new("healthy-volume", 2, |_: &(), publish| {
            publish("capacity of healthy volume");
        });
        slow.submit(());
        pool.lanes.push(slow);
        pool.submit([()]);
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut results = Vec::new();
        while results.len() < 2 && Instant::now() < deadline {
            pool.poll(|_, result| results.push(result));
            std::thread::sleep(Duration::from_millis(1));
        }
        let still_blocked = pool.lanes[0].active.is_some();
        blocked.wait();
        assert!(still_blocked);
        assert!(results.contains(&"capacity of slow volume"));
        assert!(results.contains(&"capacity of healthy volume"));
    }
}
