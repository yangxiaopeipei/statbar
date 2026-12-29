use std::ffi::{c_void, OsString};
use std::fs::{self, File};
use std::io::Write;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use windows::core::PCWSTR;
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpQueryOption, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
    URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY,
    WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
    WINHTTP_OPTION_URL,
    WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpRequestError {
    Cancelled,
    Status(u32),
    Message(String),
}

impl std::fmt::Display for HttpRequestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("已取消请求"),
            Self::Status(code) => write!(f, "HTTP 状态码 {code}"),
            Self::Message(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for HttpRequestError {}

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

struct OpenedRequest {
    _session: WinHttpHandle,
    _connect: WinHttpHandle,
    request: WinHttpHandle,
    status_code: u32,
    final_url: String,
    content_length: Option<u64>,
}

#[derive(Clone, Copy, PartialEq)]
enum Method {
    Get,
    Head,
}

fn open_request(
    method: Method,
    url: &str,
    headers: &str,
    connect_timeout_ms: i32,
    recv_timeout_ms: i32,
    bypass_proxy: bool,
) -> Result<OpenedRequest, HttpRequestError> {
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
            .map_err(|e| HttpRequestError::Message(format!("URL 解析失败: {e}")))?;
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
    let loopback = host_buf[..host_len].iter().copied().eq("127.0.0.1".encode_utf16());
    let access = if bypass_proxy || loopback {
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
        return Err(HttpRequestError::Message("WinHttpOpen 失败".into()));
    }

    unsafe {
        let _ = WinHttpSetTimeouts(
            session.0,
            connect_timeout_ms,
            connect_timeout_ms,
            connect_timeout_ms,
            recv_timeout_ms,
        );
    }

    let connect = WinHttpHandle(unsafe {
        WinHttpConnect(session.0, PCWSTR(host_z.as_ptr()), comps.nPort, 0)
    });
    if connect.0.is_null() {
        return Err(HttpRequestError::Message("WinHttpConnect 失败".into()));
    }

    let verb = match method {
        Method::Get => windows::core::w!("GET"),
        Method::Head => windows::core::w!("HEAD"),
    };
    let flags = if secure {
        WINHTTP_FLAG_SECURE
    } else {
        Default::default()
    };
    let request = WinHttpHandle(unsafe {
        WinHttpOpenRequest(
            connect.0,
            verb,
            PCWSTR(path_z.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        )
    });
    if request.0.is_null() {
        return Err(HttpRequestError::Message("WinHttpOpenRequest 失败".into()));
    }

    // Keep local gateway queries (including the account selector) on loopback.
    let redirect_policy = match method {
        Method::Get if !loopback => WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP,
        _ => WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
    };
    unsafe {
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&redirect_policy.to_ne_bytes()),
        ).map_err(|e| HttpRequestError::Message(format!("设置重定向策略失败: {e}")))?;
    }

    let headers_w = to_wide(headers);
    let header_slice = if headers.is_empty() {
        None
    } else {
        Some(&headers_w[..headers_w.len() - 1])
    };
    unsafe {
        WinHttpSendRequest(request.0, header_slice, None, 0, 0, 0)
            .map_err(|e| HttpRequestError::Message(format!("请求发送失败: {e}")))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|e| HttpRequestError::Message(format!("接收响应失败: {e}")))?;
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
        .map_err(|e| HttpRequestError::Message(format!("读取状态码失败: {e}")))?;
    }
    if method == Method::Get && status_code != 200 {
        return Err(HttpRequestError::Status(status_code));
    }

    let final_url = query_final_url(request.0).unwrap_or_else(|| url.to_string());
    let content_length = query_content_length(request.0);

    Ok(OpenedRequest {
        _session: session,
        _connect: connect,
        request,
        status_code,
        final_url,
        content_length,
    })
}

