//! Flicker custom source connector (`CONNECTORS.md`).
//!
//! Exposes GetComics search and direct-download resolution over Flicker's
//! three-endpoint HTTP JSON protocol:
//! - `GET /hello` -> `{"name": "GetComics"}`
//! - `POST /search` -> `{"offers": [...]}`
//! - `GET /files/<id>` -> streams the resolved `.cbz`/`.cbr` archive

use crate::downloader::{Downloader, HttpLink};
use crate::utils;
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io::{Cursor, Read};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

pub const DEFAULT_BIND: &str = "127.0.0.1:8741";
const MAX_SEARCH_BODY_BYTES: usize = 8192;
const MAX_OFFERS_PER_SEARCH: usize = 15;
const MAX_CACHED_OFFERS: usize = 512;
/// How many of the best matches have their real archive type checked during a search.
const MAX_FORMAT_CHECKS: usize = 3;
/// Flicker waits 60 seconds for a search, so leave plenty of room.
const FORMAT_CHECK_BUDGET: Duration = Duration::from_secs(20);

#[derive(Debug, Clone)]
pub struct FlickerConfig {
    pub bind: String,
    pub key: Option<String>,
    pub name: String,
}

impl Default for FlickerConfig {
    fn default() -> Self {
        Self {
            bind: DEFAULT_BIND.to_string(),
            key: None,
            name: "GetComics".to_string(),
        }
    }
}

pub struct OpenedComic {
    pub reader: Box<dyn Read + Send>,
    pub content_length: Option<usize>,
    pub content_type: &'static str,
    pub filename: String,
}

pub trait ComicSource: Send + Sync + 'static {
    fn search_comics(&self, query: &str) -> Result<Vec<(String, String)>>;
    fn open_comic(&self, post_url: &str, suggested_filename: &str) -> Result<OpenedComic>;
    /// Reads only the start of the file to learn its real type (`".cbz"` or `".cbr"`).
    fn check_format(&self, post_url: &str) -> Option<&'static str>;
}

impl ComicSource for Downloader {
    fn search_comics(&self, query: &str) -> Result<Vec<(String, String)>> {
        let q = utils::preprocess_search_query(query);
        self.search(&q, 1)
    }

    fn check_format(&self, post_url: &str) -> Option<&'static str> {
        for link in self.get_download_links(post_url).ok()? {
            // A search must not start a browser, so skip links that need one.
            let HttpLink::Direct(direct) = self.resolve_http(&link) else {
                continue;
            };
            if let Ok(mut resp) = self.open_download_stream(&direct)
                && let Ok(head) = read_head(&mut resp)
                && let Some((_, ext)) = sniff_comic_header(&head)
            {
                return Some(ext);
            }
        }
        None
    }

    fn open_comic(&self, post_url: &str, suggested_filename: &str) -> Result<OpenedComic> {
        let links = self.get_download_links(post_url)?;
        if links.is_empty() {
            return Err(anyhow!("No download links found on post"));
        }

        let mut last_err: Option<anyhow::Error> = None;
        for dlds in links {
            let direct = match self.resolve_dlds(&dlds) {
                Ok(Some(url)) => url,
                Ok(None) => continue,
                Err(e) => {
                    last_err = Some(e);
                    continue;
                }
            };

            match self.open_download_stream(&direct) {
                Ok(mut resp) => {
                    let total_len = resp.content_length().and_then(|n| usize::try_from(n).ok());
                    let prefix = match read_head(&mut resp) {
                        Ok(head) => head,
                        Err(e) => {
                            last_err = Some(e.into());
                            continue;
                        }
                    };

                    let Some((content_type, ext)) = sniff_comic_header(&prefix) else {
                        last_err = Some(anyhow!("Upstream returned non-comic content"));
                        continue;
                    };

                    let filename = replace_comic_ext(suggested_filename, ext);
                    let reader: Box<dyn Read + Send> = Box::new(Cursor::new(prefix).chain(resp));
                    return Ok(OpenedComic {
                        reader,
                        content_length: total_len,
                        content_type,
                        filename,
                    });
                }
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }

        Err(last_err.unwrap_or_else(|| anyhow!("Could not resolve a valid comic download")))
    }
}

