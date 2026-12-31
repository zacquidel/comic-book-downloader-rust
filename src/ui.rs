use comic_book_downloader::downloader::Downloader;
use comic_book_downloader::index::{
    DOWNLOAD_DIR, FileIndexes, extract_raw_filename, rename_downloaded_file,
};
use comic_book_downloader::series::{group_series, year_window_for_issue};
use comic_book_downloader::utils;
use regex::Regex;
use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{LazyLock, mpsc};
use std::thread;

static RANGE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]+-[0-9]+$").unwrap());

pub fn clear() {
    #[cfg(windows)]
    {
        let _ = Command::new("cmd").args(["/C", "cls"]).status();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("clear").status();
    }
}

pub fn prompt(label: &str) -> String {
    print!("{label}");
    let _ = io::stdout().flush();
    let mut input = String::new();
    if io::stdin().read_line(&mut input).is_err() {
        return String::new();
    }
    input.trim_end_matches(&['\r', '\n'][..]).to_string()
}

pub fn pause(msg: &str) {
    let _ = prompt(msg);
}

fn log_resolve_error(err: &anyhow::Error) {
    let err_msg = format!(
        "\n[Error] Link resolution failed: {err}\n\
         If this issue persists, please report it in the repository issue tracker."
    );
    println!("{}", utils::sanitize_text(&err_msg));
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open("error.log")
    {
        let entry = format!("--- ERROR: {err:?} ---\n\n");
        let _ = f.write_all(utils::sanitize_text(&entry).as_bytes());
    }
}

fn choose_result(dl: &Downloader, query: &str) -> Option<(String, String)> {
    let mut page = 1u32;
    loop {
        clear();
        println!("Loading results...");
        let results = match dl.search(query, page) {
            Ok(r) => r,
            Err(_) => {
                clear();
                println!(
                    "\nNetwork connection error. Please check your internet connection and try again."
                );
                pause("\nPress Enter...");
                return None;
            }
        };
        clear();
        if results.is_empty() {
            if page > 1 {
                page -= 1;
                println!("\nNo more pages.");
                pause("\nPress Enter...");
                continue;
            }
            println!("No results found.");
            println!(
                "\nTip: If you searched with a combined name (like 'SuperSons' or 'supersons'), try adding spaces (like 'Super Sons')."
            );
            pause("\nPress Enter...");
            return None;
        }
        println!("Results for '{query}' (page {page})\n");
        let displayed: Vec<_> = results.into_iter().take(10).collect();
        for (i, (title, _)) in displayed.iter().enumerate() {
            println!("{}. {title}", i + 1);
        }
        println!("\nN = next page | P = previous page | B = back");
        let choice = prompt("\nSelect: ").trim().to_lowercase();
        if choice == "n" {
            page += 1;
            continue;
        }
        if choice == "p" {
            if page > 1 {
                page -= 1;
            }
            continue;
        }
        if choice == "b" {
            return None;
        }
        if let Ok(num) = choice.parse::<usize>()
            && num >= 1
            && num <= displayed.len()
        {
            return Some(displayed[num - 1].clone());
        }
    }
}