fn query_final_url(request: *mut c_void) -> Option<String> {
    let mut len: u32 = 0;
    let _ = unsafe { WinHttpQueryOption(request, WINHTTP_OPTION_URL, None, &mut len) };
    if !(2..=16384).contains(&len) {
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    unsafe { WinHttpQueryOption(request, WINHTTP_OPTION_URL, Some(buf.as_mut_ptr().cast()), &mut len) }
        .ok()?;
    let (chunks, _) = buf[..len as usize].as_chunks::<2>();
    let units: Vec<u16> = chunks
        .iter()
        .map(|&c| u16::from_ne_bytes(c))
        .take_while(|&u| u != 0)
        .collect();
    Some(OsString::from_wide(&units).to_string_lossy().into_owned())
}

fn query_content_length(request: *mut c_void) -> Option<u64> {
    let mut buf = [0u16; 32];
    let mut len = (buf.len() * 2) as u32;
    unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_CONTENT_LENGTH,
            PCWSTR::null(),
            Some(buf.as_mut_ptr().cast()),
            &mut len,
            std::ptr::null_mut(),
        )
        .ok()?;
    }
    let count = (len as usize / 2).min(buf.len());
    let s = OsString::from_wide(&buf[..count]).to_string_lossy().into_owned();
    s.trim().parse::<u64>().ok()
}

/// Elapsed time through response headers, including proxy negotiation, DNS and TLS.
/// An HTTP error is still a response and must remain distinguishable from a connection failure.
pub fn probe_service(url: &str) -> Option<(u32, u32)> {
    let start = Instant::now();
    let response = open_request(Method::Head, url, "", 3000, 5000, false).ok()?;
    let ms = start.elapsed().as_millis().clamp(1, u32::MAX as u128) as u32;
    Some((ms, response.status_code))
}

/// Fetches a UTF-8 response body using native Windows WinHTTP (supports HTTPS + TLS via OS roots).
pub fn get_text(url: &str, timeout_ms: i32, max_bytes: usize) -> Result<String, HttpError> {
    get_text_with_headers(url, "Accept: application/json\r\n", timeout_ms, max_bytes)
        .map_err(|e| HttpError(e.to_string()))
}

/// Fetches a UTF-8 response body bypassing Windows system proxy settings.
pub fn get_text_direct(url: &str, timeout_ms: i32, max_bytes: usize) -> Result<String, HttpError> {
    // Some direct-IP endpoints (e.g. myip.ipip.net WAF) reject `Accept: application/json` over WinHTTP.
    get_text_internal(url, "Accept: */*\r\n", timeout_ms, max_bytes, true, |_| true)
        .map_err(|e| HttpError(e.to_string()))
}

pub fn get_text_with_headers(
    url: &str,
    headers: &str,
    timeout_ms: i32,
    max_bytes: usize,
) -> Result<String, HttpRequestError> {
    get_text_checked(url, headers, timeout_ms, max_bytes, |_| true)
}

pub fn get_text_checked(
    url: &str,
    headers: &str,
    timeout_ms: i32,
    max_bytes: usize,
    allow_final_url: impl FnOnce(&str) -> bool,
) -> Result<String, HttpRequestError> {
    get_text_internal(url, headers, timeout_ms, max_bytes, false, allow_final_url)
}

fn get_text_internal(
    url: &str,
    headers: &str,
    timeout_ms: i32,
    max_bytes: usize,
    bypass_proxy: bool,
    allow_final_url: impl FnOnce(&str) -> bool,
) -> Result<String, HttpRequestError> {
    let opened = open_request(Method::Get, url, headers, timeout_ms, timeout_ms, bypass_proxy)?;
    if !allow_final_url(&opened.final_url) {
        return Err(HttpRequestError::Message("响应重定向至不受信任的地址".into()));
    }
    if opened.content_length.is_some_and(|n| n > max_bytes as u64) {
        return Err(HttpRequestError::Message("响应体超出大小限制".into()));
    }

    let mut body = Vec::new();
    let mut chunk = [0u8; 16384];
    loop {
        let mut avail: u32 = 0;
        unsafe {
            WinHttpQueryDataAvailable(opened.request.0, &mut avail)
                .map_err(|e| HttpRequestError::Message(format!("查询可读数据失败: {e}")))?;
        }
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(chunk.len());
        let mut read: u32 = 0;
        unsafe {
            WinHttpReadData(
                opened.request.0,
                chunk.as_mut_ptr().cast(),
                to_read as u32,
                &mut read,
            )
            .map_err(|e| HttpRequestError::Message(format!("读取数据失败: {e}")))?;
        }
        if read == 0 {
            break;
        }
        if body.len() + read as usize > max_bytes {
            return Err(HttpRequestError::Message("响应体超出大小限制".into()));
        }
        body.extend_from_slice(&chunk[..read as usize]);
    }

    String::from_utf8(body)
        .map_err(|_| HttpRequestError::Message("响应不是有效的 UTF-8 文本".into()))
}

