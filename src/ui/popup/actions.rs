use super::*;
use crate::monitor::apps::process_path_at;
use crate::ui::fonts::write_clipboard_text;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::UI::Shell::{
    ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetWindowRect, TrackPopupMenu, MF_STRING,
    SW_SHOWNORMAL, TPM_RETURNCMD, TPM_RIGHTBUTTON,
};

impl DetailPopup {
    pub fn process_at(&self, x: i32, y: i32) -> PopupAction {
        match self.hit_index(x, y).map(|i| &self.hits[i].action) {
            Some(action @ PopupAction::Process(..)) => action.clone(),
            _ => PopupAction::None,
        }
    }

    pub fn process_menu(&self, x: i32, y: i32) -> Option<(PopupAction, POINT)> {
        if (x, y) == (-1, -1) {
            let action = self.focused_action();
            if !matches!(action, PopupAction::Process(..)) { return None; }
            let anchor = self.menu_point(&action)?;
            return Some((action, anchor));
        }
        let mut client = POINT { x, y };
        if !unsafe { windows::Win32::Graphics::Gdi::ScreenToClient(self.hwnd, &mut client) }.as_bool() {
            return None;
        }
        let action = self.process_at(client.x, client.y);
        matches!(action, PopupAction::Process(..)).then_some((action, POINT { x, y }))
    }

    pub fn menu_point(&self, action: &PopupAction) -> Option<POINT> {
        let hit = self.hits.iter().find(|h| &h.action == action)?;
        let rect = layout::intersects(hit.rect, self.viewport)?;
        let mut window = RECT::default();
        unsafe { GetWindowRect(self.hwnd, &mut window) }.ok()?;
        let scale = self.dpi / 96.0;
        Some(POINT {
            x: window.left + ((rect.left + 20.0) * scale) as i32,
            y: window.top + (rect.bottom * scale) as i32,
        })
    }
}

fn open(target: &[u16]) -> bool {
    unsafe {
        ShellExecuteW(
            HWND::default(),
            windows::core::w!("open"),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
        .0 as isize
            > 32
    }
}

fn volume_root(volume: &str) -> Option<String> {
    let drive = volume.strip_suffix('\\').unwrap_or(volume);
    if !matches!(drive.as_bytes(), [b'A'..=b'Z' | b'a'..=b'z', b':']) {
        return None;
    }
    Some(format!("{drive}\\"))
}

fn reveal_process(pid: u32, created: u64) -> bool {
    let Some(path) = process_path_at(pid, created) else {
        return false;
    };
    unsafe {
        let item = ILCreateFromPathW(PCWSTR(path.as_ptr()));
        if item.is_null() {
            return false;
        }
        let opened = SHOpenFolderAndSelectItems(item, None, 0).is_ok();
        ILFree(Some(item));
        opened
    }
}

fn open_task_manager() -> bool {
    let mut system = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(Some(&mut system)) } as usize;
    if len == 0 || len >= system.len() {
        return false;
    }
    let mut path = system[..len].to_vec();
    path.extend(to_wide("\\Taskmgr.exe"));
    open(&path)
}

fn copy(hwnd: HWND, value: &str) -> &'static str {
    if write_clipboard_text(hwnd, value) {
        "已复制"
    } else {
        "复制失败，请重试"
    }
}

/// TrackPopupMenu runs its own message loop; never hold AppState across this call.
pub fn run_shortcut(hwnd: HWND, action: PopupAction, point: POINT) -> Option<&'static str> {
    let ok = match action {
        PopupAction::OpenUrl(url) => open(&to_wide(url)),
        PopupAction::OpenVolume(volume) => {
            volume_root(&volume).is_some_and(|root| open(&to_wide(&root)))
        }
        PopupAction::Copy(text) => return Some(copy(hwnd, &text)),
        PopupAction::Process(pid, created, name) => unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return Some("无法打开菜单");
            };
            for (id, label) in [
                (1, "打开文件位置"),
                (2, "复制程序名称"),
                (3, "复制进程 ID"),
                (4, "打开任务管理器"),
            ] {
                let _ = AppendMenuW(menu, MF_STRING, id, PCWSTR(to_wide(label).as_ptr()));
            }
            let choice = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                0,
                hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            match choice.0 {
                1 => return (!reveal_process(pid, created)).then_some("程序已关闭或无法访问"),
                2 => return Some(copy(hwnd, &name)),
                3 => return Some(copy(hwnd, &pid.to_string())),
                4 => open_task_manager(),
                _ => return None,
            }
        },
        _ => return None,
    };
    (!ok).then_some("无法打开，请重试")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_shortcut_accepts_only_local_drive_roots() {
        assert_eq!(volume_root("C:"), Some("C:\\".into()));
        assert_eq!(volume_root("d:\\"), Some("d:\\".into()));
        for invalid in [
            "",
            "X",
            "::",
            "C:\\program.exe",
            "C:arg",
            "\\\\server\\share",
            "ms-settings:",
        ] {
            assert_eq!(volume_root(invalid), None);
        }
    }
}
