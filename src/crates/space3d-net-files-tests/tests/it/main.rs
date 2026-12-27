//! What `HttpServer::serve_dir` gives of a folder, and what a client may keep of it.
#![cfg(not(target_arch = "wasm32"))]

use space3d_net::prelude::*;
use space3d_net::server::axum::routing::get;
use std::fs::File;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// A web build in `site/`, with files there that are not for others, and a secret beside the folder.
fn folder() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, content) in [
        ("secret.txt", "beside the folder"),
        ("site/index.html", "<h1>page</h1>"),
        ("site/engine_bg.wasm", "\0asm"),
        ("site/game/game.dll", "MZ"),
        ("site/.env", "KEY=1"),
        ("site/.git/config", "[core]"),
        ("site/game/.hidden", "x"),
        ("site/.well-known/assetlinks.json", "[]"),
    ] {
        write(&dir.path().join(name), content.as_bytes());
    }
    dir
}

fn write(file: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, bytes).unwrap();
}

fn serve(dir: &tempfile::TempDir) -> ServerHandle {
    HttpServer::new()
        .serve_dir("/", dir.path().join("site"))
        .start()
        .expect("bind localhost:0")
}

struct Reply {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }
}

/// `GET path` as it is written here: a client library would tidy the dots of a path away.
fn ask(server: &ServerHandle, path: &str, headers: &[(&str, &str)]) -> Reply {
    let addr = server.local_addr();
    let mut request = format!("GET {path} HTTP/1.1\r\nhost: {addr}\r\nconnection: close\r\n");
    for (name, value) in headers {
        request.push_str(name);
        request.push_str(": ");
        request.push_str(value);
        request.push_str("\r\n");
    }
    request.push_str("\r\n");
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).unwrap();
    let end = bytes.windows(4).position(|w| w == b"\r\n\r\n").expect("a whole reply");
    let head = String::from_utf8_lossy(&bytes[..end]).into_owned();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    Reply {
        status,
        head,
        body: bytes[end + 4..].to_vec(),
    }
}

#[test]
fn hidden_files_and_files_beside_the_folder_are_not_served() {
    let dir = folder();
    let server = serve(&dir);
    for path in [
        "/.env",
        "/%2eenv",
        "/.git/config",
        "/game/.hidden",
        "/.well-known/../.env",
        "/../secret.txt",
        "/%2e%2e/secret.txt",
        "/..%2fsecret.txt",
        "/..%5csecret.txt",
        "/game/%2e%2e/%2e%2e/secret.txt",
    ] {
        let reply = ask(&server, path, &[]);
        assert_eq!(reply.status, 404, "{path}: {}", reply.head);
    }
    // Meant to be read.
    let links = ask(&server, "/.well-known/assetlinks.json", &[]);
    assert_eq!((links.status, links.body.as_slice()), (200, b"[]".as_slice()));
}

/// Windows opens a file by more names than the one that its folder lists. Only that one is served.
#[cfg(windows)]
#[test]
fn on_windows_a_file_is_served_by_its_listed_name_only() {
    let dir = folder();
    // A stream of a file, as the one that a download is marked with, which says where it came from.
    write(
        &dir.path().join("site/game/game.dll:Zone.Identifier"),
        b"HostUrl=private",
    );
    let server = serve(&dir);
    for path in [
        "/game/game.dll:Zone.Identifier",
        "/game/game.dll%3AZone.Identifier",
        "/game/game.dll::$DATA",
        "/game/game.dll.",
        "/game/game.dll%20",
        "/game./game.dll",
        // The short names of `.env` and `.git`, where the volume makes such.
        "/ENV~1",
        "/GIT~1/config",
    ] {
        let reply = ask(&server, path, &[]);
        assert_eq!(reply.status, 404, "{path}: {}", reply.head);
    }
    // As everywhere on Windows, the case of a name does not matter.
    let reply = ask(&server, "/GAME/Game.DLL", &[]);
    assert_eq!((reply.status, reply.body.as_slice()), (200, b"MZ".as_slice()));
}

#[test]
fn a_folder_is_not_listed() {
    let dir = folder();
    let server = serve(&dir);
    let reply = ask(&server, "/game/", &[]);
    assert_eq!(reply.status, 404, "{}", reply.head);
    assert!(!String::from_utf8_lossy(&reply.body).contains("game.dll"));
}

