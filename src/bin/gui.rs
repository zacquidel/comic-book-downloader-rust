#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use comic_book_downloader::downloader::Downloader;
use comic_book_downloader::index::{
    FileIndexes, extract_raw_filename, is_comic_ext, rename_downloaded_file,
};
use comic_book_downloader::series::{SeriesRun, group_series, year_window_for_issue};
use comic_book_downloader::utils::{self, Config};
use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, ProgressBar, RichText, ScrollArea,
    Stroke, Vec2,
};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;

// Palette
const BG_APP: Color32 = Color32::from_rgb(16, 18, 24);
const BG_PANEL: Color32 = Color32::from_rgb(23, 26, 35);
const BG_CARD: Color32 = Color32::from_rgb(30, 34, 46);
const BG_CARD_SELECTED: Color32 = Color32::from_rgb(44, 39, 52);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(46, 52, 68);
const ACCENT: Color32 = Color32::from_rgb(249, 115, 58);
const ACCENT_SOFT: Color32 = Color32::from_rgb(70, 38, 26);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(236, 240, 248);
const TEXT_MUTED: Color32 = Color32::from_rgb(148, 158, 178);
const COLOR_OK: Color32 = Color32::from_rgb(74, 222, 128);
const COLOR_WARN: Color32 = Color32::from_rgb(250, 204, 21);
const COLOR_ERR: Color32 = Color32::from_rgb(248, 113, 113);
const COLOR_INFO: Color32 = Color32::from_rgb(96, 165, 250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    SearchComic,
    SearchSeries,
    Library,
    Settings,
}

#[derive(Debug, Clone, Copy)]
enum LogLevel {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
struct LogEntry {
    level: LogLevel,
    message: String,
}

#[derive(Debug, Clone)]
struct LibraryItem {
    path: PathBuf,
    filename: String,
    size_bytes: u64,
    summary: String,
    can_rename: bool,
    suggested_name: Option<String>,
}

#[derive(Debug, Clone)]
struct FailedItem {
    label: String,
    post_url: String,
    mirror_url: Option<String>,
}

#[derive(Debug)]
enum GuiEvent {
    ComicSearchDone {
        query: String,
        page: u32,
        results: Result<Vec<(String, String)>, String>,
    },
    SeriesScanDone {
        query: String,
        append: bool,
        scanned_pages: u32,
        has_more: bool,
        new_items: Result<Vec<(String, String)>, String>,
    },
    Status {
        label: String,
        indeterminate: bool,
    },
    Progress {
        filename: String,
        downloaded: u64,
        total: u64,
        speed_mb: f64,
        eta_secs: u64,
    },
    Log {
        level: LogLevel,
        message: String,
    },
    LibraryUpdated {
        refresh: bool,
    },
    FailedItem(FailedItem),
    JobFinished {
        summary: String,
        ok: bool,
    },
}

struct ActiveStatus {
    title: String,
    detail: String,
    progress: Option<f32>,
    indeterminate: bool,
    running: bool,
    ok: Option<bool>,
}

struct ComicApp {
    downloader: Option<Downloader>,
    config: Config,
    tab: Tab,

    // Single comic search state
    comic_query: String,
    comic_last_query: String,
    comic_page: u32,
    comic_results: Vec<(String, String)>,
    comic_searching: bool,

    // Series search state
    series_query: String,
    series_last_query: String,
    series_collected: Vec<(String, String)>,
    series_seen_urls: HashSet<String>,
    series_scanned_pages: u32,
    series_has_more: bool,
    series_groups: Vec<SeriesRun>,
    series_selected: Option<usize>,
    series_range_start: String,
    series_range_end: String,
    series_searching: bool,

    // Library state
    library_items: Vec<LibraryItem>,

    // Background job state
    rx: mpsc::Receiver<GuiEvent>,
    tx: mpsc::Sender<GuiEvent>,
    cancel_flag: Option<Arc<AtomicBool>>,
    active_status: ActiveStatus,
    failed_items: Vec<FailedItem>,
    logs: Vec<LogEntry>,
    show_logs: bool,
}

impl ComicApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_theme(&cc.egui_ctx);

        let config = utils::load_config();
        let _ = fs::create_dir_all(&config.download_dir);

        let (tx, rx) = mpsc::channel();
        let downloader = match Downloader::new() {
            Ok(d) => Some(d),
            Err(e) => {
                let _ = tx.send(GuiEvent::Log {
                    level: LogLevel::Error,
                    message: format!("HTTP client initialization failed: {e}"),
                });
                None
            }
        };

        let mut app = Self {
            downloader,
            config,
            tab: Tab::SearchComic,

            comic_query: String::new(),
            comic_last_query: String::new(),
            comic_page: 1,
            comic_results: Vec::new(),
            comic_searching: false,

            series_query: String::new(),
            series_last_query: String::new(),
            series_collected: Vec::new(),
            series_seen_urls: HashSet::new(),
            series_scanned_pages: 0,
            series_has_more: false,
            series_groups: Vec::new(),
            series_selected: None,
            series_range_start: "1".to_string(),
            series_range_end: "1".to_string(),
            series_searching: false,

            library_items: Vec::new(),

            rx,
            tx,
            cancel_flag: None,
            active_status: ActiveStatus {
                title: "Idle".to_string(),
                detail: "Ready to search GetComics.org".to_string(),
                progress: None,
                indeterminate: false,
                running: false,
                ok: None,
            },
            failed_items: Vec::new(),
            logs: Vec::new(),
            show_logs: true,
        };

