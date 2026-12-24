use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteFontCollection, IDWriteLocalizedStrings, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

use crate::ui::to_wide;

const CF_UNICODETEXT: u32 = 13;

#[derive(Debug, Clone)]
pub struct FontChoice {
    pub key: String,
    pub display: String,
    pub has_cjk: bool,
}

const EXCLUDED_KEYWORDS: [&str; 9] = [
    "icons", "dingbats", "wingdings", "webdings", "marlett", "symbol", "emoji", "dings", "barcode",
];

pub fn enumerate_system_fonts(dwrite: &IDWriteFactory) -> Vec<FontChoice> {
    let mut collection: Option<IDWriteFontCollection> = None;
    if unsafe { dwrite.GetSystemFontCollection(&mut collection, false) }.is_err() {
        return Vec::new();
    }
    let Some(col) = collection else {
        return Vec::new();
    };
    let count = unsafe { col.GetFontFamilyCount() };
    let mut fonts = Vec::with_capacity(count as usize);

    for i in 0..count {
        let Ok(family) = (unsafe { col.GetFontFamily(i) }) else {
            continue;
        };
        let Ok(names) = (unsafe { family.GetFamilyNames() }) else {
            continue;
        };
        let key = localized_string(&names, "en-us")
            .or_else(|| string_at(&names, 0))
            .unwrap_or_default();
        if key.trim().is_empty()
            || key.chars().any(|c| matches!(c, '@' | '#' | ',' | '/' | ':' | '\\'))
        {
            continue;
        }
        let lower = key.to_ascii_lowercase();
        if EXCLUDED_KEYWORDS.iter().any(|kw| lower.contains(kw)) {
            continue;
        }
        let display = localized_string(&names, "zh-cn")
            .or_else(|| localized_string(&names, "zh-hans"))
            .unwrap_or_else(|| key.clone());
        let has_cjk = unsafe {
            family
                .GetFirstMatchingFont(
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                )
                .ok()
                .map(|font| {
                    font.HasCharacter('中' as u32)
                        .map(|b| b.as_bool())
                        .unwrap_or(false)
                        && font
                            .HasCharacter('电' as u32)
                            .map(|b| b.as_bool())
                            .unwrap_or(false)
                })
                .unwrap_or(false)
        };
        fonts.push(FontChoice {
            key,
            display,
            has_cjk,
        });
    }

    // Sort CJK-capable fonts first so users can immediately find fonts that style both Chinese & Latin.
    fonts.sort_by(|a, b| {
        b.has_cjk
            .cmp(&a.has_cjk)
            .then_with(|| a.display.to_ascii_lowercase().cmp(&b.display.to_ascii_lowercase()))
    });
    fonts.dedup_by(|a, b| a.key.eq_ignore_ascii_case(&b.key));
    fonts
}

fn localized_string(names: &IDWriteLocalizedStrings, locale: &str) -> Option<String> {
    let wloc = to_wide(locale);
    let mut idx = 0u32;
    let mut exists = windows::Win32::Foundation::BOOL(0);
    unsafe { names.FindLocaleName(PCWSTR(wloc.as_ptr()), &mut idx, &mut exists) }.ok()?;
    if !exists.as_bool() {
        return None;
    }
    string_at(names, idx)
}

fn string_at(names: &IDWriteLocalizedStrings, idx: u32) -> Option<String> {
    let len = unsafe { names.GetStringLength(idx) }.ok()?;
    if len == 0 {
        return None;
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    unsafe { names.GetString(idx, &mut buf) }.ok()?;
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(OsString::from_wide(&buf[..end]).to_string_lossy().to_string())
}

pub fn write_clipboard_text(owner: HWND, text: &str) -> bool {
    let wide = to_wide(text);
    let byte_len = wide.len() * 2;
    unsafe {
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) else { return false };
        let ptr = GlobalLock(hmem);
        if !ptr.is_null() {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr as *mut u16, wide.len());
            let _ = GlobalUnlock(hmem);
            if OpenClipboard(owner).is_ok() {
                let copied = EmptyClipboard().is_ok()
                    && SetClipboardData(CF_UNICODETEXT, HANDLE(hmem.0)).is_ok();
                let _ = CloseClipboard();
                if copied { return true; }
            }
        }
        let _ = windows::Win32::Foundation::GlobalFree(hmem);
        false
    }
}