/// Reads up to the first 68 bytes, enough to recognize an archive or a web page.
fn read_head(reader: &mut impl Read) -> std::io::Result<Vec<u8>> {
    let mut head = Vec::with_capacity(68);
    reader.take(68).read_to_end(&mut head)?;
    Ok(head)
}

#[derive(Debug, Clone)]
struct CachedOffer {
    post_url: String,
    suggested_filename: String,
}

#[derive(Default)]
struct OfferCache {
    map: HashMap<String, CachedOffer>,
    order: VecDeque<String>,
}

impl OfferCache {
    fn insert(&mut self, token: String, offer: CachedOffer) {
        if self.map.contains_key(&token) {
            self.map.insert(token, offer);
            return;
        }
        while self.order.len() >= MAX_CACHED_OFFERS {
            if let Some(old) = self.order.pop_front() {
                self.map.remove(&old);
            }
        }
        self.order.push_back(token.clone());
        self.map.insert(token, offer);
    }

    fn get(&self, token: &str) -> Option<CachedOffer> {
        self.map.get(token).cloned()
    }
}

#[derive(Deserialize)]
struct SearchRequest {
    #[serde(default)]
    title: String,
    #[serde(default)]
    #[allow(dead_code)]
    author: String,
    #[serde(default)]
    want: String,
    #[serde(default)]
    series: Option<String>,
    #[serde(default)]
    issue: Option<String>,
    #[serde(default)]
    year: Option<serde_json::Value>,
}

impl SearchRequest {
    fn year_str(&self) -> Option<String> {
        match self.year.as_ref()? {
            serde_json::Value::Number(n) => {
                let s = n.to_string();
                utils::is_valid_year(&s).then_some(s)
            }
            serde_json::Value::String(s) => {
                let t = s.trim();
                utils::is_valid_year(t).then(|| t.to_string())
            }
            _ => None,
        }
    }

    fn search_query(&self) -> Option<String> {
        let series = self
            .series
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let issue = self
            .issue
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(s) = series {
            return Some(match issue {
                Some(i) => format!("{s} {i}"),
                None => s.to_string(),
            });
        }
        let title = self.title.trim();
        (!title.is_empty()).then(|| title.to_string())
    }
}

#[derive(Serialize)]
struct SearchResponse {
    offers: Vec<FlickerOffer>,
}

/// `series`, `issue`, `volume` and `year` come only from the post itself, never from the
/// request: Flicker uses them as evidence that this copy is the one that was asked for.
#[derive(Serialize)]
struct FlickerOffer {
    title: String,
    /// Left out when the archive type could not be checked.
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<&'static str>,
    #[serde(flatten)]
    facts: ComicFacts,
    files: Vec<FlickerFile>,
}

#[derive(Serialize, Default)]
struct ComicFacts {
    #[serde(skip_serializing_if = "Option::is_none")]
    series: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    issue: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    volume: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    year: Option<u16>,
}

#[derive(Serialize)]
struct FlickerFile {
    name: String,
    url: String,
}

struct AppState<S: ComicSource> {
    source: S,
    config: FlickerConfig,
    cache: Mutex<OfferCache>,
    /// Real archive type by post address, learned from searches and downloads.
    formats: Mutex<HashMap<String, &'static str>>,
    next_id: AtomicU64,
}

impl<S: ComicSource> AppState<S> {
    fn new(source: S, config: FlickerConfig) -> Self {
        Self {
            source,
            config,
            cache: Mutex::new(OfferCache::default()),
            formats: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
        }
    }

    fn next_token(&self) -> String {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        format!("c{id}")
    }

