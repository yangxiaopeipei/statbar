use std::collections::{BTreeMap, BTreeSet};
use std::mem::{offset_of, size_of};
use std::time::{Duration, Instant};

use windows::core::{w, HRESULT, PCSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_MORE_DATA, HANDLE};
use windows::Win32::Storage::FileSystem::{
    BusTypeFileBackedVirtual, BusTypeMmc, BusTypeNvme, BusTypeSCM, BusTypeSd, BusTypeSpaces,
    BusTypeUfs, BusTypeUsb, BusTypeVirtual, CreateFileW, GetDiskFreeSpaceExW, GetDriveTypeW,
    GetLogicalDrives, GetVolumeInformationW, GetVolumeNameForVolumeMountPointW, QueryDosDeviceW,
    DISK_SPACE_INFORMATION, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, OPEN_EXISTING, STORAGE_BUS_TYPE,
};
use windows::Win32::System::Ioctl::{
    PropertyStandardQuery, StorageDeviceProperty, StorageDeviceSeekPenaltyProperty,
    DEVICE_SEEK_PENALTY_DESCRIPTOR, DISK_EXTENT, IOCTL_STORAGE_QUERY_PROPERTY,
    STORAGE_DESCRIPTOR_HEADER, STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_ID,
    STORAGE_PROPERTY_QUERY, VOLUME_DISK_EXTENTS,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryDataWithTime, PdhExpandWildCardPathW,
    PdhGetCounterInfoW, PdhGetFormattedCounterValue, PdhOpenQueryW, PdhRemoveCounter,
    PDH_COUNTER_INFO_W, PDH_FMT, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE, PDH_MORE_DATA,
    PDH_REFRESHCOUNTERS,
};
use windows::Win32::System::SystemInformation::{
    GetSystemTimePreciseAsFileTime, GetSystemWindowsDirectoryW,
};
use windows::Win32::System::IO::DeviceIoControl;

use super::stats::{Snapshot, VolumeInfo};

mod sampler;
mod topology;
mod worker;

pub(super) use sampler::DiskSampler;
pub(crate) use sampler::PERF_MAX_AGE;

const TOPOLOGY_INTERVAL: Duration = Duration::from_secs(15);
const DRIVE_FIXED: u32 = 3;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DiskKind {
    #[default]
    Unknown,
    Nvme,
    Ssd,
    Hdd,
    Usb,
    Flash,
    Virtual,
    StorageSpaces,
    StorageClassMemory,
}

impl DiskKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "未知类型",
            Self::Nvme => "NVMe",
            Self::Ssd => "SSD",
            Self::Hdd => "HDD",
            Self::Usb => "USB",
            Self::Flash => "闪存",
            Self::Virtual => "虚拟磁盘",
            Self::StorageSpaces => "存储空间",
            Self::StorageClassMemory => "SCM",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PhysicalDiskInfo {
    pub number: u32,
    pub id: String,
    pub sample_at: Option<Instant>,
    pub model: Option<String>,
    pub kind: DiskKind,
    pub read_bps: Option<f64>,
    pub write_bps: Option<f64>,
    pub active_percent: Option<f64>,
    pub iops: Option<f64>,
    pub response_ms: Option<f64>,
}

#[derive(Clone, PartialEq, Eq)]
struct VolumeTarget {
    letter: char,
    is_system: bool,
    dos_target: Option<String>,
}

fn volume_targets() -> Vec<VolumeTarget> {
    let mut windows_dir = [0u16; 260];
    let system_len = unsafe { GetSystemWindowsDirectoryW(Some(&mut windows_dir)) } as usize;
    let system_letter = (system_len >= 3
        && system_len < windows_dir.len()
        && windows_dir[1..3] == [b':' as u16, b'\\' as u16])
    .then(|| windows_dir[0]);
    let drives = unsafe { GetLogicalDrives() };
    (b'A'..=b'Z')
        .enumerate()
        .filter(|(idx, _)| drives & (1 << idx) != 0)
        .map(|(_, letter)| VolumeTarget {
            letter: char::from(letter),
            is_system: system_letter
                .is_some_and(|c| c == letter as u16 || c == letter.to_ascii_lowercase() as u16),
            dos_target: dos_target(char::from(letter)),
        })
        .collect()
}

