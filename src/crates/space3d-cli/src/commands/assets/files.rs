//! Assets are immutable originals. Keep small, committable receipts outside web bundles.
use super::catalog::{Item, Source};
use super::inspect;
use crate::Ctx;
use crate::commands::build::sha256_hex;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

const RECEIPTS: &str = "space3d-assets";
const MAX_DOWNLOAD: u64 = 32 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub(super) struct Receipt {
    pub id: String,
    pub author: String,
    pub license: String,
    pub evidence: String,
    pub url: String,
    pub file: String,
    pub bytes: u64,
    pub sha256: Option<String>,
}

impl Receipt {
    pub fn new(item: Item, source: Source) -> Self {
        let model = item.path.split('/').nth(1).unwrap_or_default();
        let evidence = source.evidence.replace("{model}", model);
        Self {
            id: item.id.to_owned(),
            author: item.author.to_owned(),
            license: "CC0-1.0".to_owned(),
            evidence: format!("https://github.com/{}/blob/{}/{evidence}", source.repo, source.revision),
            url: format!(
                "https://raw.githubusercontent.com/{}/{}/{}",
                source.repo, source.revision, item.path
            ),
            file: item.file(),
            bytes: item.bytes,
            sha256: None,
        }
    }

    pub fn check(&self, root: &Path) -> Result<()> {
        // Never follow a filename supplied by an untrusted project receipt.
        let ext = self.file.rsplit_once('.').context("missing file extension")?.1;
        let folder = match ext {
            "glb" => "models",
            "wav" | "flac" | "ogg" => "sounds",
            _ => anyhow::bail!("unexpected asset type"),
        };
        ensure!(
            self.id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
                && self.file == format!("assets/{folder}/{}.{ext}", self.id),
            "invalid receipt path"
        );
        ensure!(self.bytes <= MAX_DOWNLOAD, "invalid asset size");
        let path = root.join(&self.file);
        safe_dir(root, &format!("assets/{folder}"), false)?;
        let data = read(&path, self.bytes)?;
        ensure!(self.sha256.as_ref() == Some(&sha256_hex(&data)), "SHA-256 mismatch");
        Ok(())
    }
}

pub(super) fn read(path: &Path, max: u64) -> Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path).with_context(|| format!("reading {}", path.display()))?;
    ensure!(
        meta.is_file() && meta.len() <= max,
        "expected a regular file of at most {max} bytes"
    );
    let mut data = Vec::new();
    fs::File::open(path)?.take(max + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= max, "file too large");
    Ok(data)
}

// Only called with internal directory names, never project or network metadata.
fn safe_dir(root: &Path, dir: &str, create: bool) -> Result<()> {
    let mut path = root.to_path_buf();
    for name in dir.split('/') {
        path.push(name);
        if create && !path.try_exists()? {
            fs::create_dir(&path)?;
        }
        let meta = fs::symlink_metadata(&path)?;
        ensure!(
            meta.is_dir() && !meta.is_symlink(),
            "expected directory, not link at {}",
            path.display()
        );
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(
                meta.file_attributes() & 0x400 == 0,
                "unexpected reparse point at {}",
                path.display()
            );
        }
    }
    Ok(())
}

pub(super) fn receipts(root: &Path) -> Result<Vec<Receipt>> {
    let dir = root.join(RECEIPTS);
    if !dir.try_exists()? {
        return Ok(Vec::new());
    }
    safe_dir(root, RECEIPTS, false)?;
    let mut result = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            let receipt: Receipt = serde_json::from_slice(&read(&path, 16384)?)
                .with_context(|| format!("invalid receipt {}", path.display()))?;
            ensure!(
                path.file_stem().and_then(|v| v.to_str()) == Some(&receipt.id),
                "receipt id mismatch"
            );
            result.push(receipt);
        }
    }
    result.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(result)
}

async fn download(url: &str, expected: u64) -> Result<Vec<u8>> {
    let client = space3d_net::http_client_builder()
        .https_only(true)
        .timeout(Duration::from_secs(60))
        .build()?;
    let mut response = client.get(url).send().await?.error_for_status()?;
    ensure!(response.url().as_str() == url, "unexpected download redirect");
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            (data.len() + chunk.len()) as u64 <= expected,
            "download exceeded catalog size"
        );
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

fn publish(path: &Path, data: &[u8]) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("missing parent")?)?;
    temp.write_all(data)?;
    temp.persist_noclobber(path)
        .with_context(|| format!("saving {}", path.display()))?;
    Ok(())
}

pub(super) fn fetch(ctx: &Ctx, item: Item, receipt: &mut Receipt) -> Result<&'static str> {
    install(ctx, item, receipt, |url, size| {
        space3d_tasks::runtime().block_on(download(url, size))
    })
}