pub fn download_issue(dl: &Downloader, raw_query: &str) {
    if raw_query.is_empty() {
        return;
    }
    let query = utils::preprocess_search_query(raw_query);
    let download_dir = Path::new(DOWNLOAD_DIR);
    let mut indexes = FileIndexes::build(download_dir);
    let Some((selected_title, post)) = choose_result(dl, &query) else {
        return;
    };

    let dlds_list = match dl.get_download_links(&post) {
        Ok(list) => list,
        Err(_) => {
            println!(
                "\nNetwork connection error. Please check your internet connection and try again."
            );
            pause("Press Enter...");
            return;
        }
    };
    if dlds_list.is_empty() {
        println!("No download link.");
        pause("Press Enter...");
        return;
    }

    let (tx, rx) = mpsc::sync_channel::<Option<String>>(1);
    let dl_worker = dl.clone();
    thread::spawn(move || {
        let mut real_url = None;
        for dlds in dlds_list {
            match dl_worker.resolve_dlds(&dlds) {
                Ok(Some(url)) => {
                    real_url = Some(url);
                    break;
                }
                Ok(None) => {}
                Err(e) => log_resolve_error(&e),
            }
        }
        let _ = tx.send(real_url);
    });

    clear();
    println!("Downloading: {selected_title}...\n");

    let Some(url) = rx.recv().ok().flatten() else {
        println!("Failed resolving download link.");
        pause("Press Enter...");
        return;
    };

    let raw_filename = extract_raw_filename(&url);
    let parsed = utils::parse_comic_filename(&raw_filename, true);
    let (parsed_comic, parsed_issue, mut parsed_year) = match parsed {
        Some((c, i, y)) => (Some(c), Some(i), y),
        None => (None, None, "Unknown".to_string()),
    };
    if parsed_year == "Unknown" {
        parsed_year = utils::extract_year(&selected_title).unwrap_or_else(|| "Unknown".to_string());
    }

    println!("Checking existing files...\n");
    if let Some(existing) = indexes.find_existing(
        download_dir,
        Some(&raw_filename),
        parsed_comic.as_deref(),
        parsed_issue.as_deref(),
        Some(&parsed_year),
        None,
    ) {
        let name = existing
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown");
        println!("Found: {name}");
        pause("\nPress Enter...");
        clear();
        return;
    }

    clear();
    let path = match dl.download(&url, download_dir) {
        Ok(p) => p,
        Err(e) => {
            println!("\n[Error] Failed to download file: {e:#}");
            pause("\nPress Enter...");
            return;
        }
    };
    indexes.add_file(&path);

    clear();
    let saved_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown");
    println!("Downloaded {saved_name}\n");

    let config = utils::load_config();
    let should_rename = config.auto_rename
        || prompt("Rename downloaded file? (y/n): ")
            .trim()
            .eq_ignore_ascii_case("y");
    if should_rename {
        let fallback_year = utils::extract_year(&selected_title);
        let new_path = rename_downloaded_file(
            &mut indexes,
            download_dir,
            &path,
            None,
            fallback_year.as_deref(),
            config.ignore_packs,
            None,
        );
        if new_path != path
            && let Some(new_name) = new_path.file_name().and_then(|s| s.to_str())
        {
            println!("Renamed to: {new_name}");
        }
    }

    pause("\nDownload complete.\n\nPress Enter...");
}

enum SeriesQueueItem {
    Exists { issue: i64, path: PathBuf },
    Download { issue: i64, url: String },
    Missing { issue: i64 },
}

#[allow(clippy::too_many_arguments)]
fn scan_pages(
    dl: &Downloader,
    query: &str,
    start_page: u32,
    end_page: u32,
    collected: &mut Vec<(String, String)>,
    seen_urls: &mut HashSet<String>,
    scanned_pages: &mut u32,
    has_more: &mut bool,
) -> anyhow::Result<()> {
    for page in start_page..=end_page {
        let results = dl.search(query, page)?;
        if results.is_empty() {
            *has_more = false;
            break;
        }
        let len = results.len();
        for (title, url) in results {
            if seen_urls.insert(url.clone()) {
                collected.push((title, url));
            }
        }
        *scanned_pages = page;
        if len < 10 {
            *has_more = false;
            break;
        }
    }
    Ok(())
}

