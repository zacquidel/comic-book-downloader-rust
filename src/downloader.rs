use crate::index::sanitize_filename;
use crate::utils::clean;
use anyhow::{Context, Result, anyhow};
use regex::Regex;
use reqwest::blocking::Client;
use reqwest::header::{CONTENT_DISPOSITION, CONTENT_TYPE, REFERER, RETRY_AFTER};
use scraper::{Html, Selector};
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, connect};

const BASE_URL: &str = "https://getcomics.org";
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

static ARTICLE_SEL: LazyLock<Selector> = LazyLock::new(|| Selector::parse("article").unwrap());
static TITLE_LINK_SEL: LazyLock<Selector> =
    LazyLock::new(|| Selector::parse("h1 a, h2 a").unwrap());
static LINK_SEL: LazyLock<Selector> = LazyLock::new(|| Selector::parse("a[href]").unwrap());
static MEDIAFIRE_BTN_SEL: LazyLock<Selector> =
    LazyLock::new(|| Selector::parse("a#downloadButton[href]").unwrap());
static MEDIAFIRE_DIRECT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"https?://download\d+\.mediafire\.com/[^"'\s<>]+"#).unwrap());
static CD_FILENAME_STAR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)filename\*\s*=\s*(?:UTF-8'')?([^;\s]+)").unwrap());
static CD_FILENAME_QUOTED_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)filename\s*=\s*"([^"]+)""#).unwrap());
static CD_FILENAME_PLAIN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)filename\s*=\s*([^;\s]+)").unwrap());

#[derive(Debug, Clone)]
pub struct DownloadProgress {
    pub filename: String,
    pub downloaded: u64,
    pub total: u64,
    pub speed_mb: f64,
    pub eta_secs: u64,
}

/// What plain HTTP could tell about a download link.
pub enum HttpLink {
    Direct(String),
    Dead,
    Unknown,
}

#[derive(Clone)]
pub struct Downloader {
    client: Client,
}

impl Downloader {
    pub fn new() -> Result<Self> {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .cookie_store(true)
            .connect_timeout(Duration::from_secs(30))
            .build()
            .context("Failed to initialize HTTP client")?;
        Ok(Self { client })
    }

    pub fn search(&self, query: &str, page: u32) -> Result<Vec<(String, String)>> {
        let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
        let url = format!("{BASE_URL}/page/{page}/?s={encoded}");
        let body = self
            .client
            .get(&url)
            .timeout(Duration::from_secs(30))
            .send()
            .context("Search request failed")?
            .text()
            .context("Failed to read search response")?;

        let document = Html::parse_document(&body);
        let mut results = Vec::new();
        for article in document.select(&ARTICLE_SEL) {
            if let Some(a) = article.select(&TITLE_LINK_SEL).next()
                && let Some(href) = a.value().attr("href")
            {
                let text = a.text().collect::<String>();
                results.push((clean(&text), href.to_string()));
            }
        }
        Ok(results)
    }

    pub fn get_download_links(&self, post_url: &str) -> Result<Vec<String>> {
        let body = self
            .client
            .get(post_url)
            .timeout(Duration::from_secs(30))
            .send()
            .context("Post request failed")?
            .text()
            .context("Failed to read post response")?;

        let document = Html::parse_document(&body);
        let mut primary_links = Vec::new();
        let mut mirror_links = Vec::new();

        for a in document.select(&LINK_SEL) {
            let Some(href) = a.value().attr("href") else {
                continue;
            };
            if !href.contains("/dls/") && !href.contains("/dlds/") {
                continue;
            }
            let text = clean(&a.text().collect::<String>()).to_uppercase();
            if text.contains("PIXELDRAIN") || text.contains("MEDIAFIRE") {
                mirror_links.push(href.to_string());
            } else if text == "DOWNLOAD NOW"
                || text == "DIRECT DOWNLOAD"
                || text.contains("MAIN SERVER")
            {
                primary_links.push(href.to_string());
            }
        }

        mirror_links.extend(primary_links);
        Ok(mirror_links)
    }

    pub fn resolve_dlds(&self, url: &str) -> Result<Option<String>> {
        // Fast path: check direct HTTP redirects & headers first.
        match self.resolve_http(url) {
            HttpLink::Direct(direct) => Ok(Some(direct)),
            HttpLink::Dead => Ok(None),
            // Fallback: headless Chromium/Chrome/Edge via Chrome DevTools Protocol (CDP).
            HttpLink::Unknown => resolve_via_cdp(&self.client, url),
        }
    }