#[test]
fn files_are_sent_as_what_they_are() {
    let dir = folder();
    let server = serve(&dir);
    for (path, kind) in [
        ("/", "text/html"),
        ("/engine_bg.wasm", "application/wasm"),
        ("/game/game.dll", "application/octet-stream"),
    ] {
        let reply = ask(&server, path, &[]);
        assert_eq!(reply.status, 200, "{path}");
        let sent = reply.header("content-type");
        assert!(
            sent.is_some_and(|sent| sent.starts_with(kind)),
            "{path}: {}",
            reply.head
        );
    }
}

#[test]
fn a_client_asks_each_time_and_keeps_what_is_the_same() {
    let dir = folder();
    let server = serve(&dir);
    let first = ask(&server, "/", &[]);
    assert_eq!(first.header("cache-control"), Some("no-cache"));
    assert_eq!(first.header("last-modified"), None);
    let tag = first.header("etag").expect("an ETag").to_owned();

    let again = ask(&server, "/", &[("if-none-match", tag.as_str())]);
    assert_eq!((again.status, again.body.len()), (304, 0), "{}", again.head);
    assert_eq!(again.header("cache-control"), Some("no-cache"));

    // A date alone does not answer for what a client holds.
    let dated = ask(&server, "/", &[("if-modified-since", "Fri, 01 Jan 2100 00:00:00 GMT")]);
    assert_eq!(dated.status, 200, "{}", dated.head);
    let other = ask(&server, "/", &[("if-none-match", "\"something else\"")]);
    assert_eq!(
        (other.status, other.body.as_slice()),
        (200, b"<h1>page</h1>".as_slice())
    );
}

#[test]
fn a_new_build_is_seen_though_every_file_has_one_date() {
    let dir = folder();
    let page = dir.path().join("site/index.html");
    // As from an archive that comes out the same everywhere: 1 January 1980.
    let build = |content: &str| {
        write(&page, content.as_bytes());
        let date = SystemTime::UNIX_EPOCH + Duration::from_secs(315_532_800);
        File::options()
            .write(true)
            .open(&page)
            .unwrap()
            .set_modified(date)
            .unwrap();
    };
    let tag = |server: &ServerHandle| ask(server, "/", &[]).header("etag").expect("an ETag").to_owned();

    build("<h1>page 1</h1>");
    let old = tag(&serve(&dir));
    assert_eq!(tag(&serve(&dir)), old, "the same files, the same ETag");

    build("<h1>page 2</h1>");
    let server = serve(&dir);
    let reply = ask(&server, "/", &[("if-none-match", old.as_str())]);
    assert_eq!(
        (reply.status, reply.body.as_slice()),
        (200, b"<h1>page 2</h1>".as_slice())
    );
    assert_ne!(tag(&server), old);
}

#[test]
fn a_compressed_copy_goes_to_a_client_that_takes_it() {
    let dir = folder();
    write(&dir.path().join("site/engine_bg.wasm.br"), b"small");
    let server = serve(&dir);
    let reply = ask(&server, "/engine_bg.wasm", &[("accept-encoding", "br")]);
    assert_eq!((reply.status, reply.body.as_slice()), (200, b"small".as_slice()));
    assert_eq!(reply.header("content-encoding"), Some("br"));
    assert_eq!(reply.header("content-type"), Some("application/wasm"));
    assert_eq!(reply.header("cache-control"), Some("no-cache"));
}

#[test]
fn a_route_comes_before_a_file_and_a_folder_may_be_served_under_a_route() {
    let dir = folder();
    write(&dir.path().join("site/api/hello"), b"a file");
    let server = HttpServer::new()
        .serve_dir("/", dir.path().join("site"))
        .serve_dir("/other", dir.path().join("site"))
        .route("/api/hello", get(|| async { "a route" }))
        .start()
        .expect("bind localhost:0");
    let hello = ask(&server, "/api/hello", &[]);
    assert_eq!((hello.status, hello.body.as_slice()), (200, b"a route".as_slice()));
    let under = ask(&server, "/other/index.html", &[]);
    assert_eq!(
        (under.status, under.body.as_slice()),
        (200, b"<h1>page</h1>".as_slice())
    );
    assert_eq!(under.header("cache-control"), Some("no-cache"));
    assert_eq!(ask(&server, "/other/.env", &[]).status, 404);
}
