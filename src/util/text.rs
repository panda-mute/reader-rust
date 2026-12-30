use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::HashMap;
use std::sync::Mutex;

/// Compiled patterns, `None` for those the `regex` crate does not support.
static REGEX_CACHE: Lazy<Mutex<HashMap<String, Option<Regex>>>> = Lazy::new(Default::default);
const REGEX_CACHE_LIMIT: usize = 256;

/// Compile `pattern`, or reuse it. Rules apply the same few patterns to every item of
/// a list, and compiling costs far more than matching such short texts.
pub fn cached_regex(pattern: &str) -> Option<Regex> {
    let cache = || REGEX_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(known) = cache().get(pattern) {
        return known.clone();
    }
    // Compiled without holding the lock, as it can take milliseconds.
    let compiled = Regex::new(pattern).ok();
    let mut cache = cache();
    if cache.len() >= REGEX_CACHE_LIMIT {
        cache.clear();
    }
    cache.insert(pattern.to_string(), compiled.clone());
    compiled
}

pub fn strip_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn apply_regex_replace(input: &str, pattern: &str, replace: &str) -> String {
    if let Some(re) = cached_regex(pattern) {
        re.replace_all(input, replace).to_string()
    } else {
        input.to_string()
    }
}

pub fn normalize_source_url(input: &str) -> String {
    input
        .chars()
        .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'))
        .collect::<String>()
        .trim()
        .to_string()
}

pub fn repair_encoded_url(input: &str) -> String {
    let normalized = normalize_source_url(input);
    let lower = normalized.to_ascii_lowercase();
    let Some(encoded_q) = lower.find("%3f") else {
        return normalized;
    };
    if normalized[..encoded_q].contains('?') {
        return normalized;
    }

    normalized
        .replace("%3F", "?")
        .replace("%3f", "?")
        .replace("%26", "&")
        .replace("%3D", "=")
        .replace("%3d", "=")
        .replace("%23", "#")
}