fn dos_target(letter: char) -> Option<String> {
    let name = [letter as u16, b':' as u16, 0];
    let mut target = [0; 512];
    (unsafe { QueryDosDeviceW(PCWSTR(name.as_ptr()), Some(&mut target)) } != 0)
        .then(|| wide_text(&target))
        .flatten()
}

fn volume_guid(path: PCWSTR) -> Option<String> {
    let mut guid = [0; 64];
    unsafe { GetVolumeNameForVolumeMountPointW(path, &mut guid) }.ok()?;
    wide_text(&guid).map(|s| s.to_ascii_lowercase())
}

fn volume_identity(
    guid: Option<String>,
    target: &VolumeTarget,
    serial: Option<u32>,
    total: u64,
    generation: (u64, u64),
) -> String {
    guid.unwrap_or_else(|| {
        let dos = target.dos_target.as_deref().unwrap_or("");
        match serial {
            Some(serial) => format!("serial:{generation:?}:{serial:08x}:{total}:{dos}"),
            None => format!("mount:{generation:?}:{}:{total}:{dos}", target.letter),
        }
    })
}

fn probe_volume(
    target: &VolumeTarget,
    generation: (u64, u64),
    publish: &mut dyn FnMut(VolumeInfo),
) {
    let name = format!("{}:", target.letter);
    let root = [target.letter as u16, b':' as u16, b'\\' as u16, 0];
    let root = PCWSTR(root.as_ptr());
    if dos_target(target.letter) != target.dos_target
        || unsafe { GetDriveTypeW(root) } != DRIVE_FIXED
    {
        return;
    }
    let guid = volume_guid(root);
    let guid_path = guid.as_deref().map(wide);
    // The stable path keeps a changed letter from mixing telemetry and identity mid-query.
    let path = guid_path.as_ref().map_or(root, |p| PCWSTR(p.as_ptr()));
    let sampled_at = Instant::now();
    let Some((total, free)) = volume_capacity(path) else {
        return;
    };
    let mut label = [0; 261];
    let mut fs = [0; 261];
    let mut serial = 0;
    let mut has_info = false;
    if guid.is_none() {
        has_info = unsafe {
            GetVolumeInformationW(
                path,
                Some(&mut label),
                Some(&mut serial),
                None,
                None,
                Some(&mut fs),
            )
        }
        .is_ok();
    }
    if dos_target(target.letter) != target.dos_target || volume_guid(root) != guid {
        return;
    }
    let volume_id = volume_identity(
        guid.clone(),
        target,
        has_info.then_some(serial),
        total,
        generation,
    );
    let mut volume = VolumeInfo {
        name,
        volume_id,
        sampled_at,
        used: total.saturating_sub(free),
        total,
        label: has_info.then(|| wide_text(&label)).flatten(),
        file_system: has_info.then(|| wide_text(&fs)).flatten(),
        is_system: target.is_system,
        disk_numbers: Vec::new(),
    };
    publish(volume.clone());
    if guid.is_some()
        && unsafe { GetVolumeInformationW(path, Some(&mut label), None, None, None, Some(&mut fs)) }
            .is_ok()
    {
        volume.label = wide_text(&label);
        volume.file_system = wide_text(&fs);
        publish(volume.clone());
    }
    let device_path = guid
        .as_deref()
        .and_then(|p| p.strip_suffix('\\'))
        .map(str::to_owned)
        .unwrap_or_else(|| format!(r"\\.\{}", volume.name));
    volume.disk_numbers = DeviceHandle::open(&device_path)
        .map(|handle| read_extent_numbers(handle.0))
        .unwrap_or_default();
    if !volume.disk_numbers.is_empty() {
        publish(volume);
    }
}

