use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;

use windows::core::{GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW,
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_SUCCESS,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetPreparsedData, HidD_GetProductString, HidP_GetCaps,
    HIDP_CAPS, HIDP_STATUS_SUCCESS, PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

use crate::ui::to_wide;

pub const MOUSE_RECEIVER: &str = "VXE NordicMouse 1K Dongle";
pub const KEYBOARD_RECEIVER: &str = "Node 75 HP Dongle";

const VXE_PATH: &str = "\\\\?\\hid#vid_3554&pid_f58a&mi_01&col05#";
const NODE_PATH: &str = "\\\\?\\hid#vid_19f5&pid_2620&mi_03#";
const HID_INTERFACE_GUID: GUID = GUID::from_u128(0x4d1e55b2_f16f_11cf_88cb_001111000030);

const GENERIC_READ_WRITE: u32 = 0xC000_0000;

#[derive(Debug, Clone)]
pub struct ReceiverSample {
    pub is_mouse: bool,
    pub cable: bool,
    pub unavailable: bool,
    pub offline: bool,
    pub charging: bool,
    pub level: Option<i32>,
}

impl ReceiverSample {
    pub fn new(is_mouse: bool, cable: bool) -> Self {
        Self {
            is_mouse,
            cable,
            unavailable: false,
            offline: false,
            charging: false,
            level: None,
        }
    }
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

pub fn valid_mouse(p: &[u8], command: u8, length: u8) -> bool {
    if p.len() != 17 || p[0] != 8 || p[1] != command || p[2] != 0 || p[5] != length {
        return false;
    }
    let sum: u8 = p.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    sum == 0x55
}

pub fn parse_mouse(p: &[u8]) -> Option<(i32, bool)> {
    if !valid_mouse(p, 4, 2) || p[6] > 100 || p[7] > 1 {
        return None;
    }
    Some((p[6] as i32, p[7] == 1))
}

pub fn valid_node(p: &[u8], command: u8) -> bool {
    if p.len() != 65 || p[0] != 0 || p[1] != 0xAA || p[2] != command || p[3] == 0xFF {
        return false;
    }
    let sum: u8 = p[5..].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    sum == p[4]
}

pub fn mode_offset(p: &[u8]) -> Option<u16> {
    if !valid_node(p, 4) || p[6] != 0 || p[7] != 0 {
        return None;
    }
    let mode = (p[9] ^ p[3]) as u16;
    Some(if mode <= 7 { 32 + 64 * mode } else { 32 })
}

pub fn parse_node(p: &[u8], offset: u16) -> Option<(i32, bool)> {
    if !valid_node(p, 5) || p[5] != 1 {
        return None;
    }
    let reply_off = (p[6] as u16) | ((p[7] as u16) << 8);
    if reply_off != offset || p[8] != 0 {
        return None;
    }
    let value = p[9] ^ p[3];
    let level = (value & 127) as i32;
    if (1..=100).contains(&level) {
        Some((level, (value & 128) != 0))
    } else {
        None
    }
}

pub fn is_node_cable(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let prefix = "\\\\?\\hid#vid_19f5&pid_103";
    if let Some(rest) = lower.strip_prefix(prefix) {
        let mut chars = rest.chars();
        if let Some(ch) = chars.next() {
            return matches!(ch, '0'..='9' | 'a'..='c') && chars.as_str().starts_with("&mi_03#");
        }
    }
    false
}

fn enumerate_hid_paths() -> Vec<String> {
    let mut len: u32 = 0;
    let rc = unsafe {
        CM_Get_Device_Interface_List_SizeW(
            &mut len,
            &HID_INTERFACE_GUID,
            PCWSTR::null(),
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    if rc != CR_SUCCESS || len < 2 {
        return Vec::new();
    }
    let mut buf = vec![0u16; len as usize];
    let rc = unsafe {
        CM_Get_Device_Interface_ListW(
            &HID_INTERFACE_GUID,
            PCWSTR::null(),
            &mut buf,
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    if rc != CR_SUCCESS {
        return Vec::new();
    }
    buf.split(|&c| c == 0)
        .filter(|s| !s.is_empty())
        .map(|s| OsString::from_wide(s).to_string_lossy().to_string())
        .collect()
}

fn matches_device(handle: HANDLE, sample: &ReceiverSample) -> bool {
    let mut name_buf = [0u16; 128];
    let ok = unsafe {
        HidD_GetProductString(
            handle,
            name_buf.as_mut_ptr().cast(),
            (name_buf.len() * 2) as u32,
        )
    };
    if !ok.as_bool() {
        return false;
    }
    let mut preparsed = PHIDP_PREPARSED_DATA::default();
    if !unsafe { HidD_GetPreparsedData(handle, &mut preparsed) }.as_bool() {
        return false;
    }
    let mut caps = HIDP_CAPS::default();
    let status = unsafe { HidP_GetCaps(preparsed, &mut caps) };
    unsafe {
        let _ = HidD_FreePreparsedData(preparsed);
    }
    if status != HIDP_STATUS_SUCCESS {
        return false;
    }
    let end = name_buf
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(name_buf.len());
    let product = OsString::from_wide(&name_buf[..end])
        .to_string_lossy()
        .trim_end_matches(['\0', ' '])
        .to_string();

    if sample.is_mouse {
        product == MOUSE_RECEIVER
            && caps.UsagePage == 0xFF02
            && caps.Usage == 2
            && caps.InputReportByteLength == 17
            && caps.OutputReportByteLength == 17
    } else {
        let expected = if sample.cable {
            "Node 75 HP"
        } else {
            KEYBOARD_RECEIVER
        };
        product == expected
            && caps.UsagePage == 1
            && caps.Usage == 0
            && caps.InputReportByteLength == 65
            && caps.OutputReportByteLength == 65
    }
}

fn overlapped_write(handle: HANDLE, data: &[u8], timeout_ms: u32) -> bool {
    let Ok(ev) = (unsafe { CreateEventW(None, true, false, PCWSTR::null()) }) else {
        return false;
    };
    let _guard = OwnedHandle(ev);
    let mut ov = OVERLAPPED {
        hEvent: ev,
        ..Default::default()
    };
    let mut written = 0u32;
    let res = unsafe { WriteFile(handle, Some(data), Some(&mut written), Some(&mut ov)) };
    if res.is_ok() {
        return written as usize == data.len();
    }
    if unsafe { GetLastError() } != ERROR_IO_PENDING {
        return false;
    }
    if unsafe { WaitForSingleObject(ev, timeout_ms) } != WAIT_OBJECT_0 {
        unsafe {
            let _ = CancelIoEx(handle, Some(&ov));
        }
        return false;
    }
    unsafe { GetOverlappedResult(handle, &ov, &mut written, false) }.is_ok()
        && written as usize == data.len()
}

fn overlapped_read(handle: HANDLE, buf: &mut [u8], timeout_ms: u32) -> Option<usize> {
    let Ok(ev) = (unsafe { CreateEventW(None, true, false, PCWSTR::null()) }) else {
        return None;
    };
    let _guard = OwnedHandle(ev);
    let mut ov = OVERLAPPED {
        hEvent: ev,
        ..Default::default()
    };
    let mut read = 0u32;
    let res = unsafe { ReadFile(handle, Some(buf), Some(&mut read), Some(&mut ov)) };
    if res.is_ok() {
        return Some(read as usize);
    }
    if unsafe { GetLastError() } != ERROR_IO_PENDING {
        return None;
    }
    if unsafe { WaitForSingleObject(ev, timeout_ms) } != WAIT_OBJECT_0 {
        unsafe {
            let _ = CancelIoEx(handle, Some(&ov));
        }
        return None;
    }
    if unsafe { GetOverlappedResult(handle, &ov, &mut read, false) }.is_ok() {
        Some(read as usize)
    } else {
        None
    }
}

fn exchange<F>(handle: HANDLE, query: &[u8], matches: F) -> Option<Vec<u8>>
where
    F: Fn(&[u8]) -> bool,
{
    if !overlapped_write(handle, query, 450) {
        return None;
    }
    let mut reply = vec![0u8; query.len()];
    for _ in 0..3 {
        let n = overlapped_read(handle, &mut reply, 450)?;
        if n != reply.len() {
            return None;
        }
        if matches(&reply) {
            return Some(reply);
        }
    }
    None
}

fn read_device(handle: HANDLE, sample: &mut ReceiverSample) -> Option<(i32, bool)> {
    if sample.is_mouse {
        // COMPX GetWirelessMouseOnline, then GetBatteryLevel (report ID 08).
        let mut query = [0u8; 17];
        query[0] = 8;
        query[1] = 3;
        query[16] = 0x4A;
        let online = exchange(handle, &query, |p| p[0] == 8 && p[1] == 3)?;
        if !valid_mouse(&online, 3, 1) {
            return None;
        }
        sample.offline = online[6] == 0;
        if online[6] != 1 {
            return None;
        }
        query[1] = 4;
        query[16] = 0x49;
        let reply = exchange(handle, &query, |p| p[0] == 8 && p[1] == 4)?;
        return parse_mouse(&reply);
    }

    // NuPhy IO GetMode and battery status byte of current mode.
    let mut mode = [0u8; 65];
    mode[1] = 0x55;
    mode[2] = 4;
    mode[4] = 16;
    mode[5] = 16;
    let profile = exchange(handle, &mode, |p| p[1] == 0xAA && p[2] == 4)?;
    let offset = mode_offset(&profile).unwrap_or(32);

    let mut func = [0u8; 65];
    func[1] = 0x55;
    func[2] = 5;
    func[5] = 1;
    func[6] = (offset & 0xFF) as u8;
    func[7] = (offset >> 8) as u8;
    func[4] = 1u8.wrapping_add(func[6]).wrapping_add(func[7]);
    let reply = exchange(handle, &func, |p| p[1] == 0xAA && p[2] == 5);
    if let Some(ref r) = reply {
        sample.unavailable = r[3] == 0xFF;
        return parse_node(r, offset);
    }
    None
}

pub fn poll_receivers() -> Vec<ReceiverSample> {
    let paths = enumerate_hid_paths();
    let mut out = Vec::new();
    let candidates = [
        ReceiverSample::new(true, false),
        ReceiverSample::new(false, true),
        ReceiverSample::new(false, false),
    ];
    for mut device in candidates {
        let matched: Vec<&String> = paths
            .iter()
            .filter(|p| {
                if device.cable {
                    is_node_cable(p)
                } else {
                    let prefix = if device.is_mouse { VXE_PATH } else { NODE_PATH };
                    p.to_ascii_lowercase().starts_with(prefix)
                }
            })
            .collect();
        if matched.len() != 1 {
            continue;
        }
        let wpath = to_wide(matched[0]);
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wpath.as_ptr()),
                GENERIC_READ_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
            .unwrap_or(INVALID_HANDLE_VALUE)
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_invalid() {
            continue;
        }
        let _guard = OwnedHandle(handle);
        if !matches_device(handle, &device) {
            continue;
        }
        if let Some((lvl, chg)) = read_device(handle, &mut device) {
            device.level = Some(lvl);
            device.charging = chg;
        }
        let cable_done = device.cable && device.level.is_some();
        out.push(device);
        if cable_done {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_compx_vxe_mouse_packet() {
        let mut pkt = [0u8; 17];
        pkt[0] = 8;
        pkt[1] = 4;
        pkt[5] = 2;
        pkt[6] = 84;
        pkt[7] = 1;
        let sum: u8 = pkt[..16].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        pkt[16] = 0x55u8.wrapping_sub(sum);
        assert_eq!(parse_mouse(&pkt), Some((84, true)));
    }

    #[test]
    fn parses_nuphy_node_mode_and_battery() {
        let mut mode_pkt = [0u8; 65];
        mode_pkt[1] = 0xAA;
        mode_pkt[2] = 4;
        mode_pkt[3] = 0x12; // xor key
        mode_pkt[9] = 2 ^ 0x12; // mode 2
        mode_pkt[4] = mode_pkt[5..].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        assert_eq!(mode_offset(&mode_pkt), Some(32 + 64 * 2));

        let offset = 160u16;
        let mut bat_pkt = [0u8; 65];
        bat_pkt[1] = 0xAA;
        bat_pkt[2] = 5;
        bat_pkt[3] = 0x33;
        bat_pkt[5] = 1;
        bat_pkt[6] = (offset & 0xFF) as u8;
        bat_pkt[7] = (offset >> 8) as u8;
        bat_pkt[9] = (0x80 | 73) ^ 0x33; // 73% charging
        bat_pkt[4] = bat_pkt[5..].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        assert_eq!(parse_node(&bat_pkt, offset), Some((73, true)));
    }

    #[test]
    fn matches_node_usb_cable_paths() {
        assert!(is_node_cable(
            "\\\\?\\HID#VID_19F5&PID_103A&MI_03#8&12345"
        ));
        assert!(!is_node_cable(
            "\\\\?\\HID#VID_19F5&PID_103F&MI_03#8&12345"
        ));
    }
}