    /// Resolves a link using redirects and headers only, without starting a browser.
    pub fn resolve_http(&self, url: &str) -> HttpLink {
        if let Ok(resp) = self
            .client
            .get(url)
            .header(REFERER, format!("{BASE_URL}/"))
            .timeout(Duration::from_secs(15))
            .send()
        {
            let status = resp.status();
            let final_url = resp.url().to_string();
            let ct = resp
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_lowercase();
            let cd = resp
                .headers()
                .get(CONTENT_DISPOSITION)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_lowercase();

            // Dead or forbidden direct file on host — don't return it or waste time on CDP.
            if status.as_u16() == 404 || status.as_u16() == 410 {
                return HttpLink::Dead;
            }

            let path_no_query = final_url
                .split('?')
                .next()
                .unwrap_or(&final_url)
                .to_lowercase();
            let is_archive_ext = path_no_query.ends_with(".cbz")
                || path_no_query.ends_with(".cbr")
                || path_no_query.ends_with(".zip")
                || path_no_query.ends_with(".rar");

            if status.as_u16() == 403
                && (is_archive_ext
                    || final_url.contains("pixeldrain.com/")
                    || final_url.contains("mediafire.com/"))
            {
                return HttpLink::Dead;
            }

            if status.is_success() {
                if let Some(pd_api) = rewrite_pixeldrain_url(&final_url) {
                    return HttpLink::Direct(pd_api);
                }

                if (final_url.contains("mediafire.com/file/")
                    || final_url.contains("mediafire.com/file_premium/"))
                    && ct.contains("text/html")
                    && let Ok(html) = resp.text()
                    && let Some(mf_direct) = extract_mediafire_direct_url(&html)
                {
                    return HttpLink::Direct(mf_direct);
                }

                let is_binary_ct = ct.contains("application/octet-stream")
                    || ct.contains("application/x-cb")
                    || ct.contains("application/zip")
                    || ct.contains("application/vnd.rar");

                if cd.contains("attachment") || is_binary_ct || is_archive_ext {
                    return HttpLink::Direct(final_url);
                }
            }
        }

        HttpLink::Unknown
    }

