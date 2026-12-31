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

pub fn rename_file(
    download_dir: &Path,
    path: &Path,
    comic: &str,
    series_start_year: Option<&str>,
    issue: &str,
    year: Option<&str>,
) -> PathBuf {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e.to_lowercase()))
        .filter(|e| e == ".cbz" || e == ".cbr")
        .unwrap_or_else(|| ".cbz".to_string());
    let new_name = utils::format_comic_name(comic, series_start_year, issue, year, &ext);
    let target_dir = path.parent().unwrap_or(download_dir);
    let new_path = target_dir.join(new_name);
    if new_path == path {
        return path.to_path_buf();
    }
    if fs::rename(path, &new_path).is_ok() {
        new_path
    } else {
        path.to_path_buf()
    }
}

pub fn rename_downloaded_file(
    indexes: &mut FileIndexes,
    download_dir: &Path,
    path: &Path,
    series_start_year: Option<&str>,
    fallback_year: Option<&str>,
    ignore_packs: bool,
    issue_years: Option<&std::collections::BTreeMap<i64, Option<i32>>>,
) -> PathBuf {
    let Some(base) = path.file_name().and_then(|s| s.to_str()) else {
        return path.to_path_buf();
    };
    let target_dir = path.parent().unwrap_or(download_dir);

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
        let new_path = target_dir.join(new_name);
        if new_path == path {
            return path.to_path_buf();
        }
        if fs::rename(path, &new_path).is_ok() {
            indexes.remove_file(path);
            indexes.add_file(&new_path);
            return new_path;
        }
        return path.to_path_buf();
    }

    if let Some(parsed) = utils::parse_comic_filename_detailed(base, ignore_packs) {
        let mut year = parsed.year;
        if year.is_none() {
            let issue_y = parsed
                .issue
                .parse::<i64>()
                .ok()
                .and_then(|n| issue_years.and_then(|m| m.get(&n).copied().flatten()));
            year = issue_y
                .map(|y| y.to_string())
                .or_else(|| fallback_year.filter(|y| utils::is_valid_year(y)).map(str::to_string));
        }
        let start_year = parsed
            .series_start_year
            .as_deref()
            .filter(|y| utils::is_valid_year(y))
            .or_else(|| series_start_year.filter(|y| utils::is_valid_year(y)));

        if !parsed.series.is_empty() {
            let new_path = rename_file(
                target_dir,
                path,
                &parsed.series,
                start_year,
                &parsed.issue,
                year.as_deref(),
            );
            if new_path != path {
                indexes.remove_file(path);
                indexes.add_file(&new_path);
            }
            return new_path;
        }
    }

    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn test_rename_downloaded_file_with_series_start_year_is_robin_friendly() {
        let dir = std::env::temp_dir().join(format!(
            "cb_dl_robin_rename_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("Lucifer_008_(2001)_(Digital)_(Zone-Empire).cbz");
        fs::write(&src, b"test").unwrap();

        let mut indexes = FileIndexes::build(&dir);
        let mut issue_years = BTreeMap::new();
        issue_years.insert(8, Some(2001));

        let renamed = rename_downloaded_file(
            &mut indexes,
            &dir,
            &src,
            Some("2000"),
            Some("2001"),
            true,
            Some(&issue_years),
        );
        assert_eq!(
            renamed.file_name().and_then(|s| s.to_str()),
            Some("Lucifer (2000) #008 (2001).cbz")
        );
        assert!(renamed.exists());
        assert!(!src.exists());

        // Calling rename again on the already-renamed file is a clean no-op.
        let again = rename_downloaded_file(&mut indexes, &dir, &renamed, None, None, true, None);
        assert_eq!(again, renamed);

        let _ = fs::remove_dir_all(&dir);
    }
}
