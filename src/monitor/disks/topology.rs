use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use windows::core::{GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW, CM_Register_Notification,
    CM_Unregister_Notification, CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_NOTIFY_ACTION,
    CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER, CM_NOTIFY_FILTER_0_2,
    CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CR_BUFFER_SMALL, CR_SUCCESS, HCMNOTIFICATION,
};
use windows::Win32::System::Ioctl::{
    GUID_DEVINTERFACE_DISK, GUID_DEVINTERFACE_VOLUME, IOCTL_STORAGE_GET_DEVICE_NUMBER,
    IOCTL_STORAGE_GET_DEVICE_NUMBER_EX, STORAGE_DEVICE_NUMBER, STORAGE_DEVICE_NUMBER_EX,
};
use windows::Win32::System::IO::DeviceIoControl;

use super::{read_device, wide_text, DeviceHandle, PhysicalDiskInfo};

static DISK_CHANGE: AtomicU64 = AtomicU64::new(0);
static VOLUME_CHANGE: AtomicU64 = AtomicU64::new(0);

pub(super) fn changes() -> (u64, u64) {
    (
        DISK_CHANGE.load(Ordering::Acquire),
        VOLUME_CHANGE.load(Ordering::Acquire),
    )
}

pub(super) struct DiskNotification(HCMNOTIFICATION);

impl DiskNotification {
    pub(super) fn register_disks() -> Option<Self> {
        Self::register(GUID_DEVINTERFACE_DISK, &DISK_CHANGE)
    }

    pub(super) fn register_volumes() -> Option<Self> {
        Self::register(GUID_DEVINTERFACE_VOLUME, &VOLUME_CHANGE)
    }

    fn register(class: GUID, counter: &'static AtomicU64) -> Option<Self> {
        let mut filter = CM_NOTIFY_FILTER {
            cbSize: size_of::<CM_NOTIFY_FILTER>() as u32,
            FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
            ..Default::default()
        };
        filter.u.DeviceInterface = CM_NOTIFY_FILTER_0_2 { ClassGuid: class };
        let mut handle = HCMNOTIFICATION::default();
        (unsafe {
            CM_Register_Notification(
                &filter,
                Some((counter as *const AtomicU64).cast()),
                Some(notify),
                &mut handle,
            )
        } == CR_SUCCESS)
            .then_some(Self(handle))
    }
}

unsafe extern "system" fn notify(
    _: HCMNOTIFICATION,
    counter: *const c_void,
    _: CM_NOTIFY_ACTION,
    _: *const CM_NOTIFY_EVENT_DATA,
    _: u32,
) -> u32 {
    // Registration stores only a static counter; the callback never blocks or allocates.
    unsafe { &*counter.cast::<AtomicU64>() }.fetch_add(1, Ordering::AcqRel);
    0
}

impl Drop for DiskNotification {
    fn drop(&mut self) {
        let _ = unsafe { CM_Unregister_Notification(self.0) };
    }
}

pub(super) fn disk_paths() -> Option<Vec<String>> {
    let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    for _ in 0..3 {
        let mut len = 0;
        if unsafe {
            CM_Get_Device_Interface_List_SizeW(
                &mut len,
                &GUID_DEVINTERFACE_DISK,
                PCWSTR::null(),
                flags,
            )
        } != CR_SUCCESS
            || !(1..=1_048_576).contains(&len)
        {
            return None;
        }
        let mut paths = vec![0; len as usize];
        match unsafe {
            CM_Get_Device_Interface_ListW(
                &GUID_DEVINTERFACE_DISK,
                PCWSTR::null(),
                &mut paths,
                flags,
            )
        } {
            CR_SUCCESS => {
                let mut paths: Vec<_> = paths
                    .split(|&c| c == 0)
                    .take_while(|s| !s.is_empty())
                    .filter_map(wide_text)
                    .map(|path| path.to_lowercase())
                    .collect();
                paths.sort_unstable();
                paths.dedup();
                return Some(paths);
            }
            CR_BUFFER_SMALL => continue,
            _ => return None,
        }
    }
    None
}

pub(super) fn probe_device(path: &str, generation: u64, publish: &mut dyn FnMut(PhysicalDiskInfo)) {
    let Some(handle) = DeviceHandle::open(path) else {
        return;
    };
    let mut extended = STORAGE_DEVICE_NUMBER_EX::default();
    let mut basic = STORAGE_DEVICE_NUMBER::default();
    let mut written = 0;
    let (number, guid) = unsafe {
        if DeviceIoControl(
            handle.0,
            IOCTL_STORAGE_GET_DEVICE_NUMBER_EX,
            None,
            0,
            Some((&mut extended as *mut STORAGE_DEVICE_NUMBER_EX).cast()),
            size_of::<STORAGE_DEVICE_NUMBER_EX>() as u32,
            Some(&mut written),
            None,
        )
        .is_ok()
            && written as usize >= size_of::<STORAGE_DEVICE_NUMBER_EX>()
        {
            (
                extended.DeviceNumber,
                (extended.DeviceGuid != Default::default()).then_some(extended.DeviceGuid),
            )
        } else if DeviceIoControl(
            handle.0,
            IOCTL_STORAGE_GET_DEVICE_NUMBER,
            None,
            0,
            Some((&mut basic as *mut STORAGE_DEVICE_NUMBER).cast()),
            size_of::<STORAGE_DEVICE_NUMBER>() as u32,
            Some(&mut written),
            None,
        )
        .is_ok()
            && written as usize >= size_of::<STORAGE_DEVICE_NUMBER>()
        {
            (basic.DeviceNumber, None)
        } else {
            return;
        }
    };
    if number == u32::MAX {
        return;
    }
    let id = match guid {
        Some(guid) => format!("{guid:?}:{path}"),
        None => format!("{generation}:{path}"),
    };
    let mut disk = PhysicalDiskInfo {
        number,
        id,
        ..Default::default()
    };
    publish(disk.clone());
    if let Some(info) = read_device(handle.0) {
        disk.model = info.model;
        disk.kind = info.kind;
        publish(disk);
    }
}

#[derive(Clone, Default)]
pub(super) struct Targets {
    pub(super) disks: Vec<String>,
    pub(super) volumes: Vec<super::VolumeTarget>,
}

pub(super) fn enumerate(_: &(u64, (u64, u64)), publish: &mut dyn FnMut((Instant, bool, Targets))) {
    let at = Instant::now();
    let volumes = super::volume_targets();
    let disks = disk_paths();
    publish((
        at,
        disks.is_some(),
        Targets {
            volumes,
            disks: disks.unwrap_or_default(),
        },
    ));
}