        app.refresh_library();
        app
    }

    fn is_busy(&self) -> bool {
        self.active_status.running
    }

    fn download_dir(&self) -> PathBuf {
        PathBuf::from(&self.config.download_dir)
    }

    fn save_config(&self) {
        utils::save_config(&self.config);
    }

    fn push_log(&mut self, level: LogLevel, message: String) {
        self.logs.push(LogEntry { level, message });
        if self.logs.len() > 200 {
            let overflow = self.logs.len() - 200;
            self.logs.drain(0..overflow);
        }
    }

    fn refresh_library(&mut self) {
        let dir = self.download_dir();
        let mut items = Vec::new();
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() || !is_comic_ext(&path) {
                    continue;
                }
                let Some(filename) = path.file_name().and_then(|s| s.to_str()).map(String::from)
                else {
                    continue;
                };
                let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
                let (summary, suggested_name) = describe_library_file(&filename, &path, self.config.ignore_packs);
                let can_rename = suggested_name
                    .as_deref()
                    .is_some_and(|s| s != filename);
                items.push(LibraryItem {
                    path,
                    filename,
                    size_bytes,
                    summary,
                    can_rename,
                    suggested_name,
                });
            }
        }
        items.sort_by(|a, b| a.filename.to_lowercase().cmp(&b.filename.to_lowercase()));
        self.library_items = items;
    }

    fn start_comic_search(&mut self, ctx: &egui::Context, page: u32) {
        let raw = self.comic_query.trim();
        if raw.is_empty() || self.comic_searching {
            return;
        }
        let Some(dl) = self.downloader.clone() else {
            self.push_log(LogLevel::Error, "HTTP client is not initialized.".to_string());
            return;
        };
        let query = utils::preprocess_search_query(raw);
        self.comic_last_query = query.clone();
        self.comic_page = page;
        self.comic_searching = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        thread::spawn(move || {
            let results = dl.search(&query, page).map_err(|e| e.to_string());
            let _ = tx.send(GuiEvent::ComicSearchDone {
                query,
                page,
                results,
            });
            ctx.request_repaint();
        });
    }

    fn start_series_scan(&mut self, ctx: &egui::Context, append: bool) {
        let raw = if append {
            self.series_last_query.trim()
        } else {
            self.series_query.trim()
        };
        if raw.is_empty() || self.series_searching {
            return;
        }
        let Some(dl) = self.downloader.clone() else {
            self.push_log(LogLevel::Error, "HTTP client is not initialized.".to_string());
            return;
        };

        let query = if append {
            raw.to_string()
        } else {
            self.series_collected.clear();
            self.series_seen_urls.clear();
            self.series_groups.clear();
            self.series_selected = None;
            self.series_scanned_pages = 0;
            self.series_has_more = true;
            let q = utils::preprocess_search_query(raw);
            self.series_last_query = q.clone();
            q
        };

        let start_page = if append {
            self.series_scanned_pages + 1
        } else {
            1
        };
        let end_page = start_page + 5;
        self.series_searching = true;

        let tx = self.tx.clone();
        let ctx = ctx.clone();

        thread::spawn(move || {
            let mut collected = Vec::new();
            let mut scanned = start_page.saturating_sub(1);
            let mut has_more = true;
            let mut err_msg: Option<String> = None;

            for page in start_page..=end_page {
                match dl.search(&query, page) {
                    Ok(results) => {
                        if results.is_empty() {
                            has_more = false;
                            break;
                        }
                        let len = results.len();
                        collected.extend(results);
                        scanned = page;
                        if len < 10 {
                            has_more = false;
                            break;
                        }
                    }
                    Err(e) => {
                        err_msg = Some(e.to_string());
                        break;
                    }
                }
            }

            let new_items = match err_msg {
                Some(e) if collected.is_empty() => Err(e),
                _ => Ok(collected),
            };
            let _ = tx.send(GuiEvent::SeriesScanDone {
                query,
                append,
                scanned_pages: scanned,
                has_more,
                new_items,
            });
            ctx.request_repaint();
        });
    }

    fn start_single_download(&mut self, ctx: &egui::Context, title: String, post_url: String) {
        if self.is_busy() {
            return;
        }
        let Some(dl) = self.downloader.clone() else {
            self.push_log(LogLevel::Error, "HTTP client is not initialized.".to_string());
            return;
        };

        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel_flag = Some(cancel.clone());
        self.failed_items.clear();
        self.active_status = ActiveStatus {
            title: title.clone(),
            detail: "Fetching download mirrors...".to_string(),
            progress: None,
            indeterminate: true,
            running: true,
            ok: None,
        };
        self.push_log(LogLevel::Info, format!("Starting download: {title}"));

        let download_dir = self.download_dir();
        let auto_rename = self.config.auto_rename;
        let ignore_packs = self.config.ignore_packs;
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        thread::spawn(move || {
            let emit = |ev: GuiEvent| {
                let _ = tx.send(ev);
                ctx.request_repaint();
            };

            let mut indexes = FileIndexes::build(&download_dir);
            let dlds_list = match dl.get_download_links(&post_url) {
                Ok(l) => l,
                Err(e) => {
                    emit(GuiEvent::Log {
                        level: LogLevel::Error,
                        message: format!("Failed to fetch post links: {e}"),
                    });
                    emit(GuiEvent::JobFinished {
                        summary: "Failed to fetch download links.".to_string(),
                        ok: false,
                    });
                    return;
                }
            };
            if dlds_list.is_empty() {
                emit(GuiEvent::Log {
                    level: LogLevel::Warning,
                    message: format!("No download links found for '{title}'."),
                });
                emit(GuiEvent::JobFinished {
                    summary: "No download links found.".to_string(),
                    ok: false,
                });
                return;
            }

            let fallback_mirror = dlds_list.last().cloned();
            let total_mirrors = dlds_list.len();
            let mut last_err: Option<String> = None;

            for (idx, dlds) in dlds_list.into_iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    emit(GuiEvent::JobFinished {
                        summary: "Cancelled.".to_string(),
                        ok: false,
                    });
                    return;
                }

                emit(GuiEvent::Status {
                    label: format!("Resolving mirror {}/{total_mirrors}...", idx + 1),
                    indeterminate: true,
                });

                let url = match dl.resolve_dlds(&dlds) {
                    Ok(Some(url)) => url,
                    Ok(None) => {
                        last_err = Some("Mirror returned no downloadable file".to_string());
                        continue;
                    }
                    Err(e) => {
                        log_error_to_file(&e);
                        let msg = utils::sanitize_text(&e.to_string());
                        emit(GuiEvent::Log {
                            level: LogLevel::Warning,
                            message: format!("Mirror {}/{total_mirrors} resolve failed: {msg}", idx + 1),
                        });
                        last_err = Some(msg);
                        continue;
                    }
                };

                let raw_filename = extract_raw_filename(&url);
                let (parsed_comic, parsed_issue, mut parsed_year) =
                    match utils::parse_comic_filename(&raw_filename, ignore_packs) {
                        Some((c, i, y)) => (Some(c), Some(i), y),
                        None => (None, None, "Unknown".to_string()),
                    };
                if parsed_year == "Unknown" {
                    parsed_year =
                        utils::extract_year(&title).unwrap_or_else(|| "Unknown".to_string());
                }

                if let Some(existing) = indexes.find_existing(
                    &download_dir,
                    Some(&raw_filename),
                    parsed_comic.as_deref(),
                    parsed_issue.as_deref(),
                    Some(&parsed_year),
                    None,
                ) {
                    let name = existing
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("existing file");
                    emit(GuiEvent::Log {
                        level: LogLevel::Warning,
                        message: format!("Already downloaded: {name}"),
                    });
                    emit(GuiEvent::JobFinished {
                        summary: format!("Skipped (already exists): {name}"),
                        ok: true,
                    });
                    return;
                }

                let tx_prog = tx.clone();
                let ctx_prog = ctx.clone();
                let res = dl.download_with_progress(&url, &download_dir, Some(&cancel), |p| {
                    let _ = tx_prog.send(GuiEvent::Progress {
                        filename: p.filename.clone(),
                        downloaded: p.downloaded,
                        total: p.total,
                        speed_mb: p.speed_mb,
                        eta_secs: p.eta_secs,
                    });
                    ctx_prog.request_repaint();
                });

                match res {
                    Ok(mut path) => {
                        indexes.add_file(&path);
                        if auto_rename {
                            let fallback_year = utils::extract_year(&title);
                            path = rename_downloaded_file(
                                &mut indexes,
                                &download_dir,
                                &path,
                                None,
                                fallback_year.as_deref(),
                                ignore_packs,
                                None,
                            );
                        }
                        let saved = path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("file")
                            .to_string();
                        emit(GuiEvent::LibraryUpdated { refresh: true });
                        emit(GuiEvent::Log {
                            level: LogLevel::Success,
                            message: format!("Saved: {saved}"),
                        });
                        emit(GuiEvent::JobFinished {
                            summary: format!("Downloaded: {saved}"),
                            ok: true,
                        });
                        return;
                    }
                    Err(e) => {
                        let msg = format!("{e:#}");
                        if msg.contains("cancelled") {
                            emit(GuiEvent::Log {
                                level: LogLevel::Warning,
                                message: msg.clone(),
                            });
                            emit(GuiEvent::JobFinished {
                                summary: msg,
                                ok: false,
                            });
                            return;
                        }
                        emit(GuiEvent::Log {
                            level: LogLevel::Warning,
                            message: format!(
                                "Mirror {}/{total_mirrors} failed ({msg}), trying next...",
                                idx + 1
                            ),
                        });
                        last_err = Some(msg);
                    }
                }
            }

            let summary = last_err.unwrap_or_else(|| "All mirrors failed.".to_string());
            emit(GuiEvent::FailedItem(FailedItem {
                label: title.clone(),
                post_url: post_url.clone(),
                mirror_url: fallback_mirror,
            }));
            emit(GuiEvent::Log {
                level: LogLevel::Error,
                message: format!("Failed downloading '{title}': {summary}"),
            });
            emit(GuiEvent::JobFinished {
                summary,
                ok: false,
            });
        });
    }

    fn start_series_download(&mut self, ctx: &egui::Context, series: SeriesRun, start: i64, end: i64) {
        if self.is_busy() {
            return;
        }
        let Some(dl) = self.downloader.clone() else {
            self.push_log(LogLevel::Error, "HTTP client is not initialized.".to_string());
            return;
        };

        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel_flag = Some(cancel.clone());
        self.failed_items.clear();
        let comic = series.name.clone();
        self.active_status = ActiveStatus {
            title: format!("{comic} (#{start}-#{end})"),
            detail: "Preparing series download...".to_string(),
            progress: None,
            indeterminate: true,
            running: true,
            ok: None,
        };
        self.push_log(
            LogLevel::Info,
            format!("Starting series download: {comic} #{start}-#{end}"),
        );

        let download_dir = self.download_dir();
        let auto_rename = self.config.auto_rename;
        let ignore_packs = self.config.ignore_packs;
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        thread::spawn(move || {
            let emit = |ev: GuiEvent| {
                let _ = tx.send(ev);
                ctx.request_repaint();
            };

            let mut indexes = FileIndexes::build(&download_dir);
            let mut last_year = series
                .end_year
                .or(series.start_year)
                .map(|y| y.to_string());
            let mut downloaded_count = 0usize;
            let mut skipped_count = 0usize;
            let mut missing_count = 0usize;

            for issue in start..=end {
                if cancel.load(Ordering::Relaxed) {
                    emit(GuiEvent::Log {
                        level: LogLevel::Warning,
                        message: "Series download cancelled.".to_string(),
                    });
                    emit(GuiEvent::JobFinished {
                        summary: format!(
                            "Cancelled ({downloaded_count} downloaded, {skipped_count} skipped)."
                        ),
                        ok: false,
                    });
                    return;
                }

                let issue_str = issue.to_string();
                let issue_y = series.issues.get(&issue).copied().flatten();
                let issue_year = issue_y.map(|y| y.to_string());
                let year_window = year_window_for_issue(&series, issue);

                if let Some(existing) = indexes.find_existing(
                    &download_dir,
                    None,
                    Some(&comic),
                    Some(&issue_str),
                    issue_year.as_deref(),
                    year_window,
                ) {
                    let name = existing
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("existing");
                    skipped_count += 1;
                    emit(GuiEvent::Log {
                        level: LogLevel::Warning,
                        message: format!("Issue #{issue} skipped (found {name})"),
                    });
                    continue;
                }

                emit(GuiEvent::Status {
                    label: format!("Searching & resolving issue #{issue}..."),
                    indeterminate: true,
                });

                let mut post = series.urls.get(&issue).cloned();
                if post.is_none() {
                    let q = format!("{comic} #{issue}");
                    for page in 1..=5 {
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let results = dl.search(&q, page).unwrap_or_default();
                        post = utils::find_exact_issue(
                            &results,
                            &comic,
                            &issue_str,
                            ignore_packs,
                            issue_year.as_deref(),
                            year_window,
                        );
                        if post.is_some() {
                            break;
                        }
                    }
                }

                let Some(post_url) = post else {
                    missing_count += 1;
                    emit(GuiEvent::Log {
                        level: LogLevel::Warning,
                        message: format!("Issue #{issue} not found."),
                    });
                    continue;
                };

                let dlds_list = dl.get_download_links(&post_url).unwrap_or_default();
                let fallback_mirror = dlds_list.last().cloned();
                let total_mirrors = dlds_list.len();
                let mut issue_done = false;
                let mut last_err: Option<String> = None;

                for (idx, dlds) in dlds_list.into_iter().enumerate() {
                    if cancel.load(Ordering::Relaxed) {
                        emit(GuiEvent::JobFinished {
                            summary: format!(
                                "Cancelled ({downloaded_count} downloaded, {skipped_count} skipped)."
                            ),
                            ok: false,
                        });
                        return;
                    }

                    emit(GuiEvent::Status {
                        label: format!(
                            "Issue #{issue}: resolving mirror {}/{total_mirrors}...",
                            idx + 1
                        ),
                        indeterminate: true,
                    });

                    let url = match dl.resolve_dlds(&dlds) {
                        Ok(Some(u)) => u,
                        Ok(None) => {
                            last_err = Some("mirror unavailable".to_string());
                            continue;
                        }
                        Err(e) => {
                            log_error_to_file(&e);
                            last_err = Some(utils::sanitize_text(&e.to_string()));
                            continue;
                        }
                    };

                    let raw_filename = extract_raw_filename(&url);
                    let (parsed_comic, parsed_issue, parsed_year) =
                        match utils::parse_comic_filename(&raw_filename, ignore_packs) {
                            Some((c, i, y)) => (Some(c), Some(i), y),
                            None => (None, None, "Unknown".to_string()),
                        };
                    let check_year = if parsed_year != "Unknown" {
                        Some(parsed_year.as_str())
                    } else {
                        issue_year.as_deref()
                    };

                    if let Some(existing) = indexes.find_existing(
                        &download_dir,
                        Some(&raw_filename),
                        parsed_comic.as_deref(),
                        parsed_issue.as_deref(),
                        check_year,
                        year_window,
                    ) {
                        let name = existing
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("existing");
                        skipped_count += 1;
                        emit(GuiEvent::Log {
                            level: LogLevel::Warning,
                            message: format!("Issue #{issue} skipped (found {name})"),
                        });
                        issue_done = true;
                        break;
                    }

                    let tx_prog = tx.clone();
                    let ctx_prog = ctx.clone();
                    let res = dl.download_with_progress(&url, &download_dir, Some(&cancel), |p| {
                        let _ = tx_prog.send(GuiEvent::Progress {
                            filename: format!("[#{issue}] {}", p.filename),
                            downloaded: p.downloaded,
                            total: p.total,
                            speed_mb: p.speed_mb,
                            eta_secs: p.eta_secs,
                        });
                        ctx_prog.request_repaint();
                    });

                    match res {
                        Ok(mut path) => {
                            indexes.add_file(&path);
                            if let Some(name) = path.file_name().and_then(|s| s.to_str())
                                && let Some(y) = utils::extract_year(name)
                            {
                                last_year = Some(y);
                            }
                            if auto_rename {
                                let start_year = series.start_year.map(|y| y.to_string());
                                path = rename_downloaded_file(
                                    &mut indexes,
                                    &download_dir,
                                    &path,
                                    start_year.as_deref(),
                                    last_year.as_deref(),
                                    ignore_packs,
                                    Some(&series.issues),
                                );
                            }
                            let saved = path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("file")
                                .to_string();
                            downloaded_count += 1;
                            emit(GuiEvent::LibraryUpdated { refresh: true });
                            emit(GuiEvent::Log {
                                level: LogLevel::Success,
                                message: format!("Saved issue #{issue}: {saved}"),
                            });
                            issue_done = true;
                            break;
                        }
                        Err(e) => {
                            let msg = format!("{e:#}");
                            if msg.contains("cancelled") {
                                emit(GuiEvent::JobFinished {
                                    summary: format!(
                                        "Cancelled ({downloaded_count} downloaded, {skipped_count} skipped)."
                                    ),
                                    ok: false,
                                });
                                return;
                            }
                            if idx + 1 < total_mirrors {
                                emit(GuiEvent::Log {
                                    level: LogLevel::Warning,
                                    message: format!(
                                        "Issue #{issue} mirror {}/{total_mirrors} failed ({msg}), trying next...",
                                        idx + 1
                                    ),
                                });
                            }
                            last_err = Some(msg);
                        }
                    }
                }

                if !issue_done {
                    missing_count += 1;
                    let reason = last_err.unwrap_or_else(|| "no working mirrors".to_string());
                    emit(GuiEvent::FailedItem(FailedItem {
                        label: format!("{comic} #{issue}"),
                        post_url: post_url.clone(),
                        mirror_url: fallback_mirror,
                    }));
                    emit(GuiEvent::Log {
                        level: LogLevel::Error,
                        message: format!("Issue #{issue} failed: {reason}"),
                    });
                }
            }

            let summary = format!(
                "Done: {downloaded_count} downloaded, {skipped_count} skipped, {missing_count} missing."
            );
            emit(GuiEvent::JobFinished {
                summary,
                ok: missing_count == 0 || downloaded_count > 0,
            });
        });
    }

    fn process_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                GuiEvent::ComicSearchDone {
                    query,
                    page,
                    results,
                } => {
                    self.comic_searching = false;
                    match results {
                        Ok(list) => {
                            if list.is_empty() && page > 1 {
                                self.comic_page = page - 1;
                                self.push_log(
                                    LogLevel::Info,
                                    "No more pages for this search.".to_string(),
                                );
                            } else {
                                self.push_log(
                                    LogLevel::Info,
                                    format!(
                                        "Found {} results for '{}' (page {}).",
                                        list.len(),
                                        query,
                                        page
                                    ),
                                );
                                self.comic_results = list;
                            }
                        }
                        Err(e) => {
                            self.push_log(LogLevel::Error, format!("Search failed: {e}"));
                        }
                    }
                }
                GuiEvent::SeriesScanDone {
                    query,
                    append,
                    scanned_pages,
                    has_more,
                    new_items,
                } => {
                    self.series_searching = false;
                    self.series_has_more = has_more;
                    if scanned_pages > 0 {
                        self.series_scanned_pages = scanned_pages;
                    }
                    match new_items {
                        Ok(items) => {
                            if !append {
                                self.series_collected.clear();
                                self.series_seen_urls.clear();
                            }
                            for (title, url) in items {
                                if self.series_seen_urls.insert(url.clone()) {
                                    self.series_collected.push((title, url));
                                }
                            }
                            self.series_groups = group_series(
                                &self.series_collected,
                                &query,
                                self.config.ignore_packs,
                            );
                            if !append {
                                self.series_selected = if self.series_groups.is_empty() {
                                    None
                                } else {
                                    Some(0)
                                };
                                self.sync_series_range_inputs();
                            }
                            self.push_log(
                                LogLevel::Info,
                                format!(
                                    "Grouped {} series runs across pages 1-{}.",
                                    self.series_groups.len(),
                                    self.series_scanned_pages
                                ),
                            );
                        }
                        Err(e) => {
                            self.push_log(LogLevel::Error, format!("Series scan failed: {e}"));
                        }
                    }
                }
                GuiEvent::Status {
                    label,
                    indeterminate,
                } => {
                    self.active_status.detail = label;
                    self.active_status.indeterminate = indeterminate;
                    if indeterminate {
                        self.active_status.progress = None;
                    }
                }
                GuiEvent::Progress {
                    filename,
                    downloaded,
                    total,
                    speed_mb,
                    eta_secs,
                } => {
                    self.active_status.indeterminate = total == 0;
                    self.active_status.progress = if total > 0 {
                        Some((downloaded as f32 / total as f32).clamp(0.0, 1.0))
                    } else {
                        None
                    };
                    let dl_mb = downloaded as f64 / (1024.0 * 1024.0);
                    let detail = if total > 0 {
                        let total_mb = total as f64 / (1024.0 * 1024.0);
                        format!(
                            "{filename}  •  {dl_mb:.1} / {total_mb:.1} MB  •  {speed_mb:.1} MB/s  •  ETA {eta_secs}s"
                        )
                    } else {
                        format!("{filename}  •  {dl_mb:.1} MB  •  {speed_mb:.1} MB/s")
                    };
                    self.active_status.detail = detail;
                }
                GuiEvent::Log { level, message } => {
                    self.push_log(level, message);
                }
                GuiEvent::LibraryUpdated { refresh } => {
                    if refresh {
                        self.refresh_library();
                    }
                }
                GuiEvent::FailedItem(item) => {
                    self.failed_items.push(item);
                }
                GuiEvent::JobFinished { summary, ok } => {
                    self.active_status.running = false;
                    self.active_status.indeterminate = false;
                    self.active_status.progress = if ok { Some(1.0) } else { None };
                    self.active_status.detail = summary;
                    self.active_status.ok = Some(ok);
                    self.cancel_flag = None;
                }
            }
        }
    }

    fn sync_series_range_inputs(&mut self) {
        if let Some(idx) = self.series_selected
            && let Some(run) = self.series_groups.get(idx)
        {
            let first = run.issues.keys().next().copied().unwrap_or(1);
            let last = run.issues.keys().next_back().copied().unwrap_or(first);
            self.series_range_start = first.to_string();
            self.series_range_end = last.to_string();
        }
    }

    fn draw_header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("header")
            .frame(
                Frame::new()
                    .fill(BG_PANEL)
                    .inner_margin(Margin::symmetric(18, 12))
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("COMIC BOOK")
                            .size(18.0)
                            .strong()
                            .color(ACCENT),
                    );
                    ui.label(
                        RichText::new("DOWNLOADER")
                            .size(18.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Open Folder").clicked() {
                            open_folder(&self.download_dir());
                        }
                        if ui.button("Choose Folder").clicked()
                            && let Some(folder) = rfd::FileDialog::new()
                                .set_directory(self.download_dir())
                                .pick_folder()
                        {
                            self.config.download_dir = folder.to_string_lossy().to_string();
                            self.save_config();
                            self.refresh_library();
                        }
                        let folder_display = self.config.download_dir.clone();
                        Frame::new()
                            .fill(BG_CARD)
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(10, 4))
                            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!("Dir: {folder_display}"))
                                        .size(12.0)
                                        .color(TEXT_MUTED),
                                );
                            });
                    });
                });

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    self.tab_button(ui, Tab::SearchComic, "Search Comic");
                    self.tab_button(ui, Tab::SearchSeries, "Search Series");
                    let lib_label = format!("Library ({})", self.library_items.len());
                    if self.tab_button(ui, Tab::Library, &lib_label) {
                        self.refresh_library();
                    }
                    self.tab_button(ui, Tab::Settings, "Settings");
                });
            });
    }

    fn tab_button(&mut self, ui: &mut egui::Ui, tab: Tab, label: &str) -> bool {
        let active = self.tab == tab;
        let fill = if active { ACCENT_SOFT } else { Color32::TRANSPARENT };
        let stroke = if active {
            Stroke::new(1.0_f32, ACCENT)
        } else {
            Stroke::new(1.0_f32, Color32::TRANSPARENT)
        };
        let text_color = if active { ACCENT } else { TEXT_MUTED };

        let btn = egui::Button::new(RichText::new(label).size(13.5).strong().color(text_color))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(8))
            .min_size(Vec2::new(112.0, 30.0));

        let resp = ui.add(btn);
        if resp.clicked() {
            self.tab = tab;
            return true;
        }
        false
    }

    fn format_log_text(&self) -> String {
        self.logs
            .iter()
            .map(|entry| {
                let tag = match entry.level {
                    LogLevel::Info => "[INFO]",
                    LogLevel::Success => "[OK]  ",
                    LogLevel::Warning => "[WARN]",
                    LogLevel::Error => "[ERR] ",
                };
                format!("{tag} {}", entry.message)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn draw_bottom_panel(&mut self, ctx: &egui::Context) {
        let mut panel = egui::TopBottomPanel::bottom("activity").frame(
            Frame::new()
                .fill(BG_PANEL)
                .inner_margin(Margin::symmetric(18, 10))
                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE)),
        );
        if self.show_logs {
            panel = panel
                .resizable(true)
                .default_height(180.0)
                .min_height(110.0)
                .max_height(480.0);
        }

        panel.show(ctx, |ui| {
            ui.horizontal(|ui| {
                let badge_color = match (self.active_status.running, self.active_status.ok) {
                    (true, _) => COLOR_INFO,
                    (false, Some(true)) => COLOR_OK,
                    (false, Some(false)) => COLOR_ERR,
                    (false, None) => TEXT_MUTED,
                };
                let (dot_rect, _) =
                    ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(dot_rect.center(), 4.5, badge_color);
                ui.label(
                    RichText::new(&self.active_status.title)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.label(RichText::new("—").color(TEXT_MUTED));
                ui.label(RichText::new(&self.active_status.detail).color(TEXT_MUTED));

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let toggle_label = if self.show_logs {
                        "Hide Log"
                    } else {
                        "Show Log"
                    };
                    if ui.small_button(toggle_label).clicked() {
                        self.show_logs = !self.show_logs;
                    }
                    if self.show_logs && ui.small_button("Clear").clicked() {
                        self.logs.clear();
                    }
                    if self.show_logs
                        && !self.logs.is_empty()
                        && ui.small_button("Copy Log").clicked()
                    {
                        ctx.copy_text(self.format_log_text());
                    }
                    if self.active_status.running
                        && ui
                            .add(
                                egui::Button::new(RichText::new("Cancel").color(COLOR_ERR))
                                    .small(),
                            )
                            .clicked()
                        && let Some(flag) = &self.cancel_flag
                    {
                        flag.store(true, Ordering::Relaxed);
                        self.active_status.detail = "Cancelling...".to_string();
                    }
                });
            });

            if self.active_status.running || self.active_status.progress.is_some() {
                ui.add_space(6.0);
                let frac = self.active_status.progress.unwrap_or(0.0);
                let mut bar = ProgressBar::new(frac)
                    .desired_height(8.0)
                    .fill(if self.active_status.ok == Some(true) && !self.active_status.running {
                        COLOR_OK
                    } else {
                        ACCENT
                    });
                if self.active_status.indeterminate {
                    bar = bar.animate(true);
                }
                ui.add(bar);
            }

            if !self.failed_items.is_empty() {
                ui.add_space(6.0);
                let mut open_urls: Vec<String> = Vec::new();
                let mut clear_failed = false;

                Frame::new()
                    .fill(Color32::from_rgb(42, 26, 28))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(10, 6))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(130, 56, 56)))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("Manual download:")
                                    .size(12.0)
                                    .strong()
                                    .color(COLOR_ERR),
                            );
                            for item in &self.failed_items {
                                ui.label(
                                    RichText::new(&item.label)
                                        .size(12.0)
                                        .color(TEXT_PRIMARY),
                                );
                                if ui.small_button("Open Post").clicked() {
                                    open_urls.push(item.post_url.clone());
                                }
                                if let Some(mirror) = &item.mirror_url
                                    && ui.small_button("Open Mirror").clicked()
                                {
                                    open_urls.push(mirror.clone());
                                }
                                ui.separator();
                            }
                            if self.failed_items.len() > 1
                                && ui.small_button("Open All Posts").clicked()
                            {
                                for item in &self.failed_items {
                                    open_urls.push(item.post_url.clone());
                                }
                            }
                            if ui.small_button("Dismiss").clicked() {
                                clear_failed = true;
                            }
                        });
                    });

                for url in open_urls {
                    ctx.open_url(egui::OpenUrl::new_tab(&url));
                    self.push_log(LogLevel::Info, format!("Opened in browser: {url}"));
                }
                if clear_failed {
                    self.failed_items.clear();
                }
            }

            if self.show_logs {
                ui.add_space(6.0);
                let log_text = self.format_log_text();
                Frame::new()
                    .fill(BG_APP)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(10, 6))
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .show(ui, |ui| {
                        let avail_h = ui.available_height().max(72.0);
                        ScrollArea::vertical()
                            .id_salt("activity_log")
                            .max_height(avail_h)
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                if log_text.is_empty() {
                                    ui.set_min_width(ui.available_width());
                                    ui.label(
                                        RichText::new("Activity log is empty.")
                                            .size(12.0)
                                            .color(TEXT_MUTED),
                                    );
                                } else {
                                    let mut layouter =
                                        |ui: &egui::Ui, buf: &str, wrap_width: f32| {
                                            let mut job = egui::text::LayoutJob::default();
                                            job.wrap.max_width = wrap_width;
                                            let font_id = egui::FontId::monospace(12.0);
                                            for (idx, line) in buf.split('\n').enumerate() {
                                                if idx > 0 {
                                                    job.append(
                                                        "\n",
                                                        0.0,
                                                        egui::TextFormat::simple(
                                                            font_id.clone(),
                                                            TEXT_PRIMARY,
                                                        ),
                                                    );
                                                }
                                                let (tag_color, split_at) =
                                                    if line.starts_with("[INFO]") {
                                                        (COLOR_INFO, 6)
                                                    } else if line.starts_with("[OK]  ") {
                                                        (COLOR_OK, 6)
                                                    } else if line.starts_with("[WARN]") {
                                                        (COLOR_WARN, 6)
                                                    } else if line.starts_with("[ERR] ") {
                                                        (COLOR_ERR, 6)
                                                    } else {
                                                        (TEXT_PRIMARY, 0)
                                                    };
                                                if split_at > 0 && line.len() >= split_at {
                                                    job.append(
                                                        &line[..split_at],
                                                        0.0,
                                                        egui::TextFormat::simple(
                                                            font_id.clone(),
                                                            tag_color,
                                                        ),
                                                    );
                                                    job.append(
                                                        &line[split_at..],
                                                        0.0,
                                                        egui::TextFormat::simple(
                                                            font_id.clone(),
                                                            TEXT_PRIMARY,
                                                        ),
                                                    );
                                                } else {
                                                    job.append(
                                                        line,
                                                        0.0,
                                                        egui::TextFormat::simple(
                                                            font_id.clone(),
                                                            TEXT_PRIMARY,
                                                        ),
                                                    );
                                                }
                                            }
                                            ui.fonts(|f| f.layout_job(job))
                                        };
                                    let mut read_only = log_text.as_str();
                                    ui.add(
                                        egui::TextEdit::multiline(&mut read_only)
                                            .frame(false)
                                            .desired_width(f32::INFINITY)
                                            .layouter(&mut layouter),
                                    );
                                }
                            });
                    });
            }
        });
    }

    fn draw_search_comic_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            let input = ui.add(
                egui::TextEdit::singleline(&mut self.comic_query)
                    .hint_text("Search comic name (e.g. Ultimate Spider-Man, Batman)...")
                    .desired_width((ui.available_width() - 250.0).max(200.0)),
            );
            let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let search_clicked = ui
                .add_enabled(
                    !self.comic_searching,
                    egui::Button::new(RichText::new("Search").strong())
                        .fill(ACCENT)
                        .min_size(Vec2::new(88.0, 28.0)),
                )
                .clicked();
            if enter || search_clicked {
                self.start_comic_search(ctx, 1);
            }

            if ui
                .checkbox(&mut self.config.auto_rename, "Auto-rename")
                .changed()
            {
                self.save_config();
            }
        });

        ui.add_space(10.0);

        if self.comic_searching {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Searching GetComics.org...").color(TEXT_MUTED));
            });
            ui.add_space(8.0);
        }

        if !self.comic_results.is_empty() {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "Results for '{}' — page {}",
                        self.comic_last_query, self.comic_page
                    ))
                    .size(13.0)
                    .color(TEXT_MUTED),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(!self.comic_searching, egui::Button::new("Next ▶"))
                        .clicked()
                    {
                        self.start_comic_search(ctx, self.comic_page + 1);
                    }
                    if ui
                        .add_enabled(
                            !self.comic_searching && self.comic_page > 1,
                            egui::Button::new("◀ Prev"),
                        )
                        .clicked()
                    {
                        self.start_comic_search(ctx, self.comic_page - 1);
                    }
                });
            });
            ui.add_space(6.0);
        }

        let mut download_req: Option<(String, String)> = None;
        let busy = self.is_busy();

        ScrollArea::vertical()
            .id_salt("comic_results_scroll")
            .show(ui, |ui| {
                if self.comic_results.is_empty() && !self.comic_searching {
                    empty_state(
                        ui,
                        "Search for a single issue",
                        "Enter a comic name above and press Enter or click Search.",
                    );
                }

                for (title, url) in &self.comic_results {
                    Frame::new()
                        .fill(BG_CARD)
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(14, 10))
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(title)
                                            .size(14.0)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    );
                                    let badges = extract_title_badges(title, self.config.ignore_packs);
                                    if !badges.is_empty() {
                                        ui.add_space(3.0);
                                        ui.horizontal(|ui| {
                                            for b in badges {
                                                pill(ui, &b);
                                            }
                                        });
                                    }
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add_enabled(
                                            !busy,
                                            egui::Button::new(
                                                RichText::new("Download").strong(),
                                            )
                                            .min_size(Vec2::new(92.0, 28.0)),
                                        )
                                        .clicked()
                                    {
                                        download_req = Some((title.clone(), url.clone()));
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new("Open Post")
                                                .min_size(Vec2::new(82.0, 28.0)),
                                        )
                                        .clicked()
                                    {
                                        ctx.open_url(egui::OpenUrl::new_tab(url));
                                    }
                                });
                            });
                        });
                    ui.add_space(6.0);
                }
            });

        if let Some((title, url)) = download_req {
            self.start_single_download(ctx, title, url);
        }
    }

    fn draw_search_series_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            let input = ui.add(
                egui::TextEdit::singleline(&mut self.series_query)
                    .hint_text("Search comic series (e.g. Ultimate Spider-Man, Invincible)...")
                    .desired_width((ui.available_width() - 250.0).max(200.0)),
            );
            let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let scan_clicked = ui
                .add_enabled(
                    !self.series_searching,
                    egui::Button::new(RichText::new("Scan Series").strong())
                        .fill(ACCENT)
                        .min_size(Vec2::new(104.0, 28.0)),
                )
                .clicked();
            if enter || scan_clicked {
                self.start_series_scan(ctx, false);
            }

            if self.series_has_more && !self.series_last_query.is_empty() {
                let more_label = format!(
                    "Scan Deeper ({}-{})",
                    self.series_scanned_pages + 1,
                    self.series_scanned_pages + 6
                );
                if ui
                    .add_enabled(!self.series_searching, egui::Button::new(more_label))
                    .clicked()
                {
                    self.start_series_scan(ctx, true);
                }
            }
        });

        ui.add_space(10.0);

        if self.series_searching {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new("Scanning and grouping series runs...").color(TEXT_MUTED),
                );
            });
            ui.add_space(8.0);
        }

        if self.series_groups.is_empty() {
            if !self.series_searching {
                empty_state(
                    ui,
                    "Bulk series downloader",
                    "Search a series name to group its runs by year and download an issue range.",
                );
            }
            return;
        }

        // Selected series action card (visually distinct from list below)
        let mut start_download: Option<(SeriesRun, i64, i64)> = None;
        if let Some(idx) = self.series_selected
            && let Some(run) = self.series_groups.get(idx).cloned()
        {
            Frame::new()
                .fill(Color32::from_rgb(38, 32, 34))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(16, 12))
                .stroke(Stroke::new(1.5_f32, ACCENT))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("SELECTED SERIES")
                            .size(10.5)
                            .strong()
                            .color(ACCENT),
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            let years = format_year_span(run.start_year, run.end_year);
                            ui.label(
                                RichText::new(format!("{}{years}", run.name))
                                    .size(16.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            let first = run.issues.keys().next().copied().unwrap_or(0);
                            let last = run.issues.keys().next_back().copied().unwrap_or(0);
                            ui.label(
                                RichText::new(format!(
                                    "{} issues indexed (#{first}-#{last})  •  pages 1-{}",
                                    run.issues.len(),
                                    self.series_scanned_pages
                                ))
                                .size(12.0)
                                .color(TEXT_MUTED),
                            );
                        });

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let parsed_start = self.series_range_start.trim().parse::<i64>().ok();
                            let parsed_end = self.series_range_end.trim().parse::<i64>().ok();
                            let valid = matches!((parsed_start, parsed_end), (Some(s), Some(e)) if s >= 0 && e >= s);

                            if ui
                                .add_enabled(
                                    valid && !self.is_busy(),
                                    egui::Button::new(RichText::new("Download Range").strong())
                                        .fill(ACCENT)
                                        .min_size(Vec2::new(130.0, 30.0)),
                                )
                                .clicked()
                            {
                                start_download = Some((run.clone(), parsed_start.unwrap(), parsed_end.unwrap()));
                            }
                            ui.add(
                                egui::TextEdit::singleline(&mut self.series_range_end)
                                    .desired_width(48.0),
                            );
                            ui.label(RichText::new("to").color(TEXT_MUTED));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.series_range_start)
                                    .desired_width(48.0),
                            );
                            ui.label(RichText::new("Issues").color(TEXT_MUTED));
                        });
                    });
                });
            ui.add_space(12.0);
            ui.separator();
            ui.add_space(8.0);
        }

        if let Some((run, s, e)) = start_download {
            self.start_series_download(ctx, run, s, e);
        }

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "AVAILABLE SERIES RUNS ({})",
                    self.series_groups.len()
                ))
                .size(11.0)
                .strong()
                .color(TEXT_MUTED),
            );
            ui.label(
                RichText::new("— click a run to select")
                    .size(11.0)
                    .color(Color32::from_rgb(105, 114, 132)),
            );
        });
        ui.add_space(6.0);

        let mut clicked_idx: Option<usize> = None;
        ScrollArea::vertical()
            .id_salt("series_groups_scroll")
            .show(ui, |ui| {
                for (i, run) in self.series_groups.iter().enumerate() {
                    let selected = self.series_selected == Some(i);
                    let years = format_year_span(run.start_year, run.end_year);
                    let first = run.issues.keys().next().copied().unwrap_or(0);
                    let last = run.issues.keys().next_back().copied().unwrap_or(0);

                    let frame = Frame::new()
                        .fill(if selected { BG_CARD_SELECTED } else { BG_CARD })
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(14, 10))
                        .stroke(Stroke::new(
                            1.0_f32,
                            if selected {
                                Color32::from_rgb(140, 82, 54)
                            } else {
                                BORDER_SUBTLE
                            },
                        ));

                    let resp = frame.show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if selected {
                                let (dot, _) = ui.allocate_exact_size(
                                    Vec2::splat(8.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(dot.center(), 3.5, ACCENT);
                            }
                            ui.label(
                                RichText::new(format!("{}{years}", run.name))
                                    .size(14.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                pill(ui, &format!("{} issues (#{first}-#{last})", run.issues.len()));
                                if selected {
                                    Frame::new()
                                        .fill(ACCENT_SOFT)
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(8, 2))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new("Selected")
                                                    .size(11.0)
                                                    .strong()
                                                    .color(ACCENT),
                                            );
                                        });
                                }
                            });
                        });
                    });
                    if resp
                        .response
                        .interact(egui::Sense::click())
                        .clicked()
                    {
                        clicked_idx = Some(i);
                    }
                    ui.add_space(6.0);
                }
            });

        if let Some(i) = clicked_idx {
            self.series_selected = Some(i);
            self.sync_series_range_inputs();
        }
    }

    fn draw_library_tab(&mut self, ui: &mut egui::Ui) {
        let renameable_count = self.library_items.iter().filter(|i| i.can_rename).count();

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "{} comic archive(s) in {}",
                    self.library_items.len(),
                    self.config.download_dir
                ))
                .color(TEXT_MUTED),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Refresh").clicked() {
                    self.refresh_library();
                }
                if ui
                    .add_enabled(
                        renameable_count > 0,
                        egui::Button::new(format!("Rename All ({renameable_count})")),
                    )
                    .clicked()
                {
                    let dir = self.download_dir();
                    let mut indexes = FileIndexes::build(&dir);
                    let mut renamed = 0usize;
                    for item in &self.library_items {
                        if item.can_rename {
                            let new_path = rename_downloaded_file(
                                &mut indexes,
                                &dir,
                                &item.path,
                                None,
                                None,
                                self.config.ignore_packs,
                                None,
                            );
                            if new_path != item.path {
                                renamed += 1;
                            }
                        }
                    }
                    self.push_log(
                        LogLevel::Success,
                        format!("Renamed {renamed} file(s)."),
                    );
                    self.refresh_library();
                }
            });
        });

        ui.add_space(8.0);

        let mut rename_one: Option<PathBuf> = None;
        ScrollArea::vertical()
            .id_salt("library_scroll")
            .show(ui, |ui| {
                if self.library_items.is_empty() {
                    empty_state(
                        ui,
                        "No comics downloaded yet",
                        "Downloaded .cbz and .cbr files in your active download folder will appear here.",
                    );
                }

                for item in &self.library_items {
                    Frame::new()
                        .fill(BG_CARD)
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(14, 10))
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(&item.filename)
                                            .size(13.5)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    );
                                    let size_str = format_bytes(item.size_bytes);
                                    ui.label(
                                        RichText::new(format!("{}  •  {size_str}", item.summary))
                                            .size(12.0)
                                            .color(TEXT_MUTED),
                                    );
                                    if item.can_rename
                                        && let Some(suggested) = &item.suggested_name
                                    {
                                        ui.label(
                                            RichText::new(format!("→ {suggested}"))
                                                .size(11.5)
                                                .color(ACCENT),
                                        );
                                    }
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if item.can_rename && ui.button("Rename").clicked() {
                                        rename_one = Some(item.path.clone());
                                    }
                                });
                            });
                        });
                    ui.add_space(6.0);
                }
            });

        if let Some(path) = rename_one {
            let dir = self.download_dir();
            let mut indexes = FileIndexes::build(&dir);
            let new_path = rename_downloaded_file(
                &mut indexes,
                &dir,
                &path,
                None,
                None,
                self.config.ignore_packs,
                None,
            );
            let name = new_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("file");
            self.push_log(LogLevel::Success, format!("Renamed to: {name}"));
            self.refresh_library();
        }
    }

    fn draw_settings_tab(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;

        Frame::new()
            .fill(BG_CARD)
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(18))
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new("Download Folder").size(15.0).strong());
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.config.download_dir)
                                .desired_width((ui.available_width() - 220.0).max(200.0)),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    if ui.button("Browse...").clicked()
                        && let Some(folder) = rfd::FileDialog::new()
                            .set_directory(self.download_dir())
                            .pick_folder()
                    {
                        self.config.download_dir = folder.to_string_lossy().to_string();
                        changed = true;
                    }
                    if ui.button("Reset Default").clicked() {
                        self.config.download_dir = "downloads".to_string();
                        changed = true;
                    }
                });

                ui.add_space(16.0);
                ui.separator();
                ui.add_space(12.0);

                ui.label(RichText::new("Behavior").size(15.0).strong());
                ui.add_space(8.0);
                if ui
                    .checkbox(
                        &mut self.config.ignore_packs,
                        "Ignore multi-issue packs when parsing and matching",
                    )
                    .changed()
                {
                    changed = true;
                }
                ui.add_space(4.0);
                if ui
                    .checkbox(
                        &mut self.config.auto_rename,
                        "Automatically rename downloaded files for Robin (e.g. Series (2024) #001 (2024).cbz)",
                    )
                    .changed()
                {
                    changed = true;
                }
                ui.add_space(4.0);
                if ui
                    .checkbox(
                        &mut self.config.check_updates,
                        "Check for updates on startup (saved for config.json compatibility)",
                    )
                    .changed()
                {
                    changed = true;
                }

                ui.add_space(14.0);
                ui.label(
                    RichText::new("Settings are saved automatically to config.json.")
                        .size(12.0)
                        .color(TEXT_MUTED),
                );
            });

        if changed {
            self.save_config();
            let _ = fs::create_dir_all(&self.config.download_dir);
            self.refresh_library();
        }
    }
}