    fn known_format(&self, post_url: &str) -> Option<&'static str> {
        self.formats.lock().ok()?.get(post_url).copied()
    }

    fn remember_format(&self, post_url: &str, ext: &'static str) {
        if let Ok(mut formats) = self.formats.lock() {
            if formats.len() >= MAX_CACHED_OFFERS {
                formats.clear();
            }
            formats.insert(post_url.to_string(), ext);
        }
    }

    /// Checks several posts at once. Those that miss the deadline stay unknown for now.
    fn check_formats(self: &Arc<Self>, post_urls: Vec<String>) {
        let (tx, rx) = mpsc::channel();
        let mut waiting = 0;
        for url in post_urls {
            if self.known_format(&url).is_some() {
                continue;
            }
            waiting += 1;
            let (state, tx) = (Arc::clone(self), tx.clone());
            std::thread::spawn(move || {
                if let Some(ext) = state.source.check_format(&url) {
                    state.remember_format(&url, ext);
                }
                let _ = tx.send(());
            });
        }
        let deadline = Instant::now() + FORMAT_CHECK_BUDGET;
        for _ in 0..waiting {
            let left = deadline.saturating_duration_since(Instant::now());
            if rx.recv_timeout(left).is_err() {
                break;
            }
        }
    }
}

/// Starts the Flicker custom source HTTP server and blocks until terminated.
pub fn serve(config: FlickerConfig) -> Result<()> {
    let dl = Downloader::new()?;
    let server = Server::http(&config.bind)
        .map_err(|e| anyhow!("Failed to bind Flicker connector on {}: {e}", config.bind))?;
    let actual_addr = server.server_addr();

    println!("Flicker custom source '{}' listening on http://{actual_addr}", config.name);
    if config.key.as_deref().is_some_and(|k| !k.is_empty()) {
        println!("Bearer key auth: enabled");
    } else {
        println!("Bearer key auth: disabled (local loopback use only)");
    }
    println!("\nIn Flicker -> Connections -> Add -> Your own source:");
    println!("  Address: http://{actual_addr}");
    println!("  Press Ctrl+C to stop.\n");

    serve_with_server(server, dl, config)
}

fn serve_with_server<S: ComicSource>(
    server: Server,
    source: S,
    config: FlickerConfig,
) -> Result<()> {
    let state = Arc::new(AppState::new(source, config));
    for request in server.incoming_requests() {
        let state = Arc::clone(&state);
        std::thread::spawn(move || {
            handle_request(request, &state);
        });
    }
    Ok(())
}

fn handle_request<S: ComicSource>(req: Request, state: &Arc<AppState<S>>) {
    if !is_authorized(&req, state.config.key.as_deref()) {
        let _ = respond_json(
            req,
            401,
            &serde_json::json!({ "error": "Unauthorized" }),
        );
        return;
    }

    let url_path = req.url().split('?').next().unwrap_or(req.url()).to_string();
    match (req.method(), url_path.as_str()) {
        (&Method::Get, "/hello") => {
            let _ = respond_json(req, 200, &serde_json::json!({ "name": state.config.name }));
        }
        (&Method::Post, "/search") => {
            handle_search(req, state);
        }
        (&Method::Get, path) if path.starts_with("/files/") => {
            let token = path.trim_start_matches("/files/");
            handle_file(req, state, token);
        }
        _ => {
            let _ = respond_json(req, 404, &serde_json::json!({ "error": "Not found" }));
        }
    }
}

