//! Configuration table overlays, variable expansion and URL redaction.

use super::*;

pub(super) fn redact_url(url: &str) -> String {
    if let Some(scheme_end) = url.find("://") {
        let rest = &url[scheme_end + 3..];
        let host_end = rest.find('/').unwrap_or(rest.len());
        if let Some(at) = rest[..host_end].rfind('@') {
            return format!("{}://<redacted>@{}", &url[..scheme_end], &rest[at + 1..]);
        }
    }
    url.to_owned()
}

/// Expand `${VAR}` and `${VAR:-default}` in every string of `table` (recursively).
/// Unknown variables without a default expand to the empty string.
pub fn expand_env_table(table: &mut toml::Table, lookup: &dyn Fn(&str) -> Option<String>) {
    fn value(v: &mut toml::Value, lookup: &dyn Fn(&str) -> Option<String>) {
        match v {
            toml::Value::String(s) => {
                if s.contains("${") {
                    *s = expand_env(s, lookup);
                }
            }
            toml::Value::Array(items) => items.iter_mut().for_each(|i| value(i, lookup)),
            toml::Value::Table(t) => t.iter_mut().for_each(|(_, i)| value(i, lookup)),
            _ => {}
        }
    }
    table.iter_mut().for_each(|(_, v)| value(v, lookup));
}

/// Expand `${VAR}` / `${VAR:-default}` in one string.
pub fn expand_env(s: &str, lookup: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let expr = &after[..end];
        let (name, default) = match expr.split_once(":-") {
            Some((n, d)) => (n, Some(d)),
            None => (expr, None),
        };
        match lookup(name).filter(|v| !v.is_empty()) {
            Some(v) => out.push_str(&v),
            None => out.push_str(default.unwrap_or("")),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Merge `top` into `base`: nested tables merge key by key, everything else replaces.
pub fn merge_tables(base: &mut toml::Table, top: toml::Table) {
    for (key, value) in top {
        match (base.get_mut(&key), value) {
            (Some(toml::Value::Table(b)), toml::Value::Table(t)) => merge_tables(b, t),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

/// Apply `SPACE3D__A__B=value` overrides to a parsed TOML table.
///
/// Segments are lower-cased and nested tables are created as needed. The value is parsed as a
/// TOML value (`8080`, `true`, `"x"`, `["a", "b"]`, `{ k = 1 }`), falling back to a plain
/// string (`0.0.0.0:7777`, `game-server`).
pub fn overlay_env(table: &mut toml::Table, vars: impl IntoIterator<Item = (String, String)>) {
    const PREFIX: &str = "SPACE3D__";
    for (name, raw) in vars {
        let Some(path) = name.strip_prefix(PREFIX) else {
            continue;
        };
        let segments: Vec<String> = path
            .split("__")
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase())
            .collect();
        let Some((last, parents)) = segments.split_last() else {
            continue;
        };
        set_path(table, parents, last, parse_env_value(&raw));
    }
}

fn set_path(table: &mut toml::Table, parents: &[String], last: &str, value: toml::Value) {
    match parents.split_first() {
        None => {
            table.insert(last.to_owned(), value);
        }
        Some((seg, rest)) => {
            let entry = table
                .entry(seg.clone())
                .or_insert_with(|| toml::Value::Table(toml::Table::new()));
            if !entry.is_table() {
                *entry = toml::Value::Table(toml::Table::new());
            }
            if let Some(t) = entry.as_table_mut() {
                set_path(t, rest, last, value);
            }
        }
    }
}

fn parse_env_value(raw: &str) -> toml::Value {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return toml::Value::String(String::new());
    }
    match format!("v = {trimmed}").parse::<toml::Table>() {
        Ok(mut t) => t.remove("v").unwrap_or_else(|| toml::Value::String(raw.to_owned())),
        Err(_) => toml::Value::String(raw.to_owned()),
    }
}