pub fn download_series(dl: &Downloader, raw_query: &str) {
    if raw_query.is_empty() {
        return;
    }
    let query = utils::preprocess_search_query(raw_query);
    let ignore_packs = utils::load_config().ignore_packs;
    let download_dir = Path::new(DOWNLOAD_DIR);
    let mut indexes = FileIndexes::build(download_dir);

    clear();
    println!("Searching and grouping series...");

    let mut collected: Vec<(String, String)> = Vec::new();
    let mut seen_urls: HashSet<String> = HashSet::new();
    let mut scanned_pages: u32 = 0;
    let mut has_more = true;

    if scan_pages(
        dl,
        &query,
        1,
        6,
        &mut collected,
        &mut seen_urls,
        &mut scanned_pages,
        &mut has_more,
    )
    .is_err()
    {
        println!(
            "\nNetwork connection error. Please check your internet connection and try again."
        );
        pause("Press Enter...");
        return;
    }

    if collected.is_empty() {
        println!("No series found.");
        println!(
            "\nTip: If you searched with a combined name (like 'SuperSons' or 'supersons'), try adding spaces (like 'Super Sons')."
        );
        pause("Press Enter...");
        return;
    }

    let selected_series = loop {
        let group_list = group_series(&collected, &query, ignore_packs);
        clear();
        if group_list.is_empty() && !has_more {
            println!("No series with downloadable issues found.");
            pause("Press Enter...");
            return;
        }

        if !group_list.is_empty() {
            println!("Select a series to download (pages 1-{scanned_pages}):\n");
            for (i, data) in group_list.iter().enumerate() {
                let year_str = match (data.start_year, data.end_year) {
                    (Some(s), Some(e)) if s != e => format!(" ({s}-{e})"),
                    (Some(s), _) => format!(" ({s})"),
                    (None, Some(e)) => format!(" ({e})"),
                    _ => String::new(),
                };
                let first = data.issues.keys().next().copied().unwrap_or(0);
                let last = data.issues.keys().next_back().copied().unwrap_or(0);
                println!(
                    "{}. {}{} ({} issues (#{first}-{last}))",
                    i + 1,
                    data.name,
                    year_str,
                    data.issues.len()
                );
            }
        } else {
            println!("No downloadable issues found in pages 1-{scanned_pages}.");
        }

        if has_more {
            println!(
                "\nM = scan deeper (pages {}-{}) | B = back",
                scanned_pages + 1,
                scanned_pages + 6
            );
        } else {
            println!("\nB = back");
        }

        let choice = prompt("\nSelect: ").trim().to_lowercase();
        if choice == "b" {
            return;
        }
        if choice == "m" && has_more {
            let next_start = scanned_pages + 1;
            let next_end = scanned_pages + 6;
            clear();
            println!("Scanning pages {next_start}-{next_end}...");
            if scan_pages(
                dl,
                &query,
                next_start,
                next_end,
                &mut collected,
                &mut seen_urls,
                &mut scanned_pages,
                &mut has_more,
            )
            .is_err()
            {
                println!(
                    "\nNetwork connection error. Please check your internet connection and try again."
                );
                pause("Press Enter...");
            }
            continue;
        }
        if let Ok(num) = choice.parse::<usize>()
            && num >= 1
            && num <= group_list.len()
        {
            break group_list[num - 1].clone();
        }
        println!("Invalid selection.");
        pause("Press Enter...");
    };

    let comic = selected_series.name.clone();
    let rng = prompt(&format!("\nIssue range for '{comic}' (example 1-10): "))
        .trim()
        .to_string();
    if !RANGE_RE.is_match(&rng) {
        println!("Invalid range.");
        pause("Press Enter...");
        return;
    }
    let mut parts = rng.split('-');
    let start: i64 = parts.next().unwrap().parse().unwrap_or(0);
    let end: i64 = parts.next().unwrap().parse().unwrap_or(0);
    if start > end {
        println!("Start issue cannot be greater than end issue.");
        pause("Press Enter...");
        return;
    }

    let mut last_year = selected_series
        .end_year
        .or(selected_series.start_year)
        .map(|y| y.to_string());

    // Build a read-only snapshot of existing indexes for the resolver thread
    // (we also check newly downloaded files on the main thread if needed).
    let indexes_snapshot = FileIndexes::build(download_dir);
    let (tx, rx) = mpsc::sync_channel::<SeriesQueueItem>(1);
    let dl_worker = dl.clone();
    let series_worker = selected_series.clone();
    let comic_worker = comic.clone();

    thread::spawn(move || {
        let dir = Path::new(DOWNLOAD_DIR);
        for issue in start..=end {
            let issue_str = issue.to_string();
            let issue_y = series_worker.issues.get(&issue).copied().flatten();
            let issue_year = issue_y.map(|y| y.to_string());
            let year_window = year_window_for_issue(&series_worker, issue);

            if let Some(existing) = indexes_snapshot.find_existing(
                dir,
                None,
                Some(&comic_worker),
                Some(&issue_str),
                issue_year.as_deref(),
                year_window,
            ) {
                if tx
                    .send(SeriesQueueItem::Exists {
                        issue,
                        path: existing,
                    })
                    .is_err()
                {
                    return;
                }
                continue;
            }

            let mut post = series_worker.urls.get(&issue).cloned();
            if post.is_none() {
                let search_q = format!("{comic_worker} #{issue}");
                for page in 1..=5 {
                    let results = dl_worker.search(&search_q, page).unwrap_or_default();
                    post = utils::find_exact_issue(
                        &results,
                        &comic_worker,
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
                if tx.send(SeriesQueueItem::Missing { issue }).is_err() {
                    return;
                }
                continue;
            };

            let dlds_list = dl_worker.get_download_links(&post_url).unwrap_or_default();
            let mut real_url = None;
            for dlds in dlds_list {
                match dl_worker.resolve_dlds(&dlds) {
                    Ok(Some(url)) => {
                        real_url = Some(url);
                        break;
                    }
                    Ok(None) => {}
                    Err(e) => log_resolve_error(&e),
                }
            }

            let Some(url) = real_url else {
                if tx.send(SeriesQueueItem::Missing { issue }).is_err() {
                    return;
                }
                continue;
            };

            let raw_filename = extract_raw_filename(&url);
            let parsed = utils::parse_comic_filename(&raw_filename, ignore_packs);
            let (parsed_comic, parsed_issue, parsed_year) = match parsed {
                Some((c, i, y)) => (Some(c), Some(i), y),
                None => (None, None, "Unknown".to_string()),
            };
            let check_year = if parsed_year != "Unknown" {
                Some(parsed_year.as_str())
            } else {
                issue_year.as_deref()
            };

            if let Some(existing) = indexes_snapshot.find_existing(
                dir,
                Some(&raw_filename),
                parsed_comic.as_deref(),
                parsed_issue.as_deref(),
                check_year,
                year_window,
            ) {
                if tx
                    .send(SeriesQueueItem::Exists {
                        issue,
                        path: existing,
                    })
                    .is_err()
                {
                    return;
                }
                continue;
            }

            if tx.send(SeriesQueueItem::Download { issue, url }).is_err() {
                return;
            }
        }
    });

    let mut downloaded_files: Vec<PathBuf> = Vec::new();
    let mut existing_files: Vec<(i64, PathBuf)> = Vec::new();

    for _ in start..=end {
        let Ok(item) = rx.recv() else {
            break;
        };

        match item {
            SeriesQueueItem::Exists { issue, path } => {
                existing_files.push((issue, path));
                clear();
                println!("Already downloaded:\n");
                for (i, (iss, p)) in existing_files.iter().enumerate() {
                    let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("unknown");
                    println!("{}. Issue #{iss} - {name}", i + 1);
                }
            }
            SeriesQueueItem::Missing { issue } => {
                clear();
                print_downloaded_list(&downloaded_files);
                println!("\nIssue #{issue} not found or failed to resolve.\n");
            }
            SeriesQueueItem::Download { issue, url } => {
                clear();
                print_downloaded_list(&downloaded_files);
                println!("\nDownloading issue #{issue}...");
                match dl.download(&url, download_dir) {
                    Ok(path) => {
                        indexes.add_file(&path);
                        if let Some(name) = path.file_name().and_then(|s| s.to_str())
                            && let Some(y) = utils::extract_year(name)
                        {
                            last_year = Some(y);
                        }
                        downloaded_files.push(path);
                    }
                    Err(e) => {
                        println!("\n[Error] Failed to download issue #{issue}: {e:#}");
                    }
                }
            }
        }
    }

    clear();
    if downloaded_files.is_empty() {
        println!("No issues downloaded.");
        pause("Press Enter...");
        return;
    }

    println!("All downloaded issues:");
    for (i, p) in downloaded_files.iter().enumerate() {
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("unknown");
        println!("{}. {name}", i + 1);
    }

    let config = utils::load_config();
    let should_rename = config.auto_rename
        || prompt("\nRename all downloaded files? (y/n): ")
            .trim()
            .eq_ignore_ascii_case("y");
    if should_rename {
        let start_year = selected_series.start_year.map(|y| y.to_string());
        let mut renamed = 0usize;
        for path in &mut downloaded_files {
            let new_path = rename_downloaded_file(
                &mut indexes,
                download_dir,
                path,
                start_year.as_deref(),
                last_year.as_deref(),
                ignore_packs,
                Some(&selected_series.issues),
            );
            if new_path != *path {
                renamed += 1;
            }
            *path = new_path;
        }
        if config.auto_rename && renamed > 0 {
            println!("\nAuto-renamed {renamed} file(s) for Robin:");
            for (i, p) in downloaded_files.iter().enumerate() {
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("unknown");
                println!("{}. {name}", i + 1);
            }
        }
    }

    pause("\nSeries complete.\n\nPress Enter...");
}

fn print_downloaded_list(downloaded_files: &[PathBuf]) {
    println!("Downloaded Issues:");
    for (i, p) in downloaded_files.iter().enumerate() {
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("unknown");
        println!("{}. {name}", i + 1);
    }
}

pub fn show_settings() {
    loop {
        clear();
        let mut config = utils::load_config();
        let updates_status = if config.check_updates {
            "Enabled"
        } else {
            "Disabled"
        };
        let packs_status = if config.ignore_packs {
            "Enabled"
        } else {
            "Disabled"
        };
        let auto_rename_status = if config.auto_rename {
            "Enabled"
        } else {
            "Disabled"
        };
        println!("Settings\n");
        println!("1. Check for updates on startup: {updates_status}");
        println!("2. Ignore multi-issue packs: {packs_status}");
        println!("3. Auto-rename downloaded files (Robin format): {auto_rename_status}");
        println!("\nB = Back to main menu");
        let choice = prompt("\nChoice: ").trim().to_lowercase();
        match choice.as_str() {
            "1" => {
                config.check_updates = !config.check_updates;
                utils::save_config(&config);
            }
            "2" => {
                config.ignore_packs = !config.ignore_packs;
                utils::save_config(&config);
            }
            "3" => {
                config.auto_rename = !config.auto_rename;
                utils::save_config(&config);
            }
            "b" => break,
            _ => {}
        }
    }
}