fn volume_capacity(path: PCWSTR) -> Option<(u64, u64)> {
    // This function is present from Windows 10 1809. Resolve it dynamically so older
    // installations can still read capacity through GetDiskFreeSpaceExW.
    type GetSpace = unsafe extern "system" fn(PCWSTR, *mut DISK_SPACE_INFORMATION) -> HRESULT;
    let get_space = unsafe {
        GetModuleHandleW(w!("kernel32.dll"))
            .ok()
            .and_then(|module| {
                GetProcAddress(module, PCSTR(c"GetDiskSpaceInformationW".as_ptr().cast()))
                    .map(|f| std::mem::transmute::<_, GetSpace>(f))
            })
    };
    if let Some(get_space) = get_space {
        let mut info = DISK_SPACE_INFORMATION::default();
        if unsafe { get_space(path, &mut info) }.is_ok() {
            let bytes_per_unit =
                u64::from(info.SectorsPerAllocationUnit) * u64::from(info.BytesPerSector);
            let total = info
                .ActualTotalAllocationUnits
                .saturating_mul(bytes_per_unit);
            let free = info
                .ActualAvailableAllocationUnits
                .saturating_mul(bytes_per_unit);
            if total > 0 {
                return Some((total, free.min(total)));
            }
        }
    }
    let mut total = 0;
    let mut available = 0;
    // Both outputs use the same quota domain on older hosts.
    unsafe { GetDiskFreeSpaceExW(path, Some(&mut available), Some(&mut total), None) }.ok()?;
    (total > 0).then_some((total, available.min(total)))
}

fn wide(input: &str) -> Vec<u16> {
    input.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_text(utf16: &[u16]) -> Option<String> {
    let end = utf16.iter().position(|&c| c == 0).unwrap_or(utf16.len());
    let value = String::from_utf16_lossy(&utf16[..end]).trim().to_owned();
    (!value.is_empty()).then_some(value)
}

struct DeviceHandle(HANDLE);

impl DeviceHandle {
    fn open(path: &str) -> Option<Self> {
        let path = wide(path);
        // Access 0 is sufficient for metadata IOCTLs and does not request elevated raw disk I/O.
        unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        }
        .ok()
        .map(Self)
    }
}

impl Drop for DeviceHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn read_extent_numbers(handle: HANDLE) -> Vec<u32> {
    let extent_offset = offset_of!(VOLUME_DISK_EXTENTS, Extents);
    let extent_size = size_of::<DISK_EXTENT>();
    let mut output = vec![0; extent_offset + extent_size];
    for _ in 0..3 {
        let mut written = 0;
        let result = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
                None,
                0,
                Some(output.as_mut_ptr().cast()),
                output.len() as u32,
                Some(&mut written),
                None,
            )
        };
        match result {
            Ok(()) => {
                return extent_numbers(&output[..(written as usize).min(output.len())])
                    .unwrap_or_default()
            }
            Err(error) if error.code() == ERROR_MORE_DATA.to_hresult() => {
                let Some(count) = read_u32(&output, 0)
                    .map(|n| n as usize)
                    .filter(|&n| n <= 4096)
                else {
                    break;
                };
                let needed = extent_offset + extent_size * count;
                if needed <= output.len() {
                    break;
                }
                output.resize(needed, 0);
            }
            _ => break,
        }
    }
    Vec::new()
}

fn extent_numbers(bytes: &[u8]) -> Option<Vec<u32>> {
    let count = read_u32(bytes, 0)? as usize;
    let extents = bytes.get(offset_of!(VOLUME_DISK_EXTENTS, Extents)..)?;
    if count > extents.len() / size_of::<DISK_EXTENT>() {
        return None;
    }
    let numbers: BTreeSet<_> = extents
        .chunks_exact(size_of::<DISK_EXTENT>())
        .take(count)
        .filter_map(|chunk| read_u32(chunk, offset_of!(DISK_EXTENT, DiskNumber)))
        .collect();
    Some(numbers.into_iter().collect())
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?,
    ))
}