fn handle_search<S: ComicSource>(mut req: Request, state: &Arc<AppState<S>>) {
    let mut body = Vec::new();
    let read_ok = req
        .as_reader()
        .take((MAX_SEARCH_BODY_BYTES + 1) as u64)
        .read_to_end(&mut body)
        .is_ok();
    if !read_ok || body.len() > MAX_SEARCH_BODY_BYTES {
        let _ = respond_json(req, 400, &serde_json::json!({ "error": "Invalid request body" }));
        return;
    }

    let query: SearchRequest = match serde_json::from_slice(&body) {
        Ok(q) => q,
        Err(_) => {
            let _ = respond_json(req, 400, &serde_json::json!({ "error": "Invalid JSON" }));
            return;
        }
    };

    let want = query.want.trim().to_ascii_lowercase();
    if want == "listen" {
        let _ = respond_json(req, 200, &SearchResponse { offers: Vec::new() });
        return;
    }
    let is_comic_want = want == "comic";
    if !want.is_empty() && want != "read" && !is_comic_want {
        let _ = respond_json(req, 400, &serde_json::json!({ "error": "Unsupported want value" }));
        return;
    }

    let Some(search_term) = query.search_query() else {
        let _ = respond_json(req, 400, &serde_json::json!({ "error": "Missing title or series" }));
        return;
    };

    let mut results = match state.source.search_comics(&search_term) {
        Ok(r) => r,
        Err(e) => {
            let _ = respond_json(
                req,
                502,
                &serde_json::json!({ "error": format!("Upstream search failed: {e}") }),
            );
            return;
        }
    };

    let req_series = query
        .series
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let req_issue = query
        .issue
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let req_year = query.year_str();

    if is_comic_want {
        // Flicker's comic validator expects single issues; drop packs and collected volumes.
        results.retain(|(post_title, _)| {
            utils::parse_volume_filename(post_title).is_none()
                && utils::parse_comic_filename_detailed(post_title, true).is_some()
        });

        // Rank exact (series, issue, year) matches first when Flicker supplies them.
        if let (Some(series), Some(issue)) = (req_series, req_issue) {
            results.sort_by_key(|(post_title, _)| {
                let exact_issue = is_requested_issue(post_title, series, issue);
                let year_match = req_year
                    .as_deref()
                    .is_some_and(|y| utils::extract_year(post_title).as_deref() == Some(y));
                (usize::from(!exact_issue), usize::from(!year_match))
            });
        }
    }

    results.truncate(MAX_OFFERS_PER_SEARCH);

    let to_check = results
        .iter()
        .filter(|(post_title, _)| match (is_comic_want, req_series, req_issue) {
            (true, Some(series), Some(issue)) => {
                is_requested_issue(post_title, series, issue)
            }
            _ => true,
        })
        .take(MAX_FORMAT_CHECKS)
        .map(|(_, post_url)| post_url.clone())
        .collect();
    state.check_formats(to_check);

    let mut offers = Vec::new();
    for (post_title, post_url) in results {
        let clean_title = utils::clean(&post_title);
        if clean_title.is_empty() {
            continue;
        }
        let format = state.known_format(&post_url);
        let ext = format.unwrap_or_else(|| guess_ext(&clean_title));
        let (title, suggested_filename, facts) = if is_comic_want {
            describe_issue(&clean_title, ext)
        } else {
            let name = suggested_comic_filename(&clean_title, ext);
            (clean_title, name, ComicFacts::default())
        };
        let token = state.next_token();
        if let Ok(mut cache) = state.cache.lock() {
            cache.insert(
                token.clone(),
                CachedOffer {
                    post_url,
                    suggested_filename: suggested_filename.clone(),
                },
            );
        }
        offers.push(FlickerOffer {
            title,
            format: format.map(|ext| ext.trim_start_matches('.')),
            facts,
            files: vec![FlickerFile {
                name: suggested_filename,
                url: format!("/files/{token}"),
            }],
        });
    }

    let _ = respond_json(req, 200, &SearchResponse { offers });
}

