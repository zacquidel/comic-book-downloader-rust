use crate::utils;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct SeriesRun {
    pub name: String,
    pub start_year: Option<i32>,
    pub end_year: Option<i32>,
    pub issues: BTreeMap<i64, Option<i32>>,
    pub urls: HashMap<i64, String>,
}

impl SeriesRun {
    fn add_observation(&mut self, issue: i64, year: Option<i32>, url: String) {
        self.issues.insert(issue, year);
        self.urls.insert(issue, url);
        if let Some(y) = year {
            self.start_year = Some(self.start_year.map_or(y, |cur| cur.min(y)));
            self.end_year = Some(self.end_year.map_or(y, |cur| cur.max(y)));
        }
    }
}

pub fn year_window_for_issue(run: &SeriesRun, issue_num: i64) -> Option<(i32, i32)> {
    if let Some(Some(y)) = run.issues.get(&issue_num) {
        return Some((*y, *y));
    }
    let min_y = run.start_year.or(run.end_year)?;
    let max_y = run.end_year.or(run.start_year)?;
    let (Some(&min_iss), Some(&max_iss)) = (run.issues.keys().next(), run.issues.keys().next_back())
    else {
        return Some((min_y - 1, max_y + 1));
    };
    let lower = if issue_num < min_iss {
        1930.max(min_y - (((min_iss - issue_num) / 6) as i32 + 2))
    } else {
        min_y - 1
    };
    let upper = if issue_num > max_iss {
        max_y + (((issue_num - max_iss) / 6) as i32 + 2)
    } else {
        max_y + 1
    };
    Some((lower, upper))
}

pub fn group_series(results: &[(String, String)], query: &str, ignore_packs: bool) -> Vec<SeriesRun> {
    let mut by_series: HashMap<String, Vec<(String, i64, Option<i32>, String)>> = HashMap::new();

    for (title, url) in results {
        if utils::parse_volume_filename(title).is_some() {
            continue;
        }
        let Some((comic, issue, year)) = utils::parse_comic_filename(title, ignore_packs) else {
            continue;
        };
        if comic.is_empty() || issue.is_empty() || !issue.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(issue_num) = issue.parse::<i64>() else {
            continue;
        };
        let norm = utils::normalize_comic_name(&comic);
        if norm.is_empty() {
            continue;
        }
        let year_int = year.parse::<i32>().ok();
        by_series
            .entry(norm)
            .or_default()
            .push((comic, issue_num, year_int, url.clone()));
    }

    let mut all_runs: Vec<SeriesRun> = Vec::new();

    for obs_list in by_series.into_values() {
        let mut seen: HashSet<(i64, Option<i32>)> = HashSet::new();
        let mut dated: Vec<(String, i64, i32, String)> = Vec::new();
        let mut undated: Vec<(String, i64, String)> = Vec::new();

        for (comic, iss, y, url) in obs_list {
            if !seen.insert((iss, y)) {
                continue;
            }
            if let Some(yr) = y {
                dated.push((comic, iss, yr, url));
            } else {
                undated.push((comic, iss, url));
            }
        }

        dated.sort_by_key(|(_, iss, y, _)| (*y, *iss));
        undated.sort_by_key(|(_, iss, _)| *iss);

        let mut runs: Vec<SeriesRun> = Vec::new();

        for (comic, iss, y, url) in dated {
            let mut best_idx: Option<(i32, i64, usize)> = None;
            for (idx, run) in runs.iter().enumerate() {
                if run.issues.contains_key(&iss) {
                    continue;
                }
                let end_y = run.end_year.unwrap();
                let year_gap = y - end_y;
                let max_iss = *run.issues.keys().next_back().unwrap();
                let issue_gap = iss - max_iss;

                let compatible = if year_gap == 0 {
                    true
                } else if (year_gap == 1 && issue_gap >= -2) || (year_gap >= 2 && issue_gap > 0) {
                    let max_allowed = 5.max((issue_gap.max(0) / 2) + 4);
                    (year_gap as i64) <= max_allowed
                } else {
                    false
                };

                if compatible {
                    let key = (year_gap, (iss - max_iss).abs(), idx);
                    if best_idx.is_none_or(|b| (key.0, key.1) < (b.0, b.1)) {
                        best_idx = Some(key);
                    }
                }
            }

            if let Some((_, _, idx)) = best_idx {
                runs[idx].add_observation(iss, Some(y), url);
            } else {
                let mut issues = BTreeMap::new();
                issues.insert(iss, Some(y));
                let mut urls = HashMap::new();
                urls.insert(iss, url);
                runs.push(SeriesRun {
                    name: comic,
                    start_year: Some(y),
                    end_year: Some(y),
                    issues,
                    urls,
                });
            }
        }

        for (comic, iss, url) in undated {
            let mut target_idx: Option<usize> = None;
            let mut best_end_y = i32::MIN;
            for (idx, run) in runs.iter().enumerate() {
                if run.issues.contains_key(&iss) {
                    continue;
                }
                let ry = run.end_year.unwrap_or(-9999);
                if target_idx.is_none() || ry > best_end_y {
                    target_idx = Some(idx);
                    best_end_y = ry;
                }
            }
            if let Some(idx) = target_idx {
                runs[idx].add_observation(iss, None, url);
            } else {
                let mut issues = BTreeMap::new();
                issues.insert(iss, None);
                let mut urls = HashMap::new();
                urls.insert(iss, url);
                runs.push(SeriesRun {
                    name: comic,
                    start_year: None,
                    end_year: None,
                    issues,
                    urls,
                });
            }
        }

        all_runs.extend(runs);
    }

    let query_norm = utils::normalize_comic_name(query);
    all_runs.sort_by_key(|data| {
        let name_norm = utils::normalize_comic_name(&data.name);
        let bucket = if name_norm == query_norm {
            0
        } else if name_norm.starts_with(&query_norm) {
            1
        } else {
            2
        };
        (
            bucket,
            name_norm.len(),
            -(data.end_year.unwrap_or(-9999)),
            data.name.to_lowercase(),
        )
    });

    all_runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_group_series_splits_reboots() {
        let results = vec![
            (
                "Ultimate Spider-Man #1 (2000)".to_string(),
                "https://example.com/2000-1".to_string(),
            ),
            (
                "Ultimate Spider-Man #2 (2000)".to_string(),
                "https://example.com/2000-2".to_string(),
            ),
            (
                "Ultimate Spider-Man #1 (2024)".to_string(),
                "https://example.com/2024-1".to_string(),
            ),
            (
                "Ultimate Spider-Man Vol. 1 (2024)".to_string(),
                "https://example.com/vol1".to_string(),
            ),
        ];
        let groups = group_series(&results, "Ultimate Spider-Man", true);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].end_year, Some(2024));
        assert_eq!(groups[0].issues.len(), 1);
        assert_eq!(groups[1].end_year, Some(2000));
        assert_eq!(groups[1].issues.len(), 2);
    }

    #[test]
    fn test_year_window_for_issue() {
        let mut issues = BTreeMap::new();
        issues.insert(1, Some(2024));
        issues.insert(3, Some(2024));
        let run = SeriesRun {
            name: "Test".to_string(),
            start_year: Some(2024),
            end_year: Some(2024),
            issues,
            urls: HashMap::new(),
        };
        assert_eq!(year_window_for_issue(&run, 1), Some((2024, 2024)));
        assert_eq!(year_window_for_issue(&run, 2), Some((2023, 2025)));
    }
}
