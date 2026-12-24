use std::ffi::c_void;

use windows::core::PCWSTR;
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetTimeouts, URL_COMPONENTS,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

use crate::ui::to_wide;

pub const DEFAULT_MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug)]
pub struct HttpError(pub String);

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HttpError {}

struct WinHttpHandle(*mut c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// Fetches a UTF-8 response body using native Windows WinHTTP (supports HTTPS + TLS via OS roots).
pub fn get_text(
    url: &str,
    timeout_ms: i32,
    max_bytes: usize,
) -> Result<String, HttpError> {
    let wurl = to_wide(url);
    let mut host_buf = [0u16; 256];
    let mut path_buf = [0u16; 2048];
    let mut comps = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        lpszHostName: windows::core::PWSTR(host_buf.as_mut_ptr()),
        dwHostNameLength: host_buf.len() as u32,
        lpszUrlPath: windows::core::PWSTR(path_buf.as_mut_ptr()),
        dwUrlPathLength: path_buf.len() as u32,
        ..Default::default()
    };

    unsafe {
        WinHttpCrackUrl(&wurl[..wurl.len() - 1], 0, &mut comps)
            .map_err(|e| HttpError(format!("URL 解析失败: {e}")))?;
    }

    let host_len = comps.dwHostNameLength as usize;
    let path_len = comps.dwUrlPathLength as usize;
    let mut host_z = host_buf[..host_len].to_vec();
    host_z.push(0);
    let mut path_z = if path_len > 0 {
        path_buf[..path_len].to_vec()
    } else {
        vec![b'/' as u16]
    };
    path_z.push(0);

    let secure = comps.nScheme.0 == 2; // INTERNET_SCHEME_HTTPS
    let access = if host_buf[..host_len].iter().copied().eq("127.0.0.1".encode_utf16()) {
        WINHTTP_ACCESS_TYPE_NO_PROXY
    } else {
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
    };
    let ua = to_wide(concat!("StatBar/", env!("CARGO_PKG_VERSION")));
    let session = WinHttpHandle(unsafe {
        WinHttpOpen(
            PCWSTR(ua.as_ptr()),
            access,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    });
    if session.0.is_null() {
        return Err(HttpError("WinHttpOpen 失败".into()));
    }

    unsafe {
        let _ = WinHttpSetTimeouts(session.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms);
    }

    let connect = WinHttpHandle(unsafe {
        WinHttpConnect(session.0, PCWSTR(host_z.as_ptr()), comps.nPort, 0)
    });
    if connect.0.is_null() {
        return Err(HttpError("WinHttpConnect 失败".into()));
    }

    let method = to_wide("GET");
    let flags = if secure { WINHTTP_FLAG_SECURE } else { Default::default() };
    let request = WinHttpHandle(unsafe {
        WinHttpOpenRequest(
            connect.0,
            PCWSTR(method.as_ptr()),
            PCWSTR(path_z.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        )
    });
    if request.0.is_null() {
        return Err(HttpError("WinHttpOpenRequest 失败".into()));
    }

    let headers = to_wide("Accept: application/json\r\n");
    unsafe {
        WinHttpSendRequest(
            request.0,
            Some(&headers[..headers.len() - 1]),
            None,
            0,
            0,
            0,
        )
        .map_err(|e| HttpError(format!("请求发送失败: {e}")))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|e| HttpError(format!("接收响应失败: {e}")))?;
    }

    let mut status_code: u32 = 0;
    let mut status_len = std::mem::size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status_code as *mut u32).cast()),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .map_err(|e| HttpError(format!("读取状态码失败: {e}")))?;
    }
    if status_code != 200 {
        return Err(HttpError(format!("HTTP 状态码 {status_code}")));
    }

    let mut body = Vec::new();
    let mut chunk = [0u8; 16384];
    loop {
        let mut avail: u32 = 0;
        unsafe {
            WinHttpQueryDataAvailable(request.0, &mut avail)
                .map_err(|e| HttpError(format!("查询可读数据失败: {e}")))?;
        }
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(chunk.len());
        let mut read: u32 = 0;
        unsafe {
            WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), to_read as u32, &mut read)
                .map_err(|e| HttpError(format!("读取数据失败: {e}")))?;
        }
        if read == 0 {
            break;
        }
        if body.len() + read as usize > max_bytes {
            return Err(HttpError("响应体超出大小限制".into()));
        }
        body.extend_from_slice(&chunk[..read as usize]);
    }

    String::from_utf8(body).map_err(|_| HttpError("响应不是有效的 UTF-8 文本".into()))
}

pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 3);
    for b in input.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            _ => {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_encodes_utf8_city_names() {
        assert_eq!(percent_encode("Shanghai"), "Shanghai");
        assert_eq!(percent_encode("上海"), "%E4%B8%8A%E6%B5%B7");
        assert_eq!(percent_encode("New York"), "New%20York");
    }
}