/// Validates bearer token in constant time when a key is configured.
fn is_authorized(req: &Request, expected_key: Option<&str>) -> bool {
    let Some(expected) = expected_key.filter(|k| !k.is_empty()) else {
        return true;
    };
    let expected_header = format!("Bearer {expected}");
    let Some(actual) = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Authorization"))
        .map(|h| h.value.as_str())
    else {
        return false;
    };
    constant_time_eq(actual.as_bytes(), expected_header.as_bytes())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn handle_file<S: ComicSource>(req: Request, state: &AppState<S>, token: &str) {
    if token.is_empty() || token.contains('/') || token.contains("..") {
        let _ = respond_json(req, 404, &serde_json::json!({ "error": "Not found" }));
        return;
    }

    let cached = state.cache.lock().ok().and_then(|c| c.get(token));
    let Some(offer) = cached else {
        let _ = respond_json(req, 404, &serde_json::json!({ "error": "Offer not found" }));
        return;
    };

    match state
        .source
        .open_comic(&offer.post_url, &offer.suggested_filename)
    {
        Ok(opened) => {
            // Flicker files the archive under the offered name, so a CBR offered as a CBZ
            // would be rejected after the whole download. Stop early; the next search is right.
            if let Some(ext) = comic_ext(&opened.filename)
                && comic_ext(&offer.suggested_filename) != Some(ext)
            {
                state.remember_format(&offer.post_url, ext);
                let _ = respond_json(
                    req,
                    502,
                    &serde_json::json!({
                        "error": format!("This copy is a {ext} file, not the type offered. Search again.")
                    }),
                );
                return;
            }
            let mut headers = Vec::new();
            if let Ok(ct) = Header::from_bytes("Content-Type", opened.content_type) {
                headers.push(ct);
            }
            let safe_name = opened.filename.replace(['"', '\r', '\n'], "");
            if let Ok(cd) = Header::from_bytes(
                "Content-Disposition",
                format!("attachment; filename=\"{safe_name}\""),
            ) {
                headers.push(cd);
            }
            let resp = Response::new(
                StatusCode(200),
                headers,
                opened.reader,
                opened.content_length,
                None,
            );
            let _ = req.respond(resp);
        }
        Err(e) => {
            let _ = respond_json(
                req,
                502,
                &serde_json::json!({ "error": format!("Upstream download failed: {e}") }),
            );
        }
    }
}

fn respond_json<T: Serialize>(req: Request, status: u16, payload: &T) -> Result<()> {
    let bytes = serde_json::to_vec(payload).context("JSON serialization failed")?;
    let ct = Header::from_bytes("Content-Type", "application/json")
        .map_err(|_| anyhow!("Invalid Content-Type header"))?;
    let resp = Response::from_data(bytes)
        .with_status_code(StatusCode(status))
        .with_header(ct);
    req.respond(resp).context("Failed to send HTTP response")
}

/// Also accepts a volume number after the series name (`Sky Vol. 3 #2` for `Sky`).
fn is_requested_issue(post_title: &str, series: &str, issue: &str) -> bool {
    utils::match_title_to_issue(post_title, series, issue, true)
        || utils::parse_comic_filename_detailed(post_title, true).is_some_and(|p| {
            let (name, volume) = utils::split_series_volume(&p.series);
            volume.is_some()
                && utils::normalize_comic_name(&name) == utils::normalize_comic_name(series)
                && p.issue == utils::normalize_issue(issue)
        })
}

fn comic_ext(filename: &str) -> Option<&'static str> {
    let lower = filename.to_lowercase();
    [".cbz", ".cbr"].into_iter().find(|ext| lower.ends_with(ext))
}

/// Used only when the archive itself could not be checked.
fn guess_ext(post_title: &str) -> &'static str {
    if post_title.to_lowercase().contains(".cbr") {
        ".cbr"
    } else {
        ".cbz"
    }
}

/// Returns the title, file name and facts of a single issue, using only the post title.
///
/// Flicker reads two different years in one name as a conflict, so a series start year goes
/// in `volume` and the title and file name keep only the year of the issue.
fn describe_issue(post_title: &str, ext: &str) -> (String, String, ComicFacts) {
    let Some(parsed) = utils::parse_comic_filename_detailed(post_title, true)
        .filter(|p| !p.series.is_empty())
    else {
        let name = suggested_comic_filename(post_title, ext);
        return (post_title.to_string(), name, ComicFacts::default());
    };
    let (series, volume) = utils::split_series_volume(&parsed.series);
    let year = parsed.year.as_deref();
    let name = utils::format_comic_name(&parsed.series, None, &parsed.issue, year, ext);
    let title = if parsed.series_start_year.is_some() {
        name.trim_end_matches(ext).to_string()
    } else {
        post_title.to_string()
    };
    let facts = ComicFacts {
        series: Some(series),
        issue: Some(parsed.issue),
        volume: volume.or(parsed.series_start_year),
        year: year.and_then(|y| y.parse().ok()),
    };
    (title, name, facts)
}

/// Formats a GetComics post title into a Robin-friendly filename ending in `ext`.
pub fn suggested_comic_filename(post_title: &str, ext: &str) -> String {
    if let Some((series, vol, subtitle, year)) = utils::parse_volume_filename(post_title) {
        let yr = if utils::is_valid_year(&year) {
            year.as_str()
        } else {
            "Unknown"
        };
        return utils::format_volume_name(&series, &vol, &subtitle, yr, ext);
    }

    if let Some(parsed) = utils::parse_comic_filename_detailed(post_title, false)
        && !parsed.series.is_empty()
    {
        let start = parsed.series_start_year.as_deref();
        let year = parsed.year.as_deref();
        return utils::format_comic_name(&parsed.series, start, &parsed.issue, year, ext);
    }

    let base = utils::sanitize_filename_component(post_title);
    let stem = if base.is_empty() {
        "comic".to_string()
    } else {
        base
    };
    format!("{stem}{ext}")
}

