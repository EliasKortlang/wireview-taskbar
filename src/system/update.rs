//! Updates from the project's GitHub Releases: find the newest release, download its setup and let it
//! replace this copy. Uses WinHTTP, which is part of Windows.

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

/// Where releases are published ("owner/repo"). They must be public: the widget has no GitHub login.
pub const REPO: &str = "EliasKortlang/wireview-taskbar";
/// The release file the updater downloads and runs.
pub const ASSET: &str = "WireViewTaskbar-Setup.exe";

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: (u32, u32, u32),
    pub tag: String,
    pub setup_url: String,
}

/// "v1.2.3" or "1.2" to (1, 2, 3) / (1, 2, 0).
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let mut parts = s.split('.').map(|p| p.trim().parse::<u32>());
    let major = parts.next()?.ok()?;
    let minor = parts.next().unwrap_or(Ok(0)).ok()?;
    let patch = parts.next().unwrap_or(Ok(0)).ok()?;
    Some((major, minor, patch))
}

pub fn current_version() -> (u32, u32, u32) {
    parse_version(env!("CARGO_PKG_VERSION")).unwrap_or((0, 0, 0))
}

/// The release described by GitHub's "latest release" answer, if it has a version and our setup file.
pub fn parse_release(json: &str) -> Option<Release> {
    let tag = string_after(json, "\"tag_name\"")?;
    let version = parse_version(&tag)?;
    let mut rest = json;
    while let Some(i) = rest.find("\"browser_download_url\"") {
        rest = &rest[i + 1..];
        let url = string_after(rest, "browser_download_url\"")?;
        if url.starts_with("https://github.com/") && url.ends_with(&format!("/{ASSET}")) {
            return Some(Release { version, tag, setup_url: url });
        }
    }
    None
}

/// The JSON string value after `key` ("key": "value").
fn string_after(json: &str, key: &str) -> Option<String> {
    let after = &json[json.find(key)? + key.len()..];
    let after = after.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    Some(after[..after.find('"')?].to_string())
}

/// What a check found.
#[derive(Clone, Debug, PartialEq)]
pub enum Check {
    UpToDate,
    Newer(Release),
    Failed(String),
}

pub fn check() -> Check {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    match get(&url, 1 << 20) {
        Ok(body) => match parse_release(&String::from_utf8_lossy(&body)) {
            Some(r) if r.version > current_version() => Check::Newer(r),
            Some(_) => Check::UpToDate,
            None => Check::Failed(crate::lang::t().err_no_setup.into()),
        },
        Err(e) => Check::Failed(e),
    }
}

/// Downloads the release's setup and starts it in update mode; it closes this widget, installs the new
/// version and starts it.
pub fn install(release: &Release) -> Result<(), String> {
    let data = get(&release.setup_url, 50 << 20)?;
    if data.len() < 100_000 || &data[..2] != b"MZ" {
        return Err(crate::lang::t().err_not_program.into());
    }
    let path = std::env::temp_dir().join(ASSET);
    std::fs::write(&path, &data).map_err(|e| e.to_string())?;
    std::process::Command::new(&path).arg("--update").spawn().map_err(|e| e.to_string())?;
    Ok(())
}

/// An HTTPS GET (redirects followed), at most `limit` bytes.
fn get(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let rest = url.strip_prefix("https://").ok_or("only https")?;
    let (host, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, "/".into()));
    unsafe {
        let session = Handle(WinHttpOpen(w!("WireViewTaskbar"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() {
            return Err(crate::lang::t().err_no_internet.into());
        }
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000);
        let connection = Handle(WinHttpConnect(session.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0));
        if connection.0.is_null() {
            return Err(crate::lang::t().err_cant_reach.into());
        }
        let request = Handle(WinHttpOpenRequest(connection.0, w!("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE));
        if request.0.is_null() {
            return Err(crate::lang::t().err_cant_reach.into());
        }
        let headers: Vec<u16> = "Accept: application/vnd.github+json, application/octet-stream\r\n".encode_utf16().collect();
        WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0).map_err(|_| crate::lang::t().err_no_connection.to_string())?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|_| crate::lang::t().err_no_answer.to_string())?;
        let mut status = 0u32;
        let mut size = 4u32;
        let _ = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut _),
            &mut size,
            std::ptr::null_mut(),
        );
        match status {
            200 => {}
            404 => return Err(crate::lang::t().err_no_release.into()),
            403 | 429 => return Err(crate::lang::t().github_busy.into()),
            s => return Err(crate::lang::fill(crate::lang::t().github_answered, &[&s.to_string()])),
        }
        let mut body = Vec::new();
        loop {
            let mut available = 0u32;
            WinHttpQueryDataAvailable(request.0, &mut available).map_err(|_| crate::lang::t().err_broke_off.to_string())?;
            if available == 0 {
                break;
            }
            let start = body.len();
            body.resize(start + available as usize, 0);
            let mut read = 0u32;
            WinHttpReadData(request.0, body[start..].as_mut_ptr() as *mut _, available, &mut read).map_err(|_| crate::lang::t().err_broke_off.to_string())?;
            body.truncate(start + read as usize);
            if body.len() > limit {
                return Err(crate::lang::t().err_too_large.into());
            }
        }
        Ok(body)
    }
}

struct Handle(*mut std::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("1.10"), Some((1, 10, 0)));
        assert_eq!(parse_version("2"), Some((2, 0, 0)));
        assert_eq!(parse_version("latest"), None);
        assert!(parse_version("v1.10.0") > parse_version("v1.9.9"));
        assert_eq!(current_version(), parse_version(env!("CARGO_PKG_VERSION")).unwrap());
    }

    const LATEST: &str = r#"{"url":"x","tag_name": "v1.4.0","name":"1.4","assets":[
        {"name":"notes.txt","browser_download_url":"https://github.com/o/r/releases/download/v1.4.0/notes.txt"},
        {"name":"WireViewTaskbar-Setup.exe","browser_download_url":"https://github.com/o/r/releases/download/v1.4.0/WireViewTaskbar-Setup.exe"}]}"#;

    #[test]
    fn finds_the_setup_in_the_latest_release() {
        let r = parse_release(LATEST).unwrap();
        assert_eq!(r.version, (1, 4, 0));
        assert_eq!(r.tag, "v1.4.0");
        assert_eq!(r.setup_url, "https://github.com/o/r/releases/download/v1.4.0/WireViewTaskbar-Setup.exe");
    }

    #[test]
    fn ignores_releases_without_a_setup_or_from_elsewhere() {
        assert_eq!(parse_release(r#"{"tag_name":"v2.0.0","assets":[]}"#), None);
        let elsewhere = LATEST.replace("https://github.com/o/r/releases/download/v1.4.0/WireViewTaskbar", "https://evil.example/WireViewTaskbar");
        assert_eq!(parse_release(&elsewhere), None);
        assert_eq!(parse_release(r#"{"message":"Not Found"}"#), None);
    }
}