struct DeviceInfo {
    model: Option<String>,
    kind: DiskKind,
}

fn read_device(handle: HANDLE) -> Option<DeviceInfo> {
    let mut header = [0; size_of::<STORAGE_DESCRIPTOR_HEADER>()];
    query_property(handle, StorageDeviceProperty, &mut header)?;
    let descriptor_size = read_u32(&header, offset_of!(STORAGE_DESCRIPTOR_HEADER, Size))? as usize;
    if !(offset_of!(STORAGE_DEVICE_DESCRIPTOR, RawDeviceProperties)..=65_536)
        .contains(&descriptor_size)
    {
        return None;
    }
    let mut desc = vec![0; descriptor_size];
    let written = query_property(handle, StorageDeviceProperty, &mut desc)?;
    desc.truncate(written);
    let bus =
        STORAGE_BUS_TYPE(read_u32(&desc, offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType))? as i32);
    let vendor = descriptor_text(&desc, offset_of!(STORAGE_DEVICE_DESCRIPTOR, VendorIdOffset));
    let product = descriptor_text(
        &desc,
        offset_of!(STORAGE_DEVICE_DESCRIPTOR, ProductIdOffset),
    );
    let model = match (vendor, product) {
        (Some(vendor), Some(product))
            if !product.starts_with(&vendor)
                && !vendor.eq_ignore_ascii_case("ATA")
                && !vendor.eq_ignore_ascii_case("NVMe") =>
        {
            Some(format!("{vendor} {product}"))
        }
        (_, product) => product,
    };
    let mut seek = [0; size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>()];
    let incurs_seek = query_property(handle, StorageDeviceSeekPenaltyProperty, &mut seek)
        .and_then(|written| {
            seek[..written].get(offset_of!(
                DEVICE_SEEK_PENALTY_DESCRIPTOR,
                IncursSeekPenalty
            ))
        })
        .map(|&value| value != 0);
    Some(DeviceInfo {
        model,
        kind: disk_kind(bus, incurs_seek),
    })
}

fn query_property(
    handle: HANDLE,
    property: STORAGE_PROPERTY_ID,
    output: &mut [u8],
) -> Option<usize> {
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: property,
        QueryType: PropertyStandardQuery,
        ..Default::default()
    };
    let mut written = 0;
    unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&query as *const STORAGE_PROPERTY_QUERY).cast()),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(output.as_mut_ptr().cast()),
            output.len() as u32,
            Some(&mut written),
            None,
        )
    }
    .ok()?;
    Some((written as usize).min(output.len()))
}

