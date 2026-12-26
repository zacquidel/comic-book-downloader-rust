use crate::utils;
use regex::Regex;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

pub const DOWNLOAD_DIR: &str = "downloads";

static INVALID_WIN_CHARS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[:*?"<>|]"#).unwrap());

#[derive(Debug, Default)]
pub struct FileIndexes {
    named_index: HashMap<(String, String), Vec<(Option<i32>, PathBuf)>>,
    raw_index: HashMap<String, PathBuf>,
}

impl FileIndexes {
    pub fn build(download_dir: &Path) -> Self {
        let mut indexes = Self::default();
        if let Ok(entries) = fs::read_dir(download_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() && is_comic_ext(&path) {
                    indexes.add_file(&path);
                }
            }
        }
        indexes
    }

    pub fn add_file(&mut self, path: &Path) {
        let Some(base) = path.file_name().and_then(|s| s.to_str()) else {
            return;
        };
        self.raw_index
            .insert(base.to_lowercase(), path.to_path_buf());
        if let Some((comic, issue, year)) = utils::parse_comic_filename(base, true)
            && !comic.is_empty()
            && !issue.is_empty()
        {
            let key = (
                utils::normalize_comic_name(&comic),
                utils::normalize_issue(&issue),
            );
            let year_int = year.parse::<i32>().ok();
            let entries = self.named_index.entry(key).or_default();
            entries.retain(|(_, p)| p != path);
            entries.push((year_int, path.to_path_buf()));
        }
    }

    pub fn remove_file(&mut self, path: &Path) {
        let Some(base) = path.file_name().and_then(|s| s.to_str()) else {
            return;
        };
        self.raw_index.remove(&base.to_lowercase());
        if let Some((comic, issue, _)) = utils::parse_comic_filename(base, true)
            && !comic.is_empty()
            && !issue.is_empty()
        {
            let key = (
                utils::normalize_comic_name(&comic),
                utils::normalize_issue(&issue),
            );
            if let Some(entries) = self.named_index.get_mut(&key) {
                entries.retain(|(_, p)| p != path);
                if entries.is_empty() {
                    self.named_index.remove(&key);
                }
            }
        }
    }

    pub fn find_existing(
        &self,
        download_dir: &Path,
        raw_filename: Option<&str>,
        comic: Option<&str>,
        issue: Option<&str>,
        year: Option<&str>,
        year_range: Option<(i32, i32)>,
    ) -> Option<PathBuf> {
        if let Some(raw) = raw_filename {
            if let Some(p) = self.raw_index.get(&raw.to_lowercase())
                && p.exists()
            {
                return Some(p.clone());
            }
            let direct = download_dir.join(raw);
            if direct.exists() {
                return Some(direct);
            }
        }

        if let (Some(comic), Some(issue)) = (comic, issue)
            && !comic.is_empty()
        {
            let key = (
                utils::normalize_comic_name(comic),
                utils::normalize_issue(issue),
            );
            let Some(entries) = self.named_index.get(&key) else {
                return None;
            };
            if let Some((low, high)) = year_range {
                for (y, p) in entries {
                    if let Some(yr) = y
                        && (low..=high).contains(yr)
                        && p.exists()
                    {
                        return Some(p.clone());
                    }
                }
                for (y, p) in entries {
                    if y.is_none() && p.exists() {
                        return Some(p.clone());
                    }
                }
                return None;
            }
            if let Some(y_str) = year
                && y_str != "Unknown"
            {
                let target = y_str.parse::<i32>().ok();
                for (y, p) in entries {
                    if *y == target && p.exists() {
                        return Some(p.clone());
                    }
                }
                for (y, p) in entries {
                    if y.is_none() && p.exists() {
                        return Some(p.clone());
                    }
                }
                return None;
            }
            for (_, p) in entries {
                if p.exists() {
                    return Some(p.clone());
                }
            }
        }
        None
    }
}

pub fn is_comic_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cbz") || e.eq_ignore_ascii_case("cbr"))
}

pub fn sanitize_filename(name: &str) -> String {
    INVALID_WIN_CHARS.replace_all(name, "").to_string()
}

pub fn extract_raw_filename(url: &str) -> String {
    let last = url.split('/').next_back().unwrap_or(url);
    let last = last.split('?').next().unwrap_or(last);
    let decoded = urlencoding::decode(last)
        .map(|c| c.into_owned())
        .unwrap_or_else(|_| last.to_string());
    let mut name = sanitize_filename(&decoded);
    let lower = name.to_lowercase();
    if !lower.ends_with(".cbz") && !lower.ends_with(".cbr") {
        name.push_str(".cbz");
    }
    name
}

pub fn rename_file(download_dir: &Path, path: &Path, comic: &str, issue: &str, year: &str) -> PathBuf {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e.to_lowercase()))
        .filter(|e| e == ".cbz" || e == ".cbr")
        .unwrap_or_else(|| ".cbz".to_string());
    let new_name = format!("{} #{} ({}){}", comic, utils::normalize_issue(issue), year, ext);
    let new_path = download_dir.join(new_name);
    let _ = fs::rename(path, &new_path);
    new_path
}

pub fn rename_downloaded_file(
    indexes: &mut FileIndexes,
    download_dir: &Path,
    path: &Path,
    fallback_year: Option<&str>,
    ignore_packs: bool,
    issue_years: Option<&std::collections::BTreeMap<i64, Option<i32>>>,
) -> PathBuf {
    let Some(base) = path.file_name().and_then(|s| s.to_str()) else {
        return path.to_path_buf();
    };

    if let Some((series, vol_num, subtitle, mut year)) = utils::parse_volume_filename(base) {
        if year == "Unknown" {
            year = fallback_year.unwrap_or("Unknown").to_string();
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{e}"))
            .unwrap_or_else(|| ".cbz".to_string());
        let new_name = utils::format_volume_name(&series, &vol_num, &subtitle, &year, &ext);
        let new_path = download_dir.join(new_name);
        indexes.remove_file(path);
        let _ = fs::rename(path, &new_path);
        indexes.add_file(&new_path);
        return new_path;
    }

    if let Some((comic, issue, mut year)) = utils::parse_comic_filename(base, ignore_packs) {
        if year == "Unknown" {
            let issue_y = issue
                .parse::<i64>()
                .ok()
                .and_then(|n| issue_years.and_then(|m| m.get(&n).copied().flatten()));
            year = issue_y
                .map(|y| y.to_string())
                .or_else(|| fallback_year.map(|s| s.to_string()))
                .unwrap_or_else(|| "Unknown".to_string());
        }
        if !comic.is_empty() {
            indexes.remove_file(path);
            let new_path = rename_file(download_dir, path, &comic, &issue, &year);
            indexes.add_file(&new_path);
            return new_path;
        }
    }

    path.to_path_buf()
}
