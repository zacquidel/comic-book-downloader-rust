use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

const CONFIG_PATH: &str = "config.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_true")]
    pub check_updates: bool,
    #[serde(default = "default_true")]
    pub ignore_packs: bool,
    #[serde(default = "default_true")]
    pub auto_rename: bool,
    #[serde(default = "default_download_dir")]
    pub download_dir: String,
}

fn default_true() -> bool {
    true
}

fn default_download_dir() -> String {
    "downloads".to_string()
}

impl Default for Config {
    fn default() -> Self {
        Self {
            check_updates: true,
            ignore_packs: true,
            auto_rename: true,
            download_dir: default_download_dir(),
        }
    }
}

pub fn load_config() -> Config {
    if Path::new(CONFIG_PATH).exists()
        && let Ok(content) = fs::read_to_string(CONFIG_PATH)
        && let Ok(cfg) = serde_json::from_str::<Config>(&content)
    {
        return cfg;
    }
    Config::default()
}

pub fn save_config(config: &Config) {
    if let Ok(json) = serde_json::to_string_pretty(config) {
        let _ = fs::write(CONFIG_PATH, json);
    }
}

static WS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static NON_ALNUM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").unwrap());
static YEAR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\((\d{4})\)").unwrap());
static INVALID_FILENAME_CHARS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[:*?"<>|/\\]"#).unwrap());
static EXT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(cbz|cbr)$").unwrap());
static PARENS_OR_BRACKETS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*(?:\([^)]*\)|\[[^\]]*\])").unwrap());
static HASH_ISSUE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"#\s*(\d+(?:\.\d+)?)").unwrap());
static PACK_AFTER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*(?:[-–—+&,]|\bto\b)\s*#?\s*\d+").unwrap());
static NUMBER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\d+(?:\.\d+)?)\b").unwrap());
static PACK_BETWEEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*(?:[-–—+&,]|\bto\b)\s*$").unwrap());
static VOL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(vol|v|volume)\.?\s*0*(\d+)\b").unwrap());
static LEADING_DIGIT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+\b").unwrap());
static LEADING_NONWORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[^\w]+").unwrap());
static TPB_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\btpb\b").unwrap());
static BANNED_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:vol|collection|omnibus|tpb|incursion|special|annual|w\.i\.p)\b").unwrap()
});
static LEADING_THE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^the\s+").unwrap());
static CAMEL_SPLIT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([a-z0-9])([A-Z])").unwrap());
static DECIMAL_SUFFIX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\.\d").unwrap());

const ALIAS_PATTERNS: &[(&str, &str)] = &[
    ("supersons", "super sons"),
    ("spiderman", "spider man"),
    ("ironman", "iron man"),
    ("wonderwoman", "wonder woman"),
    ("xmen", "x-men"),
    ("x men", "x-men"),
    ("spidergwen", "spider gwen"),
    ("spiderwoman", "spider woman"),
    ("greenlantern", "green lantern"),
    ("greenarrow", "green arrow"),
    ("ghostrider", "ghost rider"),
    ("starwars", "star wars"),
    ("blackpanther", "black panther"),
    ("blackwidow", "black widow"),
    ("captainamerica", "captain america"),
    ("moonknight", "moon knight"),
    ("redhood", "red hood"),
    ("redrobin", "red robin"),
    ("blackcanary", "black canary"),
    ("poisonivy", "poison ivy"),
    ("harleyquinn", "harley quinn"),
    ("swampthing", "swamp thing"),
    ("teenttians", "teen titans"),
    ("teentitans", "teen titans"),
    ("killerfrost", "killer frost"),
    ("beastboy", "beast boy"),
    ("silversurfer", "silver surfer"),
    ("doctorstrange", "doctor strange"),
    ("doctordoom", "doctor doom"),
    ("ironfist", "iron fist"),
    ("lukecage", "luke cage"),
    ("antman", "ant man"),
    ("msmarvel", "ms marvel"),
    ("captainmarvel", "captain marvel"),
    ("squirrelgirl", "squirrel girl"),
    ("fantasticfour", "fantastic four"),
    ("newmutants", "new mutants"),
    ("starlord", "star lord"),
    ("wintersolider", "winter soldier"),
    ("winter solider", "winter soldier"),
    ("wintersoldier", "winter soldier"),
    ("falconandwintersoldier", "falcon and winter soldier"),
    ("judgedredd", "judge dredd"),
    ("redsonja", "red sonja"),
    ("tankgirl", "tank girl"),
    ("drstrange", "doctor strange"),
    ("dr strange", "doctor strange"),
];