fn descriptor_text(bytes: &[u8], offset_field: usize) -> Option<String> {
    let offset = read_u32(bytes, offset_field)? as usize;
    if offset < offset_of!(STORAGE_DEVICE_DESCRIPTOR, RawDeviceProperties) {
        return None;
    }
    let field = bytes.get(offset..)?;
    let end = field.iter().position(|&b| b == 0)?;
    let text = String::from_utf8_lossy(&field[..end]).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn disk_kind(bus: STORAGE_BUS_TYPE, incurs_seek: Option<bool>) -> DiskKind {
    #[allow(non_upper_case_globals)]
    match bus {
        BusTypeNvme => DiskKind::Nvme,
        BusTypeVirtual | BusTypeFileBackedVirtual => DiskKind::Virtual,
        BusTypeSpaces => DiskKind::StorageSpaces,
        BusTypeSCM => DiskKind::StorageClassMemory,
        BusTypeSd | BusTypeMmc | BusTypeUfs => DiskKind::Flash,
        _ => match incurs_seek {
            Some(true) => DiskKind::Hdd,
            Some(false) => DiskKind::Ssd,
            None if bus == BusTypeUsb => DiskKind::Usb,
            None => DiskKind::Unknown,
        },
    }
}

#[derive(Debug, Default)]
struct DiskPerf {
    read_bps: Option<f64>,
    write_bps: Option<f64>,
    disks: Vec<PhysicalDiskInfo>,
}

// PDH formatting flags present in pdh.h but not generated by windows 0.58.
const PDH_FMT_NOSCALE: u32 = 0x0000_1000;
const PDH_FMT_NOCAP100: u32 = 0x0000_8000;
const READ: &str = "Disk Read Bytes/sec";
const WRITE: &str = "Disk Write Bytes/sec";
const IDLE: &str = "% Idle Time";
const IOPS: &str = "Disk Transfers/sec";
const RESPONSE: &str = "Avg. Disk sec/Transfer";

struct DiskPdh {
    query: isize,
    wildcard_read: isize,
    total_read: isize,
    total_write: isize,
    instances: BTreeMap<u32, PdhDisk>,
    next_scan: Option<Instant>,
    last_collected: Option<Instant>,
}

struct PdhDisk {
    name: String,
    counters: [isize; 5],
}

impl DiskPdh {
    fn open() -> Option<Self> {
        let mut query = 0;
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let wildcard_read = add_pdh_counter(query, w!("\\PhysicalDisk(*)\\Disk Read Bytes/sec"));
        let total_read = add_pdh_counter(query, w!("\\PhysicalDisk(_Total)\\Disk Read Bytes/sec"));
        let total_write =
            add_pdh_counter(query, w!("\\PhysicalDisk(_Total)\\Disk Write Bytes/sec"));
        Some(Self {
            query,
            wildcard_read,
            total_read,
            total_write,
            instances: BTreeMap::new(),
            next_scan: None,
            last_collected: None,
        })
    }

    fn refresh_instances(&mut self) {
        if self.wildcard_read == 0 {
            self.wildcard_read =
                add_pdh_counter(self.query, w!("\\PhysicalDisk(*)\\Disk Read Bytes/sec"));
        }
        if self.total_read == 0 {
            self.total_read = add_pdh_counter(
                self.query,
                w!("\\PhysicalDisk(_Total)\\Disk Read Bytes/sec"),
            );
        }
        if self.total_write == 0 {
            self.total_write = add_pdh_counter(
                self.query,
                w!("\\PhysicalDisk(_Total)\\Disk Write Bytes/sec"),
            );
        }
        let Some(paths) = expand_instances(self.wildcard_read) else {
            return;
        };
        let found = disk_instances(paths.iter().map(String::as_str));
        self.instances.retain(|number, disk| {
            if found.get(number).is_some_and(|name| *name == disk.name) {
                return true;
            }
            for handle in disk.counters.into_iter().filter(|&h| h != 0) {
                let _ = unsafe { PdhRemoveCounter(handle) };
            }
            false
        });
        for (number, name) in found {
            self.instances.entry(number).or_insert_with(|| {
                let counters = [READ, WRITE, IDLE, IOPS, RESPONSE].map(|counter| {
                    let path = wide(&format!("\\PhysicalDisk({name})\\{counter}"));
                    add_pdh_counter(self.query, PCWSTR(path.as_ptr()))
                });
                PdhDisk {
                    name: name.into(),
                    counters,
                }
            });
        }
    }

    fn sample(&mut self) -> Option<(Instant, DiskPerf)> {
        let now = Instant::now();
        if self.next_scan.is_none_or(|next| now >= next) {
            self.refresh_instances();
            self.next_scan = Some(now + TOPOLOGY_INTERVAL);
        }
        let started = Instant::now();
        let mut ticks = 0;
        if unsafe { PdhCollectQueryDataWithTime(self.query, &mut ticks) } != 0 {
            self.last_collected = None;
            return None;
        }
        let finished = Instant::now();
        let wall = super::stats::ft_to_u64(unsafe { GetSystemTimePreciseAsFileTime() });
        let at = pdh_sample_at(started, finished, wall, ticks);
        let prev = self.last_collected.replace(at);
        // Every rate needs two successful, nearby readings; the first only primes the query.
        let has_baseline =
            prev.is_some_and(|prev| at > prev && at.duration_since(prev) <= PERF_MAX_AGE);
        let read = |counter| has_baseline.then(|| get_pdh_value(counter)).flatten();
        let disks = self
            .instances
            .iter()
            .map(|(&number, disk)| {
                let [read_bps, write_bps, idle, iops, transfer_seconds] = disk.counters.map(read);
                PhysicalDiskInfo {
                    number,
                    sample_at: (read_bps.is_some()
                        || write_bps.is_some()
                        || idle.is_some()
                        || iops.is_some()
                        || transfer_seconds.is_some())
                    .then_some(at),
                    read_bps,
                    write_bps,
                    active_percent: idle.map(|idle| 100.0 - idle.clamp(0.0, 100.0)),
                    iops,
                    response_ms: if iops == Some(0.0) {
                        None
                    } else {
                        transfer_seconds.map(|secs| secs * 1000.0)
                    },
                    ..Default::default()
                }
            })
            .collect();
        Some((
            at,
            DiskPerf {
                read_bps: read(self.total_read),
                write_bps: read(self.total_write),
                disks,
            },
        ))
    }
}

// PDH returns FILETIME for its first counter. Bound conversion to the monotonic
// collection window so a wall-clock adjustment cannot inject future/stale samples.
fn pdh_sample_at(started: Instant, finished: Instant, wall: u64, pdh: i64) -> Instant {
    let age = u64::try_from(pdh)
        .ok()
        .filter(|&ticks| ticks != 0)
        .and_then(|ticks| wall.checked_sub(ticks))
        .and_then(|ticks| ticks.checked_mul(100))
        .map(Duration::from_nanos);
    age.and_then(|age| finished.checked_sub(age))
        .unwrap_or(started)
        .clamp(started, finished)
}

impl Drop for DiskPdh {
    fn drop(&mut self) {
        let _ = unsafe { PdhCloseQuery(self.query) };
    }
}

fn add_pdh_counter(query: isize, path: PCWSTR) -> isize {
    let mut handle = 0;
    if unsafe { PdhAddEnglishCounterW(query, path, 0, &mut handle) } == 0 {
        handle
    } else {
        0
    }
}

fn get_pdh_value(counter: isize) -> Option<f64> {
    if counter == 0 {
        return None;
    }
    let mut value = PDH_FMT_COUNTERVALUE::default();
    // Use the base units in the counter name and preserve throughput/IOPS values over 100.
    let format = PDH_FMT(PDH_FMT_DOUBLE.0 | PDH_FMT_NOSCALE | PDH_FMT_NOCAP100);
    if unsafe { PdhGetFormattedCounterValue(counter, format, None, &mut value) } != 0
        || value.CStatus > 1
    {
        return None;
    }
    let raw = unsafe { value.Anonymous.doubleValue };
    (raw.is_finite() && raw >= 0.0).then_some(raw)
}

fn expand_instances(wildcard: isize) -> Option<Vec<String>> {
    if wildcard == 0 {
        return None;
    }
    // English counters localize the object's/counter's names but leave the instance wildcard.
    // PDH expansion requires this localized path, including on non-English Windows.
    let mut size = 0;
    if unsafe { PdhGetCounterInfoW(wildcard, false, &mut size, None) } != PDH_MORE_DATA
        || !(size_of::<PDH_COUNTER_INFO_W>()..=1_048_576).contains(&(size as usize))
    {
        return None;
    }
    let mut info = vec![
        PDH_COUNTER_INFO_W::default();
        (size as usize).div_ceil(size_of::<PDH_COUNTER_INFO_W>())
    ];
    if unsafe { PdhGetCounterInfoW(wildcard, false, &mut size, Some(info.as_mut_ptr())) } != 0
        || info[0].szFullPath.is_null()
    {
        return None;
    }
    let path = PCWSTR(info[0].szFullPath.0);
    let mut len = 0;
    if unsafe {
        PdhExpandWildCardPathW(
            PCWSTR::null(),
            path,
            PWSTR::null(),
            &mut len,
            PDH_REFRESHCOUNTERS,
        )
    } != PDH_MORE_DATA
        || !(1..=1_048_576).contains(&len)
    {
        return None;
    }
    let mut paths = vec![0; len as usize];
    if unsafe {
        PdhExpandWildCardPathW(PCWSTR::null(), path, PWSTR(paths.as_mut_ptr()), &mut len, 0)
    } != 0
    {
        return None;
    }
    Some(
        paths
            .split(|&c| c == 0)
            .take_while(|s| !s.is_empty())
            .map(String::from_utf16_lossy)
            .collect(),
    )
}

fn disk_instances<'a>(paths: impl IntoIterator<Item = &'a str>) -> BTreeMap<u32, &'a str> {
    let mut disks = BTreeMap::new();
    for path in paths {
        let Some((object, _)) = path.rsplit_once('\\') else {
            continue;
        };
        let Some((_, name)) = object.rsplit_once('(') else {
            continue;
        };
        let Some(name) = name.strip_suffix(')') else {
            continue;
        };
        let Some(head) = name.split_ascii_whitespace().next() else {
            continue;
        };
        if let Ok(number) = head.parse::<u32>() {
            // A PhysicalDisk instance already covers all its partitions; never add duplicate
            // instances or volume counters to obtain a device's rate.
            disks.entry(number).or_insert(name);
        }
    }
    disks
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Storage::FileSystem::BusTypeSata;

    #[test]
    fn replacement_at_same_letter_uses_distinct_guid_or_serial() {
        let target = VolumeTarget {
            letter: 'D',
            is_system: false,
            dos_target: Some(r"\Device\HarddiskVolume8".into()),
        };
        let one = volume_identity(Some("volume-one".into()), &target, Some(1), 100, (0, 1));
        let two = volume_identity(Some("volume-two".into()), &target, Some(1), 100, (0, 1));
        assert_ne!(one, two);
        assert_eq!(
            one,
            volume_identity(Some("volume-one".into()), &target, None, 200, (0, 3))
        );
        assert_ne!(
            volume_identity(None, &target, Some(1), 100, (0, 1)),
            volume_identity(None, &target, Some(2), 100, (0, 1))
        );
        assert_ne!(
            volume_identity(None, &target, None, 100, (0, 1)),
            volume_identity(None, &target, None, 100, (0, 2))
        );
    }

    #[test]
    fn pdh_filetime_maps_to_monotonic_collection_window() {
        let finished = Instant::now();
        let interval = Duration::from_millis(50);
        let started = finished - interval;
        let wall = 100_000_000;
        assert_eq!(
            pdh_sample_at(started, finished, wall, 99_800_000),
            finished - Duration::from_millis(20)
        );
        assert_eq!(pdh_sample_at(started, finished, wall, 1), started);
        assert_eq!(pdh_sample_at(started, finished, wall, 100_000_001), started);
    }

    #[test]
    fn physical_instances_discard_aggregate_and_merge_multiple_volume_names() {
        let disks = disk_instances([
            r"\PhysicalDisk(_Total)\Disk Read Bytes/sec",
            r"\Disque physique(0 C: D:)\Octets lus/s disque",
            r"\PhysicalDisk(0 D:)\Disk Read Bytes/sec",
            r"\PhysicalDisk(12)\Disk Read Bytes/sec",
            r"\PhysicalDisk(C:)\Disk Read Bytes/sec",
        ]);
        assert_eq!(disks, BTreeMap::from([(0, "0 C: D:"), (12, "12")]));
    }

    #[test]
    fn extent_mapping_keeps_all_backing_ids_once_and_rejects_truncation() {
        let start = offset_of!(VOLUME_DISK_EXTENTS, Extents);
        let stride = size_of::<DISK_EXTENT>();
        let mut bytes = vec![0; start + stride * 3];
        bytes[..4].copy_from_slice(&3u32.to_le_bytes());
        for (i, disk) in [7u32, 2, 7].into_iter().enumerate() {
            let offset = start + stride * i + offset_of!(DISK_EXTENT, DiskNumber);
            bytes[offset..offset + 4].copy_from_slice(&disk.to_le_bytes());
        }
        assert_eq!(extent_numbers(&bytes), Some(vec![2, 7]));
        assert_eq!(extent_numbers(&bytes[..bytes.len() - 1]), None);
    }

    #[test]
    fn device_classification_never_guesses_media_when_seek_penalty_is_unavailable() {
        assert_eq!(disk_kind(BusTypeNvme, None), DiskKind::Nvme);
        assert_eq!(disk_kind(BusTypeSata, Some(true)), DiskKind::Hdd);
        assert_eq!(disk_kind(BusTypeSata, Some(false)), DiskKind::Ssd);
        assert_eq!(disk_kind(BusTypeSata, None), DiskKind::Unknown);
        assert_eq!(disk_kind(BusTypeVirtual, Some(false)), DiskKind::Virtual);
    }

    #[test]
    fn only_known_capacity_can_trigger_low_space_warning() {
        let mut volume = VolumeInfo {
            name: "C:".into(),
            volume_id: "test-volume".into(),
            sampled_at: Instant::now(),
            used: 0,
            total: 0,
            label: None,
            file_system: None,
            is_system: true,
            disk_numbers: vec![0],
        };
        assert_eq!(volume.free_percent(), None);
        assert!(!volume.low_capacity(10.0));
        const GB: u64 = 1024 * 1024 * 1024;
        volume.total = 100 * GB;
        volume.used = 89 * GB;
        assert!(!volume.low_capacity(10.0));
        volume.used = 90 * GB;
        assert_eq!(volume.remaining(), 10 * GB);
        assert_eq!(volume.free_percent(), Some(10.0));
        assert!(volume.low_capacity(10.0));
    }

    #[test]
    fn live_disk_collection_reads_system_volume_and_distinct_disk_ids() {
        let target = volume_targets()
            .into_iter()
            .find(|v| v.is_system)
            .expect("Windows system volume");
        let mut volume = None;
        probe_volume(&target, (0, 0), &mut |result| volume = Some(result));
        let system = volume.expect("system volume capacity");
        assert!(system.total > 0 && system.used <= system.total);
        assert!(system.file_system.as_ref().is_some_and(|fs| !fs.is_empty()));
        assert!(!system.volume_id.is_empty());
        assert!(system.disk_numbers.windows(2).all(|pair| pair[0] < pair[1]));
        if let Some(paths) = topology::disk_paths() {
            assert!(!paths.is_empty());
            for path in paths {
                topology::probe_device(&path, 0, &mut |disk| {
                    assert!(!disk.id.is_empty());
                    assert!(disk
                        .model
                        .as_ref()
                        .is_none_or(|model| !model.trim().is_empty()));
                });
            }
        }

        // Some Windows installations disable PhysicalDisk's performance provider; neither
        // a storage-admin privilege nor a specific number of disks is required for this test.
        let Some(mut pdh) = DiskPdh::open() else {
            return;
        };
        let _ = pdh.sample();
        std::thread::sleep(Duration::from_millis(1150));
        let Some((_, perf)) = pdh.sample() else {
            return;
        };
        assert!(perf
            .disks
            .windows(2)
            .all(|pair| pair[0].number < pair[1].number));
        if perf.read_bps.is_some() && perf.write_bps.is_some() {
            assert!(
                perf.disks
                    .iter()
                    .any(|d| d.read_bps.is_some() && d.write_bps.is_some()),
                "the available PhysicalDisk provider must discover a readable device instance"
            );
        }
        for d in perf.disks {
            assert!(d.active_percent.is_none_or(|v| (0.0..=100.0).contains(&v)));
            assert!(d.response_ms.is_none_or(|v| v.is_finite() && v >= 0.0));
        }
    }
}
