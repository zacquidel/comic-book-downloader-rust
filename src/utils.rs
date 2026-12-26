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
    #[serde(default)]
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
            auto_rename: false,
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
static EXT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(cbz|cbr)$").unwrap());
static PARENS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\([^)]*\)").unwrap());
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
    s.to_string()
}

pub fn extract_year(filename: &str) -> Option<String> {
    YEAR_RE
        .captures(filename)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

fn trim_series_name(s: &str) -> String {
    s.trim_matches(|c: char| matches!(c, ' ' | '-' | '_' | '–' | '—' | ':'))
        .to_string()
}

/// Returns `(series, issue, year)` where `year` is `"Unknown"` if not found.
pub fn parse_comic_filename(
    filename: &str,
    ignore_packs: bool,
) -> Option<(String, String, String)> {
    let name = EXT_RE.replace(filename, "");
    let year = extract_year(&name);
    let name_clean = PARENS_RE.replace_all(&name, "").trim().to_string();

    if let Some(cap) = HASH_ISSUE_RE.captures(&name_clean) {
        let full = cap.get(0).unwrap();
        let after = &name_clean[full.end()..];
        if ignore_packs && PACK_AFTER_RE.is_match(after) {
            return None;
        }
        let issue = normalize_issue(cap.get(1).unwrap().as_str());
        let series = trim_series_name(&name_clean[..full.start()]);
        return Some((series, issue, year.unwrap_or_else(|| "Unknown".to_string())));
    }

    let search_clean = name_clean.replace('_', " ");
    let numbers: Vec<regex::Match<'_>> = NUMBER_RE.find_iter(&search_clean).collect();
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
        let between = &search_clean[prev.end()..last.start()];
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
    Some((series, issue, year.unwrap_or_else(|| "Unknown".to_string())))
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
    if !subtitle.is_empty() {
        format!("{series} Vol. {vol_num} - {subtitle} ({year}){ext_clean}")
    } else {
        format!("{series} Vol. {vol_num} ({year}){ext_clean}")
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
}