impl eframe::App for ComicApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.process_events();
        self.draw_header(ctx);
        self.draw_bottom_panel(ctx);

        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG_APP).inner_margin(Margin::same(18)))
            .show(ctx, |ui| match self.tab {
                Tab::SearchComic => self.draw_search_comic_tab(ui, ctx),
                Tab::SearchSeries => self.draw_search_series_tab(ui, ctx),
                Tab::Library => self.draw_library_tab(ui),
                Tab::Settings => self.draw_settings_tab(ui),
            });
    }
}

fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_APP;
    visuals.window_fill = BG_PANEL;
    visuals.extreme_bg_color = BG_APP;
    visuals.faint_bg_color = BG_CARD;
    visuals.selection.bg_fill = ACCENT_SOFT;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.inactive.bg_fill = BG_CARD;
    visuals.widgets.inactive.weak_bg_fill = BG_CARD;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(42, 48, 64);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);
    visuals.widgets.active.bg_fill = ACCENT_SOFT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);
    ctx.set_visuals(visuals);
}

fn pill(ui: &mut egui::Ui, text: &str) {
    Frame::new()
        .fill(BG_PANEL)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 2))
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).color(TEXT_MUTED));
        });
}

fn empty_state(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(title).size(16.0).strong().color(TEXT_PRIMARY));
        ui.add_space(4.0);
        ui.label(RichText::new(subtitle).size(13.0).color(TEXT_MUTED));
    });
}