#[allow(clippy::too_many_arguments)]
pub fn download_to_file(
    url: &str,
    dest: &Path,
    headers: &str,
    connect_timeout_ms: i32,
    recv_timeout_ms: i32,
    max_bytes: u64,
    cancel: &AtomicBool,
    allow_final_url: impl FnOnce(&str) -> bool,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<u64, HttpRequestError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(HttpRequestError::Cancelled);
    }
    let opened = open_request(Method::Get, url, headers, connect_timeout_ms, recv_timeout_ms, false)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(HttpRequestError::Cancelled);
    }
    if !allow_final_url(&opened.final_url) {
        return Err(HttpRequestError::Message("下载重定向至不受信任的地址".into()));
    }
    let total = opened.content_length;
    if total.is_some_and(|n| n > max_bytes) {
        return Err(HttpRequestError::Message("下载文件超出大小限制".into()));
    }

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| HttpRequestError::Message(format!("无法创建临时目录: {e}")))?;
    }
    let mut file = File::create(dest)
        .map_err(|e| HttpRequestError::Message(format!("无法创建临时文件: {e}")))?;

    let mut downloaded: u64 = 0;
    on_progress(0, total);
    let mut chunk = [0u8; 32768];
    let result = (|| -> Result<u64, HttpRequestError> {
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(HttpRequestError::Cancelled);
            }
            let mut avail: u32 = 0;
            unsafe {
                WinHttpQueryDataAvailable(opened.request.0, &mut avail)
                    .map_err(|e| HttpRequestError::Message(format!("查询可读数据失败: {e}")))?;
            }
            if avail == 0 {
                break;
            }
            let to_read = (avail as usize).min(chunk.len());
            let mut read: u32 = 0;
            unsafe {
                WinHttpReadData(
                    opened.request.0,
                    chunk.as_mut_ptr().cast(),
                    to_read as u32,
                    &mut read,
                )
                .map_err(|e| HttpRequestError::Message(format!("读取数据失败: {e}")))?;
            }
            if read == 0 {
                break;
            }
            downloaded = downloaded.saturating_add(read as u64);
            if downloaded > max_bytes {
                return Err(HttpRequestError::Message("下载文件超出大小限制".into()));
            }
            file.write_all(&chunk[..read as usize])
                .map_err(|e| HttpRequestError::Message(format!("写入临时文件失败: {e}")))?;
            on_progress(downloaded, total);
        }
        if let Some(expected) = total {
            if downloaded != expected {
                return Err(HttpRequestError::Message("下载未完整结束，请重试".into()));
            }
        }
        file.sync_all()
            .map_err(|e| HttpRequestError::Message(format!("刷新临时文件失败: {e}")))?;
        Ok(downloaded)
    })();

    drop(file);
    if result.is_err() {
        let _ = fs::remove_file(dest);
    }
    result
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
    fn service_check_preserves_port_path_and_first_response() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;
        use std::time::Duration;

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/status/API-v1", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            drop(listener);
            stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut lines = BufReader::new(&stream).lines();
            let request = lines.next().unwrap().unwrap();
            for line in lines {
                if line.unwrap().is_empty() { break; }
            }
            stream.write_all(b"HTTP/1.1 302 Found\r\nLocation: /login\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            request
        });
        let (ms, code) = probe_service(&url).unwrap();
        assert_eq!(server.join().unwrap(), "HEAD /status/API-v1 HTTP/1.1");
        assert!(ms >= 1);
        assert_eq!(code, 302);
    }

    #[test]
    fn local_usage_get_does_not_follow_redirects_or_rewrite_account_filters() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let path = "/v1/magpie/usage?period=7d&provider=codex&account=a%2Bb%40example.com";
        let url = format!("http://{}{path}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            drop(listener);
            let mut lines = BufReader::new(&stream).lines();
            let request = lines.next().unwrap().unwrap();
            for line in lines {
                if line.unwrap().is_empty() { break; }
            }
            stream.write_all(b"HTTP/1.1 302 Found\r\nLocation: /other\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            request
        });
        let response = get_text_with_headers(&url, "", 2000, 1024);
        assert_eq!(server.join().unwrap(), format!("GET {path} HTTP/1.1"));
        assert!(matches!(response, Err(HttpRequestError::Status(302))));
    }

    #[test]
    fn percent_encodes_utf8_city_names() {
        assert_eq!(percent_encode("Shanghai"), "Shanghai");
        assert_eq!(percent_encode("上海"), "%E4%B8%8A%E6%B5%B7");
        assert_eq!(percent_encode("New York"), "New%20York");
    }
}