static ALIAS_REGEXES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    ALIAS_PATTERNS
        .iter()
        .map(|(k, v)| {
            let re = Regex::new(&format!(r"(?i)\b{}\b", regex::escape(k))).unwrap();
            (re, *v)
        })
        .collect()
});

pub fn clean(text: &str) -> String {
    WS_RE.replace_all(text, " ").trim().to_string()
}

pub fn normalize_comic_name(text: &str) -> String {
    NON_ALNUM_RE.replace_all(&text.to_lowercase(), "").to_string()
}

pub fn normalize_issue(issue: &str) -> String {
    let s = issue.trim();
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(n) = s.parse::<u64>() {
            return n.to_string();
        }
    }
    if let Some((whole, frac)) = s.split_once('.')
        && !whole.is_empty()
        && !frac.is_empty()
        && whole.bytes().all(|b| b.is_ascii_digit())
        && frac.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n) = whole.parse::<u64>()
    {
        return format!("{n}.{frac}");
    }
    s.to_string()
}

/// Formats an issue number with 3-digit zero padding on its whole-number part
/// (`"1"` -> `"001"`, `"12.5"` -> `"012.5"`, `"1000"` -> `"1000"`).
pub fn format_issue_number(issue: &str) -> String {
    let norm = normalize_issue(issue);
    if !norm.is_empty() && norm.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(n) = norm.parse::<u64>() {
            return format!("{n:03}");
        }
    }
    if let Some((whole, frac)) = norm.split_once('.')
        && !whole.is_empty()
        && !frac.is_empty()
        && whole.bytes().all(|b| b.is_ascii_digit())
        && frac.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n) = whole.parse::<u64>()
    {
        return format!("{n:03}.{frac}");
    }
    norm
}

pub fn is_valid_year(year: &str) -> bool {
    let y = year.trim();
    y.len() == 4
        && y.bytes().all(|b| b.is_ascii_digit())
        && y.parse::<u16>().is_ok_and(|n| (1900..=2099).contains(&n))
}

pub fn sanitize_filename_component(name: &str) -> String {
    clean(&INVALID_FILENAME_CHARS.replace_all(&name.replace('_', " "), ""))
}

pub fn extract_year(filename: &str) -> Option<String> {
    YEAR_RE
        .captures_iter(filename)
        .filter_map(|c| c.get(1).map(|m| m.as_str()))
        .find(|y| is_valid_year(y))
        .map(str::to_string)
}

