//! What [`HttpServer::serve_dir`](super::HttpServer::serve_dir) adds to serving the files of a folder: hidden files
//! are not served, and a client uses nothing that it holds without asking whether it is still the same.

use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use percent_encoding::percent_decode_str;
use std::hash::{DefaultHasher, Hasher};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// 1 January 2000. An older date is not the file's own: archives and builds that come out the same everywhere give
/// every file one date (1970, 1980), and then a date and a size do not tell two contents apart.
const NO_DATE: Duration = Duration::from_secs(946_684_800);

/// Whether a file or folder of this name is kept to itself, as `.env` and `.git` are. `.well-known` is meant to be read
/// (RFC 8615).
fn kept(name: &[u8]) -> bool {
    name.starts_with(b".") && name != b".well-known"
}

/// A name for what is in those files of `dir` whose dates say nothing. It is part of every `ETag`.
pub(super) fn stamp(dir: &Path) -> Arc<str> {
    let mut hash = DefaultHasher::new();
    read_undated(dir, dir, &mut hash);
    format!("{:016x}", hash.finish()).into()
}

fn read_undated(root: &Path, dir: &Path, hash: &mut DefaultHasher) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        if kept(entry.file_name().as_encoded_bytes()) {
            continue;
        }
        let path = entry.path();
        // A link to a folder is not followed here: it could lead back above itself.
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            read_undated(root, &path, hash);
            continue;
        }
        let undated = std::fs::metadata(&path)
            .is_ok_and(|file| file.is_file() && file.modified().is_ok_and(|at| at < SystemTime::UNIX_EPOCH + NO_DATE));
        if undated && let Ok(bytes) = std::fs::read(&path) {
            hash.write(path.strip_prefix(root).unwrap_or(&path).as_os_str().as_encoded_bytes());
            hash.write_usize(bytes.len());
            hash.write(&bytes);
        }
    }
}

/// Around the files of a folder: what is not served, and what a client may keep.
pub(super) async fn guard(State(stamp): State<Arc<str>>, mut request: Request, next: Next) -> Response {
    if hidden(request.uri().path()) {
        return (StatusCode::NOT_FOUND, [(header::CACHE_CONTROL, "no-cache")]).into_response();
    }
    let headers = request.headers_mut();
    // A date does not tell what is in a file: only the ETag answers for what a client holds.
    headers.remove(header::IF_MODIFIED_SINCE);
    headers.remove(header::IF_UNMODIFIED_SINCE);
    headers.remove(header::IF_MATCH);
    // A part is only given with the whole: simpler than matching the client's ETag.
    if headers.remove(header::IF_RANGE).is_some() {
        headers.remove(header::RANGE);
    }
    if let Some(theirs) = headers.remove(header::IF_NONE_MATCH)
        && let Some(ours) = theirs.to_str().ok().and_then(|tags| unstamped(tags, &stamp))
    {
        headers.insert(header::IF_NONE_MATCH, ours);
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.remove(header::LAST_MODIFIED);
    if let Some(etag) = headers.get(header::ETAG).and_then(|etag| stamped(etag, &stamp)) {
        headers.insert(header::ETAG, etag);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    // What a `.dll` is called by default says "a program of Windows, to download". A page reads its bytes.
    if headers
        .get(header::CONTENT_TYPE)
        .is_some_and(|kind| kind == "application/x-msdownload")
    {
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
    }
    response
}

/// Whether a request path names something [`kept`], such as `.env` or `.git/config`, or has a `.` or `..` in it.
fn hidden(path: &str) -> bool {
    percent_decode_str(path)
        .decode_utf8_lossy()
        .split(['/', '\\'])
        .any(|part| kept(part.as_bytes()))
}

/// `"<stamp>.<the ETag of the file>"`.
fn stamped(etag: &HeaderValue, stamp: &str) -> Option<HeaderValue> {
    let tag = etag.to_str().ok()?.strip_prefix('"')?;
    HeaderValue::from_str(&format!("\"{stamp}.{tag}")).ok()
}

/// The tags of an `If-None-Match` as they were before [`stamped`]. Those of another stamp are left out.
fn unstamped(tags: &str, stamp: &str) -> Option<HeaderValue> {
    let ours: Vec<String> = tags
        .split(',')
        .filter_map(|tag| {
            let tag = tag.trim();
            if tag == "*" {
                return Some(tag.to_owned());
            }
            let (weak, tag) = tag.strip_prefix("W/").map_or(("", tag), |tag| ("W/", tag));
            let tag = tag.strip_prefix('"')?.strip_prefix(stamp)?.strip_prefix('.')?;
            Some(format!("{weak}\"{tag}"))
        })
        .collect();
    if ours.is_empty() {
        return None;
    }
    HeaderValue::from_str(&ours.join(", ")).ok()
}