    /// Opens a streaming HTTP response for a resolved direct download URL,
    /// retrying once on transient 429/5xx errors.
    pub fn open_download_stream(&self, url: &str) -> Result<reqwest::blocking::Response> {
        let mut attempt = 0u8;
        loop {
            let r = self
                .client
                .get(url)
                .header(REFERER, format!("{BASE_URL}/"))
                .send()
                .with_context(|| format!("Network error connecting to {}", url_host(url)))?;

            let status = r.status();
            if status.is_success() {
                return Ok(r);
            }

            let code = status.as_u16();
            let is_transient = matches!(code, 429 | 500 | 502 | 503 | 504);
            if is_transient && attempt == 0 {
                attempt += 1;
                let wait_secs = r
                    .headers()
                    .get(RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(2)
                    .clamp(1, 5);
                std::thread::sleep(Duration::from_secs(wait_secs));
                continue;
            }

            return Err(anyhow!(
                "HTTP {} ({}) from {}",
                code,
                status.canonical_reason().unwrap_or("Error"),
                url_host(url)
            ));
        }
    }

    pub fn download(&self, url: &str, download_dir: &Path) -> Result<PathBuf> {
        let mut printed_header = false;
        let path = self.download_with_progress(url, download_dir, None, |p| {
            if !printed_header {
                println!("Downloading: {}", p.filename);
                printed_header = true;
            }
            if p.total > 0 {
                let percent = (p.downloaded * 100) / p.total;
                let speed_str = if p.speed_mb >= 1.0 {
                    format!("{}", p.speed_mb as u64)
                } else {
                    format!("{:.1}", p.speed_mb)
                };
                print!(
                    "\r{percent}% complete - {speed_str} MB/s - {} seconds remaining   ",
                    p.eta_secs
                );
                let _ = std::io::stdout().flush();
            }
        })?;
        println!("\nSaved -> {}\n", path.display());
        Ok(path)
    }

    pub fn download_with_progress<F>(
        &self,
        url: &str,
        download_dir: &Path,
        cancel: Option<&AtomicBool>,
        mut on_progress: F,
    ) -> Result<PathBuf>
    where
        F: FnMut(&DownloadProgress),
    {
        fs::create_dir_all(download_dir)
            .with_context(|| format!("Failed to create {}", download_dir.display()))?;

        let mut resp = {
            let mut attempt = 0u8;
            loop {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    return Err(anyhow!("Download cancelled"));
                }
                let r = self
                    .client
                    .get(url)
                    .header(REFERER, format!("{BASE_URL}/"))
                    .send()
                    .with_context(|| format!("Network error connecting to {}", url_host(url)))?;

                let status = r.status();
                if status.is_success() {
                    break r;
                }

                let code = status.as_u16();
                let is_transient = matches!(code, 429 | 500 | 502 | 503 | 504);
                if is_transient && attempt == 0 {
                    attempt += 1;
                    let wait_secs = r
                        .headers()
                        .get(RETRY_AFTER)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(2)
                        .clamp(1, 5);
                    std::thread::sleep(Duration::from_secs(wait_secs));
                    continue;
                }

                return Err(anyhow!(
                    "HTTP {} ({}) from {}",
                    code,
                    status.canonical_reason().unwrap_or("Error"),
                    url_host(url)
                ));
            }
        };

        let cd = resp
            .headers()
            .get(CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok());
        let mut filename = cd
            .and_then(parse_content_disposition_filename)
            .or_else(|| {
                url.split('/')
                    .next_back()
                    .map(|s| s.split('?').next().unwrap_or(s))
                    .map(|s| {
                        urlencoding::decode(s)
                            .map(|c| c.into_owned())
                            .unwrap_or_else(|_| s.to_string())
                    })
            })
            .unwrap_or_else(|| "comic.cbz".to_string());

        // Ensure basename only
        if let Some(base) = Path::new(&filename).file_name().and_then(|s| s.to_str()) {
            filename = base.to_string();
        }
        filename = sanitize_filename(&filename);
        let lower = filename.to_lowercase();
        if !lower.ends_with(".cbz") && !lower.ends_with(".cbr") {
            filename.push_str(".cbz");
        }

        let path = download_dir.join(&filename);
        let total = resp.content_length().unwrap_or(0);
        let mut done: u64 = 0;
        let start = Instant::now();
        let mut last_report = Instant::now();
        let mut file = File::create(&path)
            .with_context(|| format!("Failed to create {}", path.display()))?;

        on_progress(&DownloadProgress {
            filename: filename.clone(),
            downloaded: 0,
            total,
            speed_mb: 0.0,
            eta_secs: 0,
        });

        let mut buf = vec![0u8; 256 * 1024];
        loop {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                drop(file);
                let _ = fs::remove_file(&path);
                return Err(anyhow!("Download cancelled"));
            }

            let n = resp.read(&mut buf).context("Error reading download stream")?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])
                .context("Error writing downloaded file")?;
            done += n as u64;

            if last_report.elapsed() >= Duration::from_millis(60) || (total > 0 && done >= total) {
                let elapsed = start.elapsed().as_secs_f64();
                let speed_mb = if elapsed > 0.0 {
                    (done as f64 / (1024.0 * 1024.0)) / elapsed
                } else {
                    0.0
                };
                let remaining = total.saturating_sub(done) as f64;
                let eta_secs = if speed_mb > 0.0 {
                    (remaining / (speed_mb * 1024.0 * 1024.0)) as u64
                } else {
                    0
                };
                on_progress(&DownloadProgress {
                    filename: filename.clone(),
                    downloaded: done,
                    total,
                    speed_mb,
                    eta_secs,
                });
                last_report = Instant::now();
            }
        }

        Ok(path)
    }
}

fn url_host(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(String::from))
        .unwrap_or_else(|| "host".to_string())
}

fn extract_mediafire_direct_url(html: &str) -> Option<String> {
    let doc = Html::parse_document(html);
    if let Some(a) = doc.select(&MEDIAFIRE_BTN_SEL).next()
        && let Some(href) = a.value().attr("href")
        && href.starts_with("http")
    {
        return Some(href.to_string());
    }
    MEDIAFIRE_DIRECT_RE
        .find(html)
        .map(|m| m.as_str().to_string())
}

fn rewrite_pixeldrain_url(url: &str) -> Option<String> {
    if !url.contains("pixeldrain.com/u/") {
        return None;
    }
    let trimmed = url.split('?').next().unwrap_or(url).trim_end_matches('/');
    let file_id = trimmed.split('/').next_back()?;
    if file_id.is_empty() {
        return None;
    }
    Some(format!("https://pixeldrain.com/api/file/{file_id}"))
}

fn parse_content_disposition_filename(cd: &str) -> Option<String> {
    let raw = CD_FILENAME_STAR_RE
        .captures(cd)
        .or_else(|| CD_FILENAME_QUOTED_RE.captures(cd))
        .or_else(|| CD_FILENAME_PLAIN_RE.captures(cd))
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim_matches('"').to_string())?;
    let decoded = urlencoding::decode(&raw)
        .map(|c| c.into_owned())
        .unwrap_or(raw);
    if decoded.is_empty() {
        None
    } else {
        Some(decoded)
    }
}