fn format_year_span(start: Option<i32>, end: Option<i32>) -> String {
    match (start, end) {
        (Some(s), Some(e)) if s != e => format!(" ({s}-{e})"),
        (Some(s), _) => format!(" ({s})"),
        (None, Some(e)) => format!(" ({e})"),
        _ => String::new(),
    }
}

fn format_bytes(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * MB;
    if bytes as f64 >= GB {
        format!("{:.2} GB", bytes as f64 / GB)
    } else {
        format!("{:.1} MB", bytes as f64 / MB)
    }
}

fn extract_title_badges(title: &str, ignore_packs: bool) -> Vec<String> {
    let mut badges = Vec::new();
    if let Some((_, vol, _, year)) = utils::parse_volume_filename(title) {
        badges.push(format!("Vol. {vol}"));
        if year != "Unknown" {
            badges.push(year);
        }
    } else if let Some((_, issue, year)) = utils::parse_comic_filename(title, ignore_packs) {
        badges.push(format!("#{issue}"));
        if year != "Unknown" {
            badges.push(year);
        }
    } else if let Some(year) = utils::extract_year(title) {
        badges.push(year);
    }
    badges
}

fn describe_library_file(
    filename: &str,
    path: &Path,
    ignore_packs: bool,
) -> (String, Option<String>) {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e.to_lowercase()))
        .filter(|e| e == ".cbz" || e == ".cbr")
        .unwrap_or_else(|| ".cbz".to_string());

    if let Some((series, vol, subtitle, year)) = utils::parse_volume_filename(filename) {
        let suggested = utils::format_volume_name(&series, &vol, &subtitle, &year, &ext);
        let summary = if utils::is_valid_year(&year) {
            format!("{series} — Vol. {vol} ({year})")
        } else {
            format!("{series} — Vol. {vol}")
        };
        return (summary, Some(suggested));
    }
    if let Some(parsed) = utils::parse_comic_filename_detailed(filename, ignore_packs)
        && !parsed.series.is_empty()
    {
        let suggested = utils::format_comic_name(
            &parsed.series,
            parsed.series_start_year.as_deref(),
            &parsed.issue,
            parsed.year.as_deref(),
            &ext,
        );
        let year_label = match (&parsed.series_start_year, &parsed.year) {
            (Some(s), Some(y)) if s != y => format!(" ({s} / {y})"),
            (Some(s), _) => format!(" ({s})"),
            (None, Some(y)) => format!(" ({y})"),
            (None, None) => String::new(),
        };
        let summary = format!(
            "{} — Issue #{}{year_label}",
            parsed.series,
            utils::format_issue_number(&parsed.issue)
        );
        return (summary, Some(suggested));
    }
    ("Unparsed archive".to_string(), None)
}

fn log_error_to_file(err: &anyhow::Error) {
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open("error.log")
    {
        let entry = format!("--- ERROR: {err:?} ---\n\n");
        let _ = f.write_all(utils::sanitize_text(&entry).as_bytes());
    }
}

fn open_folder(path: &Path) {
    let _ = fs::create_dir_all(path);
    #[cfg(windows)]
    {
        let _ = Command::new("explorer").arg(path).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = Command::new("xdg-open").arg(path).spawn();
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Comic Book Downloader")
            .with_inner_size([1060.0, 720.0])
            .with_min_inner_size([760.0, 520.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Comic Book Downloader",
        options,
        Box::new(|cc| Ok(Box::new(ComicApp::new(cc)))),
    )
}