fn trim_series_name(s: &str) -> String {
    clean(
        s.replace('_', " ")
            .trim_matches(|c: char| matches!(c, ' ' | '-' | '_' | '–' | '—' | ':')),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedComic {
    pub series: String,
    pub series_start_year: Option<String>,
    pub issue: String,
    pub year: Option<String>,
}

/// Parses a comic filename into series, optional series start year (e.g. `Lucifer (2000) #008 (2001)`),
/// normalized issue number, and optional issue publication year.
pub fn parse_comic_filename_detailed(filename: &str, ignore_packs: bool) -> Option<ParsedComic> {
    let name = EXT_RE.replace(filename, "");
    let name_spaced = name.replace('_', " ");

    if let Some(cap) = HASH_ISSUE_RE.captures(&name_spaced) {
        let full = cap.get(0).unwrap();
        let before_raw = &name_spaced[..full.start()];
        let after_raw = &name_spaced[full.end()..];
        let after_clean = PARENS_OR_BRACKETS_RE
            .replace_all(after_raw, "")
            .trim()
            .to_string();
        if ignore_packs && PACK_AFTER_RE.is_match(&after_clean) {
            return None;
        }

        let series_start_year = YEAR_RE
            .captures_iter(before_raw)
            .filter_map(|c| c.get(1).map(|m| m.as_str()))
            .filter(|y| is_valid_year(y))
            .last()
            .map(str::to_string);
        let year = YEAR_RE
            .captures_iter(after_raw)
            .filter_map(|c| c.get(1).map(|m| m.as_str()))
            .find(|y| is_valid_year(y))
            .map(str::to_string);

        let before_clean = PARENS_OR_BRACKETS_RE.replace_all(before_raw, "");
        let series = trim_series_name(&before_clean);
        let issue = normalize_issue(cap.get(1).unwrap().as_str());
        return Some(ParsedComic {
            series,
            series_start_year,
            issue,
            year,
        });
    }

    let name_clean = PARENS_OR_BRACKETS_RE
        .replace_all(&name_spaced, "")
        .trim()
        .to_string();
    let numbers: Vec<regex::Match<'_>> = NUMBER_RE.find_iter(&name_clean).collect();
    if numbers.is_empty() {
        return None;
    }

    let mut idx = numbers.len() - 1;
    let mut last = numbers[idx];
    let mut issue = normalize_issue(last.as_str());

    if issue.len() == 4 && (issue.starts_with("19") || issue.starts_with("20")) {
        if numbers.len() > 1 {
            idx -= 1;
            last = numbers[idx];
            issue = normalize_issue(last.as_str());
        } else {
            return None;
        }
    }

    if idx > 0 {
        let prev = numbers[idx - 1];
        let between = &name_clean[prev.end()..last.start()];
        let prev_val = prev.as_str().parse::<f64>().ok();
        let last_val = last.as_str().parse::<f64>().ok();
        if PACK_BETWEEN_RE.is_match(between)
            && matches!((prev_val, last_val), (Some(p), Some(l)) if p < l)
        {
            if ignore_packs {
                return None;
            }
            last = prev;
            issue = normalize_issue(last.as_str());
        }
    }

    let series = trim_series_name(&name_clean[..last.start()]);
    let years: Vec<String> = YEAR_RE
        .captures_iter(&name_spaced)
        .filter_map(|c| c.get(1).map(|m| m.as_str()))
        .filter(|y| is_valid_year(y))
        .map(str::to_string)
        .collect();
    let (series_start_year, year) = match years.len() {
        0 => (None, None),
        1 => (None, Some(years[0].clone())),
        _ => (Some(years[0].clone()), Some(years[years.len() - 1].clone())),
    };

    Some(ParsedComic {
        series,
        series_start_year,
        issue,
        year,
    })
}

/// Splits a trailing volume number off a series name (`"Sky Vol. 3"` -> `("Sky", Some("3"))`).
pub fn split_series_volume(series: &str) -> (String, Option<String>) {
    if let Some(cap) = VOL_RE.captures(series) {
        let full = cap.get(0).unwrap();
        let name = trim_series_name(&series[..full.start()]);
        if !name.is_empty() && series[full.end()..].trim().is_empty() {
            return (name, Some(normalize_issue(&cap[2])));
        }
    }
    (series.to_string(), None)
}

/// Returns `(series, issue, year)` where `year` is `"Unknown"` if not found.
pub fn parse_comic_filename(
    filename: &str,
    ignore_packs: bool,
) -> Option<(String, String, String)> {
    let parsed = parse_comic_filename_detailed(filename, ignore_packs)?;
    let year = parsed
        .year
        .or(parsed.series_start_year)
        .unwrap_or_else(|| "Unknown".to_string());
    Some((parsed.series, parsed.issue, year))
}

/// Formats a single-issue comic filename in a Robin-friendly layout:
/// - With series start year and issue year: `Series (2000) #008 (2001).cbz`
/// - With only series start year: `Series (2000) #008.cbz`
/// - With only issue year: `Series #008 (2001).cbz`
/// - Without any year: `Series #008.cbz`
pub fn format_comic_name(
    series: &str,
    series_start_year: Option<&str>,
    issue: &str,
    issue_year: Option<&str>,
    ext: &str,
) -> String {
    let ext_lower = ext.to_lowercase();
    let ext_clean = if ext_lower == ".cbz" || ext_lower == ".cbr" {
        ext_lower.as_str()
    } else {
        ".cbz"
    };
    let series_clean = sanitize_filename_component(series);
    let issue_padded = format_issue_number(issue);
    let start = series_start_year.map(str::trim).filter(|y| is_valid_year(y));
    let yr = issue_year.map(str::trim).filter(|y| is_valid_year(y));

    match (start, yr) {
        (Some(s), Some(y)) => format!("{series_clean} ({s}) #{issue_padded} ({y}){ext_clean}"),
        (Some(s), None) => format!("{series_clean} ({s}) #{issue_padded}{ext_clean}"),
        (None, Some(y)) => format!("{series_clean} #{issue_padded} ({y}){ext_clean}"),
        (None, None) => format!("{series_clean} #{issue_padded}{ext_clean}"),
    }
}

/// Returns `(series, vol_num, subtitle, year)`.
pub fn parse_volume_filename(filename: &str) -> Option<(String, String, String, String)> {
    let name = EXT_RE.replace(filename, "");
    if HASH_ISSUE_RE.is_match(&name) {
        return None;
    }
    let year = extract_year(&name).unwrap_or_else(|| "Unknown".to_string());
    let name_clean = PARENS_OR_BRACKETS_RE.replace_all(&name, "").trim().to_string();

    let cap = VOL_RE.captures(&name_clean)?;
    let full = cap.get(0).unwrap();
    let kw = cap.get(1).unwrap().as_str();
    let vol_raw = cap.get(2).unwrap().as_str();

    let post_raw = name_clean[full.end()..].trim();
    if kw.eq_ignore_ascii_case("v") && LEADING_DIGIT_RE.is_match(post_raw) {
        return None;
    }

    let vol_num = normalize_issue(vol_raw);
    let series_raw = WS_RE.replace_all(name_clean[..full.start()].trim(), " ");
    let series = series_raw
        .trim_matches(|c: char| matches!(c, ' ' | '-' | '_' | ':'))
        .to_string();
    if series.is_empty() {
        return None;
    }

    let subtitle_step = LEADING_NONWORD_RE.replace(post_raw, "");
    let subtitle_step = subtitle_step.trim();
    let subtitle_no_tpb = TPB_RE.replace_all(subtitle_step, "");
    let subtitle = subtitle_no_tpb
        .trim_matches(|c: char| matches!(c, ' ' | '-' | '_' | ':'))
        .to_string();
    let subtitle = clean(&subtitle);

    Some((series, vol_num, subtitle, year))
}

pub fn format_volume_name(
    series: &str,
    vol_num: &str,
    subtitle: &str,
    year: &str,
    ext: &str,
) -> String {
    let ext_lower = ext.to_lowercase();
    let ext_clean = if ext_lower == ".cbz" || ext_lower == ".cbr" {
        ext_lower.as_str()
    } else {
        ".cbz"
    };
    let series_clean = sanitize_filename_component(series);
    let subtitle_clean = sanitize_filename_component(subtitle);
    let vol_clean = normalize_issue(vol_num);
    let year_suffix = if is_valid_year(year) {
        format!(" ({})", year.trim())
    } else {
        String::new()
    };
    if !subtitle_clean.is_empty() {
        format!("{series_clean} Vol. {vol_clean} - {subtitle_clean}{year_suffix}{ext_clean}")
    } else {
        format!("{series_clean} Vol. {vol_clean}{year_suffix}{ext_clean}")
    }
}

pub fn match_title_to_issue(title: &str, comic: &str, issue: &str, ignore_packs: bool) -> bool {
    let t = title.to_lowercase();
    if BANNED_RE.is_match(&t) {
        return false;
    }

    let lower_comic = comic.trim().to_lowercase();
    let clean_comic = LEADING_THE_RE.replace(&lower_comic, "");
    let escaped_comic = regex::escape(&clean_comic);
    let target_issue = regex::escape(&normalize_issue(issue));

    let pat = format!(r"^(?:the\s+)?{escaped_comic}\b\s*(?:#|–|-|_)?\s*0*{target_issue}\b");
    let Ok(re) = Regex::new(&pat) else {
        return false;
    };

    let Some(m) = re.find(&t) else {
        return false;
    };

    let after = &t[m.end()..];
    if DECIMAL_SUFFIX_RE.is_match(after) {
        return false;
    }
    if ignore_packs && PACK_AFTER_RE.is_match(after) {
        return false;
    }
    true
}

pub fn find_exact_issue(
    results: &[(String, String)],
    comic: &str,
    issue: &str,
    ignore_packs: bool,
    year: Option<&str>,
    year_range: Option<(i32, i32)>,
) -> Option<String> {
    if let Some((low, high)) = year_range {
        let mut matches: Vec<(i32, &str)> = Vec::new();
        let mut undated: Option<&str> = None;
        for (title, url) in results {
            if !match_title_to_issue(title, comic, issue, ignore_packs) {
                continue;
            }
            if let Some(y_str) = extract_year(title) {
                if let Ok(y) = y_str.parse::<i32>()
                    && (low..=high).contains(&y)
                {
                    matches.push((y, url.as_str()));
                }
            } else if undated.is_none() {
                undated = Some(url.as_str());
            }
        }
        if !matches.is_empty() {
            let target = year
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or((low + high) / 2);
            matches.sort_by_key(|(y, _)| (y - target).abs());
            return Some(matches[0].1.to_string());
        }
        return undated.map(|s| s.to_string());
    }

    if let Some(y) = year
        && y != "Unknown"
    {
        for (title, url) in results {
            if extract_year(title).as_deref() == Some(y)
                && match_title_to_issue(title, comic, issue, ignore_packs)
            {
                return Some(url.clone());
            }
        }
    }

    for (title, url) in results {
        if match_title_to_issue(title, comic, issue, ignore_packs) {
            return Some(url.clone());
        }
    }
    None
}

pub fn preprocess_search_query(query: &str) -> String {
    let mut q = CAMEL_SPLIT_RE.replace_all(query, "$1 $2").to_string();
    for (re, replacement) in ALIAS_REGEXES.iter() {
        q = re.replace_all(&q, *replacement).to_string();
    }
    q
}

pub fn sanitize_text(text: &str) -> String {
    let mut out = text.to_string();
    let username = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .or_else(|_| std::env::var("LOGNAME"))
        .ok();
    if let Some(user) = username
        && !user.is_empty()
    {
        out = out.replace(&user, "<USER>");
        out = out.replace(&user.to_lowercase(), "<USER>");
        out = out.replace(&user.to_uppercase(), "<USER>");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_comic_filename_hash_and_plain() {
        let p = parse_comic_filename(
            "Ultimate Spider-Man 001 (2024) (Digital) (Shan-Empire).cbz",
            true,
        );
        assert_eq!(
            p,
            Some((
                "Ultimate Spider-Man".to_string(),
                "1".to_string(),
                "2024".to_string()
            ))
        );

        let p2 = parse_comic_filename("Batman #005 (2023).cbr", true);
        assert_eq!(
            p2,
            Some(("Batman".to_string(), "5".to_string(), "2023".to_string()))
        );

        assert_eq!(
            parse_comic_filename("Batman #1-5 (2023).cbz", true),
            None
        );
        assert_eq!(
            parse_comic_filename("Batman 1 - 5 (2023).cbz", true),
            None
        );
        assert_eq!(
            parse_comic_filename("Batman 1 - 5 (2023).cbz", false),
            Some(("Batman".to_string(), "1".to_string(), "2023".to_string()))
        );
        assert_eq!(
            parse_comic_filename("Batman (2023).cbz", true),
            None
        );
        assert_eq!(
            parse_comic_filename("Batman #12.5 (2023).cbz", true),
            Some((
                "Batman".to_string(),
                "12.5".to_string(),
                "2023".to_string()
            ))
        );
    }

    #[test]
    fn test_parse_volume_filename() {
        assert_eq!(
            parse_volume_filename("Saga Vol. 01 - Subtitle TPB (2012).cbz"),
            Some((
                "Saga".to_string(),
                "1".to_string(),
                "Subtitle".to_string(),
                "2012".to_string()
            ))
        );
        assert_eq!(
            parse_volume_filename("Batman v2 001 (2011).cbz"),
            None
        );
        assert_eq!(
            parse_volume_filename("Batman Vol. 1 #5 (2011).cbz"),
            None
        );
        assert_eq!(
            format_volume_name("Saga", "1", "Subtitle", "2012", ".cbz"),
            "Saga Vol. 1 - Subtitle (2012).cbz"
        );
    }

    #[test]
    fn test_match_title_to_issue() {
        assert!(match_title_to_issue(
            "Ultimate Spider-Man #001 (2024)",
            "Ultimate Spider-Man",
            "1",
            true
        ));
        assert!(match_title_to_issue(
            "The Batman #1 (2024)",
            "Batman",
            "1",
            true
        ));
        assert!(!match_title_to_issue(
            "Batman #1.5 (2024)",
            "Batman",
            "1",
            true
        ));
        assert!(!match_title_to_issue(
            "Batman #1-5 (2024)",
            "Batman",
            "1",
            true
        ));
        assert!(!match_title_to_issue(
            "Batman Annual #1 (2024)",
            "Batman",
            "1",
            true
        ));
    }

    #[test]
    fn test_preprocess_search_query() {
        assert_eq!(preprocess_search_query("SuperSons"), "Super Sons");
        assert_eq!(preprocess_search_query("spiderman"), "spider man");
        assert_eq!(preprocess_search_query("xmen"), "x-men");
    }

    #[test]
    fn test_robin_friendly_formatting_and_roundtrip() {
        assert!(Config::default().auto_rename);

        assert_eq!(format_issue_number("1"), "001");
        assert_eq!(format_issue_number("012"), "012");
        assert_eq!(format_issue_number("12.5"), "012.5");
        assert_eq!(format_issue_number("1000"), "1000");

        assert_eq!(
            format_comic_name("Lucifer", Some("2000"), "8", Some("2001"), ".cbz"),
            "Lucifer (2000) #008 (2001).cbz"
        );
        assert_eq!(
            format_comic_name("Ultimate_Spider-Man", None, "1", Some("2024"), ".cbz"),
            "Ultimate Spider-Man #001 (2024).cbz"
        );
        assert_eq!(
            format_comic_name("Batman: Year One", None, "1", Some("Unknown"), ".cbr"),
            "Batman Year One #001.cbr"
        );
        assert_eq!(
            format_volume_name("Saga", "01", "", "Unknown", ".cbz"),
            "Saga Vol. 1.cbz"
        );

        let parsed =
            parse_comic_filename_detailed("Lucifer (2000) #008 (2001).cbz", true).unwrap();
        assert_eq!(parsed.series, "Lucifer");
        assert_eq!(parsed.series_start_year.as_deref(), Some("2000"));
        assert_eq!(parsed.issue, "8");
        assert_eq!(parsed.year.as_deref(), Some("2001"));
        assert_eq!(
            format_comic_name(
                &parsed.series,
                parsed.series_start_year.as_deref(),
                &parsed.issue,
                parsed.year.as_deref(),
                ".cbz",
            ),
            "Lucifer (2000) #008 (2001).cbz"
        );

        let underscored = parse_comic_filename_detailed(
            "Ultimate_Spider-Man_001_(2024)_(Digital)_[Zone-Empire].cbz",
            true,
        )
        .unwrap();
        assert_eq!(underscored.series, "Ultimate Spider-Man");
        assert_eq!(underscored.issue, "1");
        assert_eq!(underscored.year.as_deref(), Some("2024"));
    }
}