fn install(
    ctx: &Ctx,
    item: Item,
    receipt: &mut Receipt,
    get: impl FnOnce(&str, u64) -> Result<Vec<u8>>,
) -> Result<&'static str> {
    ensure!(item.bytes <= MAX_DOWNLOAD, "asset exceeds download limit");
    if ctx.exec.dry_run {
        return Ok("planned");
    }
    let root = &ctx.cwd;
    let folder = if item.kind == "model" {
        "assets/models"
    } else {
        "assets/sounds"
    };
    safe_dir(root, folder, true)?;
    safe_dir(root, RECEIPTS, true)?;
    let file = root.join(&receipt.file);
    let lock = root.join(RECEIPTS).join(format!("{}.json", item.id));
    let pinned = lock.try_exists()?;
    if pinned {
        let old: Receipt = serde_json::from_slice(&read(&lock, 16384)?)?;
        receipt.sha256.clone_from(&old.sha256);
        ensure!(
            receipt.sha256.is_some() && old == *receipt,
            "existing receipt differs from catalog"
        );
    }
    if file.try_exists()? {
        ensure!(pinned, "refusing to overwrite {}", file.display());
        receipt.check(root)?;
        return Ok("verified");
    }
    let data = get(&receipt.url, item.bytes).with_context(|| format!("downloading {}", receipt.url))?;
    ensure!(data.len() as u64 == item.bytes, "download length differs from catalog");
    inspect::check(item.format, &data)?;
    let hash = sha256_hex(&data);
    if pinned {
        ensure!(
            receipt.sha256.as_ref() == Some(&hash),
            "download differs from pinned SHA-256"
        );
    } else {
        receipt.sha256 = Some(hash);
        // Persist the receipt first. If interrupted, a retry restores the exact file.
        publish(&lock, &serde_json::to_vec_pretty(receipt)?)?;
    }
    publish(&file, &data)?;
    Ok("saved")
}

#[cfg(test)]
mod tests {
    use super::super::catalog::Catalog;
    use super::*;
    use crate::process::Exec;

    fn fixture() -> (tempfile::TempDir, Ctx, Item, Receipt, Vec<u8>) {
        let temp = tempfile::tempdir().unwrap();
        let ctx = Ctx {
            cwd: temp.path().into(),
            exec: Exec {
                dry_run: false,
                verbose: false,
            },
        };
        let catalog = Catalog::load().unwrap();
        let item = catalog.lookup("ui-back-001").unwrap();
        let receipt = Receipt::new(item, catalog.source(item.source).unwrap());
        let mut bytes = vec![0; item.bytes as usize];
        bytes[..4].copy_from_slice(b"OggS");
        bytes[28..35].copy_from_slice(b"\x01vorbis");
        (temp, ctx, item, receipt, bytes)
    }

    #[test]
    fn install_pin_restore_audit_and_preserve_local_changes() {
        let (_temp, ctx, item, mut r, data) = fixture();
        assert_eq!(install(&ctx, item, &mut r, |_, _| Ok(data.clone())).unwrap(), "saved");
        assert_eq!(receipts(&ctx.cwd).unwrap(), std::slice::from_ref(&r));
        assert_eq!(install(&ctx, item, &mut r, |_, _| panic!()).unwrap(), "verified");
        let file = ctx.cwd.join(&r.file);
        fs::remove_file(&file).unwrap();
        let mut changed = data.clone();
        changed[42] = 1;
        assert!(install(&ctx, item, &mut r, |_, _| Ok(changed.clone())).is_err());
        assert!(!file.exists());
        install(&ctx, item, &mut r, |_, _| Ok(data)).unwrap();
        fs::write(&file, &changed).unwrap();
        assert!(r.check(&ctx.cwd).is_err());
        assert!(install(&ctx, item, &mut r, |_, _| panic!()).is_err());
        assert_eq!(fs::read(file).unwrap(), changed);
    }

    #[test]
    fn bad_responses_and_conflicts_never_write_files() {
        let (_temp, ctx, item, mut r, data) = fixture();
        for response in [vec![0; data.len()], data[..100].to_vec()] {
            assert!(install(&ctx, item, &mut r, |_, _| Ok(response)).is_err());
            assert!(receipts(&ctx.cwd).unwrap().is_empty());
            assert!(!ctx.cwd.join(&r.file).exists());
        }
        let file = ctx.cwd.join(&r.file);
        fs::write(&file, "mine").unwrap();
        assert!(install(&ctx, item, &mut r, |_, _| panic!()).is_err());
        assert_eq!(fs::read_to_string(file).unwrap(), "mine");
        r.file = "../secret".into();
        assert!(r.check(&ctx.cwd).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_linked_asset_directory() {
        let (_temp, ctx, item, mut r, _) = fixture();
        std::os::unix::fs::symlink(&ctx.cwd, ctx.cwd.join("assets")).unwrap();
        assert!(install(&ctx, item, &mut r, |_, _| panic!()).is_err());
        assert!(!ctx.cwd.join("sounds").exists());
    }
}