struct BrowserGuard {
    child: Child,
    user_data_dir: PathBuf,
}

impl Drop for BrowserGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.user_data_dir);
    }
}

fn find_browser_executable() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let roots = ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"];
        let rel_paths = [
            r"Google\Chrome\Application\chrome.exe",
            r"Microsoft\Edge\Application\msedge.exe",
            r"BraveSoftware\Brave-Browser\Application\brave.exe",
        ];
        for root_var in roots {
            if let Ok(root) = std::env::var(root_var)
                && !root.is_empty()
            {
                for rel in rel_paths {
                    let candidate = PathBuf::from(&root).join(rel);
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
        // Bonus: check Playwright Chromium cache if present.
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let pw_dir = PathBuf::from(local).join("ms-playwright");
            if let Ok(entries) = fs::read_dir(pw_dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_lowercase();
                    if name.starts_with("chromium-") {
                        let candidates = [
                            entry.path().join(r"chrome-win\chrome.exe"),
                            entry.path().join(r"chrome-win64\chrome.exe"),
                        ];
                        for exe in candidates {
                            if exe.is_file() {
                                return Some(exe);
                            }
                        }
                    }
                }
            }
        }
        None
    }

    #[cfg(not(windows))]
    {
        let binaries = [
            "chromium",
            "chromium-browser",
            "google-chrome",
            "google-chrome-stable",
            "brave-browser",
            "brave",
            "microsoft-edge",
            "microsoft-edge-stable",
            "opera",
            "vivaldi",
        ];
        let path_var = std::env::var_os("PATH")?;
        for binary in binaries {
            for dir in std::env::split_paths(&path_var) {
                let candidate = dir.join(binary);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    }
}

fn resolve_via_cdp(client: &Client, target_url: &str) -> Result<Option<String>> {
    let browser_exe = find_browser_executable().ok_or_else(|| {
        anyhow!(
            "No Chromium-based browser found for JS redirect fallback.\n\
             Please install Google Chrome, Microsoft Edge, Brave, or Chromium."
        )
    })?;

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let user_data_dir = std::env::temp_dir().join(format!(
        "cbd-cdp-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&user_data_dir)
        .context("Failed to create temporary browser profile directory")?;

    let child = Command::new(&browser_exe)
        .arg("--headless=new")
        .arg("--disable-gpu")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-extensions")
        .arg("--remote-debugging-port=0")
        .arg("--remote-allow-origins=*")
        .arg(format!("--user-data-dir={}", user_data_dir.display()))
        .arg("about:blank")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("Failed to launch browser at {}", browser_exe.display()))?;

    let _guard = BrowserGuard {
        child,
        user_data_dir: user_data_dir.clone(),
    };

    let active_port_path = user_data_dir.join("DevToolsActivePort");
    let deadline = Instant::now() + Duration::from_secs(8);
    let port: u16 = loop {
        if let Ok(content) = fs::read_to_string(&active_port_path)
            && let Some(first_line) = content.lines().next()
            && let Ok(p) = first_line.trim().parse::<u16>()
        {
            break p;
        }
        if Instant::now() >= deadline {
            return Err(anyhow!("Timed out waiting for headless browser DevTools port"));
        }
        std::thread::sleep(Duration::from_millis(100));
    };

    let list_url = format!("http://127.0.0.1:{port}/json/list");
    let page_ws_url = loop {
        if let Ok(resp) = client
            .get(&list_url)
            .timeout(Duration::from_secs(2))
            .send()
            && let Ok(targets) = resp.json::<Vec<Value>>()
            && let Some(ws) = targets
                .iter()
                .find(|t| t.get("type").and_then(|v| v.as_str()) == Some("page"))
                .and_then(|t| t.get("webSocketDebuggerUrl").and_then(|v| v.as_str()))
        {
            break ws.to_string();
        }
        if Instant::now() >= deadline {
            return Err(anyhow!("Timed out locating headless browser page target"));
        }
        std::thread::sleep(Duration::from_millis(100));
    };

    let (mut socket, _) = connect(&page_ws_url).context("Failed to connect to browser CDP")?;
    if let MaybeTlsStream::Plain(stream) = socket.get_ref() {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    }

    let mut next_id = 1u64;
    let send_cmd = |sock: &mut tungstenite::WebSocket<MaybeTlsStream<std::net::TcpStream>>,
                    id_counter: &mut u64,
                    method: &str,
                    params: Value| {
        let id = *id_counter;
        *id_counter += 1;
        let payload = json!({
            "id": id,
            "method": method,
            "params": params,
        });
        let _ = sock.send(Message::Text(payload.to_string().into()));
        id
    };

    send_cmd(&mut socket, &mut next_id, "Page.enable", json!({}));
    send_cmd(
        &mut socket,
        &mut next_id,
        "Browser.setDownloadBehavior",
        json!({
            "behavior": "deny",
            "eventsEnabled": true
        }),
    );
    send_cmd(
        &mut socket,
        &mut next_id,
        "Page.setDownloadBehavior",
        json!({
            "behavior": "deny",
            "downloadPath": user_data_dir.to_string_lossy()
        }),
    );
    send_cmd(
        &mut socket,
        &mut next_id,
        "Page.navigate",
        json!({ "url": target_url }),
    );

    let wait_deadline = Instant::now() + Duration::from_secs(7);
    let mut last_href_poll = Instant::now();
    let mut pending_href_id: Option<u64> = None;

    while Instant::now() < wait_deadline {
        if last_href_poll.elapsed() >= Duration::from_millis(500) {
            pending_href_id = Some(send_cmd(
                &mut socket,
                &mut next_id,
                "Runtime.evaluate",
                json!({ "expression": "location.href", "returnByValue": true }),
            ));
            last_href_poll = Instant::now();
        }

        match socket.read() {
            Ok(Message::Text(txt)) => {
                let Ok(val) = serde_json::from_str::<Value>(&txt) else {
                    continue;
                };
                if let Some(method) = val.get("method").and_then(|m| m.as_str()) {
                    if (method == "Browser.downloadWillBegin"
                        || method == "Page.downloadWillBegin")
                        && let Some(dl_url) = val
                            .get("params")
                            .and_then(|p| p.get("url"))
                            .and_then(|u| u.as_str())
                        && !dl_url.is_empty()
                    {
                        return Ok(Some(dl_url.to_string()));
                    }
                    if (method == "Page.frameNavigated"
                        || method == "Page.navigatedWithinDocument")
                        && let Some(nav_url) = val
                            .get("params")
                            .and_then(|p| p.get("frame").and_then(|f| f.get("url")).or_else(|| p.get("url")))
                            .and_then(|u| u.as_str())
                        && let Some(pd_api) = rewrite_pixeldrain_url(nav_url)
                    {
                        return Ok(Some(pd_api));
                    }
                } else if let (Some(pid), Some(id)) =
                    (pending_href_id, val.get("id").and_then(|i| i.as_u64()))
                    && id == pid
                {
                    if let Some(href) = val
                        .get("result")
                        .and_then(|r| r.get("result"))
                        .and_then(|r| r.get("value"))
                        .and_then(|v| v.as_str())
                        && let Some(pd_api) = rewrite_pixeldrain_url(href)
                    {
                        return Ok(Some(pd_api));
                    }
                    pending_href_id = None;
                }
            }
            Ok(Message::Close(_)) => break,
            Ok(_) => {}
            Err(tungstenite::Error::Io(ref e))
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(_) => break,
        }
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rewrite_pixeldrain_url() {
        assert_eq!(
            rewrite_pixeldrain_url("https://pixeldrain.com/u/AbC123"),
            Some("https://pixeldrain.com/api/file/AbC123".to_string())
        );
        assert_eq!(
            rewrite_pixeldrain_url("https://pixeldrain.com/u/AbC123/?download=1"),
            Some("https://pixeldrain.com/api/file/AbC123".to_string())
        );
        assert_eq!(rewrite_pixeldrain_url("https://example.com/file.cbz"), None);
    }

    #[test]
    fn test_extract_mediafire_direct_url() {
        let html = r#"<a id="downloadButton" href="https://download2345.mediafire.com/abc/Comic.cbz">Download</a>"#;
        assert_eq!(
            extract_mediafire_direct_url(html),
            Some("https://download2345.mediafire.com/abc/Comic.cbz".to_string())
        );
    }

    #[test]
    fn test_parse_content_disposition_filename() {
        assert_eq!(
            parse_content_disposition_filename(r#"attachment; filename="Batman%20001.cbz""#),
            Some("Batman 001.cbz".to_string())
        );
        assert_eq!(
            parse_content_disposition_filename("attachment; filename*=UTF-8''Saga%2001.cbz"),
            Some("Saga 01.cbz".to_string())
        );
        assert_eq!(
            parse_content_disposition_filename("attachment; filename=Comic.cbr"),
            Some("Comic.cbr".to_string())
        );
    }
}