/// Sniffs leading archive bytes to verify a real ZIP/CBZ or RAR/CBR file (rejecting HTML pages).
pub fn sniff_comic_header(head: &[u8]) -> Option<(&'static str, &'static str)> {
    if head.is_empty() {
        return None;
    }
    let text = String::from_utf8_lossy(head).trim_start().to_lowercase();
    if text.starts_with("<!doctype html") || text.starts_with("<html") {
        return None;
    }
    if head.starts_with(b"PK\x03\x04") {
        return Some(("application/vnd.comicbook+zip", ".cbz"));
    }
    if head.starts_with(b"Rar!") {
        return Some(("application/vnd.comicbook-rar", ".cbr"));
    }
    None
}

fn replace_comic_ext(filename: &str, ext: &str) -> String {
    let lower = filename.to_lowercase();
    if lower.ends_with(".cbz") || lower.ends_with(".cbr") {
        format!("{}{ext}", &filename[..filename.len() - 4])
    } else {
        format!("{filename}{ext}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    struct MockSource {
        results: Result<Vec<(String, String)>, String>,
        payload: Vec<u8>,
    }

    const CBR: &[u8] = b"Rar!\x1a\x07\x01\x00pages";

    /// A source whose files cannot be checked during a search.
    struct Unchecked(MockSource);

    impl ComicSource for Unchecked {
        fn search_comics(&self, query: &str) -> Result<Vec<(String, String)>> {
            self.0.search_comics(query)
        }
        fn open_comic(&self, post_url: &str, name: &str) -> Result<OpenedComic> {
            self.0.open_comic(post_url, name)
        }
        fn check_format(&self, _post_url: &str) -> Option<&'static str> {
            None
        }
    }

    fn posts(titles: &[&str]) -> Result<Vec<(String, String)>, String> {
        Ok(titles
            .iter()
            .enumerate()
            .map(|(i, t)| (t.to_string(), format!("https://getcomics.org/post-{i}/")))
            .collect())
    }

    fn comic_offers(base: &str, mut wish: Value) -> Vec<Value> {
        wish["want"] = "comic".into();
        let resp: Value = reqwest::blocking::Client::new()
            .post(format!("{base}/search"))
            .json(&wish)
            .send()
            .unwrap()
            .json()
            .unwrap();
        resp["offers"].as_array().unwrap().clone()
    }

    #[test]
    fn test_cbr_is_offered_and_delivered_as_cbr() {
        let base = start_test_server(
            MockSource { results: posts(&["Sky #2 (2021)"]), payload: CBR.to_vec() },
            None,
        );
        let offers = comic_offers(&base, serde_json::json!({"series":"Sky","issue":"2"}));
        assert_eq!(offers[0]["format"], "cbr");
        assert_eq!(offers[0]["files"][0]["name"], "Sky #002 (2021).cbr");
        let url = offers[0]["files"][0]["url"].as_str().unwrap();
        let file = reqwest::blocking::get(format!("{base}{url}")).unwrap();
        assert_eq!(file.status().as_u16(), 200);
        assert_eq!(file.bytes().unwrap().as_ref(), CBR);
    }

    #[test]
    fn test_wrong_guess_stops_before_download_and_next_search_is_right() {
        let base = start_test_server(
            Unchecked(MockSource { results: posts(&["Sky #2 (2021)"]), payload: CBR.to_vec() }),
            None,
        );
        let wish = serde_json::json!({"series":"Sky","issue":"2"});
        let first = comic_offers(&base, wish.clone());
        assert!(first[0]["format"].is_null());
        let url = first[0]["files"][0]["url"].as_str().unwrap();
        let file = reqwest::blocking::get(format!("{base}{url}")).unwrap();
        assert_eq!(file.status().as_u16(), 502);

        let second = comic_offers(&base, wish);
        assert_eq!(second[0]["format"], "cbr");
        let url = second[0]["files"][0]["url"].as_str().unwrap();
        let file = reqwest::blocking::get(format!("{base}{url}")).unwrap();
        assert_eq!(file.status().as_u16(), 200);
    }

    #[test]
    fn test_facts_come_from_the_post_and_not_the_wish() {
        let base = start_test_server(
            MockSource {
                results: posts(&[
                    "Doctor Strange #9 (2026)",
                    "Doctor Strange #9",
                    "Doctor Strange Vol. 4 #9 (2019)",
                    "Doctor Strange (2018) #9 (2019)",
                    "Doctor Strange Epic Collection Vol. 9 – The Vampiric Verses (2021)",
                ]),
                payload: b"PK\x03\x04comic".to_vec(),
            },
            None,
        );
        let offers = comic_offers(
            &base,
            serde_json::json!({"series":"Doctor Strange","issue":"9","volume":"2018","year":2018}),
        );
        let seen: Vec<_> = offers
            .iter()
            .map(|o| (o["files"][0]["name"].as_str().unwrap(), &o["volume"], &o["year"]))
            .collect();
        assert_eq!(
            seen,
            [
                ("Doctor Strange #009 (2026).cbz", &Value::Null, &Value::from(2026)),
                ("Doctor Strange #009.cbz", &Value::Null, &Value::Null),
                ("Doctor Strange Vol. 4 #009 (2019).cbz", &Value::from("4"), &Value::from(2019)),
                ("Doctor Strange #009 (2019).cbz", &Value::from("2018"), &Value::from(2019)),
            ]
        );
        assert!(offers.iter().all(|o| o["series"] == "Doctor Strange" && o["issue"] == "9"));
        assert_eq!(offers[3]["title"], "Doctor Strange #009 (2019)");
    }

    impl ComicSource for MockSource {
        fn search_comics(&self, _query: &str) -> Result<Vec<(String, String)>> {
            match &self.results {
                Ok(r) => Ok(r.clone()),
                Err(e) => Err(anyhow!("{e}")),
            }
        }

        fn open_comic(&self, _post_url: &str, suggested_filename: &str) -> Result<OpenedComic> {
            let (ct, ext) =
                sniff_comic_header(&self.payload).ok_or_else(|| anyhow!("invalid comic"))?;
            Ok(OpenedComic {
                reader: Box::new(Cursor::new(self.payload.clone())),
                content_length: Some(self.payload.len()),
                content_type: ct,
                filename: replace_comic_ext(suggested_filename, ext),
            })
        }

        fn check_format(&self, _post_url: &str) -> Option<&'static str> {
            sniff_comic_header(&self.payload).map(|(_, ext)| ext)
        }
    }

    fn start_test_server(source: impl ComicSource, key: Option<&str>) -> String {
        let server = Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_string();
        let cfg = FlickerConfig {
            bind: addr.clone(),
            key: key.map(str::to_string),
            name: "GetComics".to_string(),
        };
        std::thread::spawn(move || {
            let _ = serve_with_server(server, source, cfg);
        });
        format!("http://{addr}")
    }

    #[test]
    fn test_flicker_connector_hello_search_download_and_auth() {
        let mut fake_cbz = b"PK\x03\x04".to_vec();
        fake_cbz.extend_from_slice(b"comic-page-bytes");
        let base = start_test_server(
            MockSource {
                results: Ok(vec![(
                    "Ultimate Spider-Man #1 (2024)".to_string(),
                    "https://getcomics.org/marvel/ultimate-spider-man-1/".to_string(),
                )]),
                payload: fake_cbz.clone(),
            },
            Some("secret-token"),
        );

        let client = reqwest::blocking::Client::new();

        // Missing auth -> 401
        let unauth = client.get(format!("{base}/hello")).send().unwrap();
        assert_eq!(unauth.status().as_u16(), 401);

        // Authorized /hello -> 200 {"name": "GetComics"}
        let hello: Value = client
            .get(format!("{base}/hello"))
            .header("Authorization", "Bearer secret-token")
            .send()
            .unwrap()
            .json()
            .unwrap();
        assert_eq!(hello["name"], "GetComics");

        // want: "listen" -> empty offers
        let listen: Value = client
            .post(format!("{base}/search"))
            .header("Authorization", "Bearer secret-token")
            .json(&serde_json::json!({"title": "Ultimate Spider-Man", "author": "", "want": "listen"}))
            .send()
            .unwrap()
            .json()
            .unwrap();
        assert_eq!(listen["offers"].as_array().unwrap().len(), 0);

        // want: "read" -> returns Robin-friendly offer with relative /files/<token>
        let search: Value = client
            .post(format!("{base}/search"))
            .header("Authorization", "Bearer secret-token")
            .json(&serde_json::json!({"title": "Ultimate Spider-Man", "author": "", "want": "read"}))
            .send()
            .unwrap()
            .json()
            .unwrap();
        let offers = search["offers"].as_array().unwrap();
        assert_eq!(offers.len(), 1);
        assert_eq!(offers[0]["format"], "cbz");
        let file = &offers[0]["files"][0];
        assert_eq!(file["name"], "Ultimate Spider-Man #001 (2024).cbz");
        let rel_url = file["url"].as_str().unwrap();
        assert!(rel_url.starts_with("/files/"));

        // Fetch file bytes via /files/<token>
        let dl = client
            .get(format!("{base}{rel_url}"))
            .header("Authorization", "Bearer secret-token")
            .send()
            .unwrap();
        assert_eq!(dl.status().as_u16(), 200);
        assert_eq!(
            dl.headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok()),
            Some("application/vnd.comicbook+zip")
        );
        assert_eq!(dl.bytes().unwrap().as_ref(), fake_cbz.as_slice());

        // Unknown file token -> 404
        let missing = client
            .get(format!("{base}/files/does-not-exist"))
            .header("Authorization", "Bearer secret-token")
            .send()
            .unwrap();
        assert_eq!(missing.status().as_u16(), 404);
    }

    #[test]
    fn test_flicker_connector_upstream_failure_returns_502() {
        let base = start_test_server(
            MockSource {
                results: Err("upstream timeout".to_string()),
                payload: Vec::new(),
            },
            None,
        );
        let client = reqwest::blocking::Client::new();
        let resp = client
            .post(format!("{base}/search"))
            .json(&serde_json::json!({"title": "Batman", "author": "", "want": "read"}))
            .send()
            .unwrap();
        assert_eq!(resp.status().as_u16(), 502);
    }

    #[test]
    fn test_flicker_connector_comic_want_filters_packs_and_ranks_exact_issue() {
        let base = start_test_server(
            MockSource {
                results: Ok(vec![
                    (
                        "Sky #1-5 (2021)".to_string(),
                        "https://getcomics.org/other/sky-pack/".to_string(),
                    ),
                    (
                        "Sky #3 (2021)".to_string(),
                        "https://getcomics.org/other/sky-3/".to_string(),
                    ),
                    (
                        "Sky #2 (2021)".to_string(),
                        "https://getcomics.org/other/sky-2/".to_string(),
                    ),
                ]),
                payload: b"PK\x03\x04comic".to_vec(),
            },
            None,
        );
        let client = reqwest::blocking::Client::new();
        let resp: Value = client
            .post(format!("{base}/search"))
            .json(&serde_json::json!({
                "want": "comic",
                "series": "Sky",
                "issue": "2",
                "volume": "2020",
                "year": 2021,
                "title": "Sky #2"
            }))
            .send()
            .unwrap()
            .json()
            .unwrap();
        let offers = resp["offers"].as_array().unwrap();
        // Pack filtered out; exact issue #2 ranked first, without the wish's volume.
        assert_eq!(offers.len(), 2);
        assert_eq!(offers[0]["title"], "Sky #2 (2021)");
        assert_eq!(offers[0]["files"][0]["name"], "Sky #002 (2021).cbz");
    }

    #[test]
    fn test_sniff_comic_header_rejects_html() {
        assert_eq!(
            sniff_comic_header(b"PK\x03\x04abc"),
            Some(("application/vnd.comicbook+zip", ".cbz"))
        );
        assert_eq!(
            sniff_comic_header(b"Rar!\x1a\x07\x01\x00"),
            Some(("application/vnd.comicbook-rar", ".cbr"))
        );
        assert_eq!(sniff_comic_header(b"<!DOCTYPE html><html>"), None);
        assert_eq!(sniff_comic_header(b""), None);
    }
}
