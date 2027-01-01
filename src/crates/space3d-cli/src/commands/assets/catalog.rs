//! The only URL and destination inputs for fetch come from this embedded index.
use anyhow::{Context, Result, ensure};
use serde::Serialize;

#[derive(Clone, Copy, Serialize)]
pub(super) struct Source {
    pub key: &'static str,
    pub repo: &'static str,
    pub revision: &'static str,
    pub evidence: &'static str,
    pub kind: &'static str,
    pub count: usize,
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct Item {
    pub id: &'static str,
    pub author: &'static str,
    pub bytes: u64,
    pub format: &'static str,
    pub path: &'static str,
    pub source: &'static str,
    pub kind: &'static str,
}

impl Item {
    pub fn file(self) -> String {
        let dir = if self.kind == "model" { "models" } else { "sounds" };
        format!("assets/{dir}/{}.{}", self.id, self.format)
    }
}

pub(super) struct Catalog {
    pub sources: Vec<Source>,
    pub items: Vec<Item>,
}

impl Catalog {
    pub fn load() -> Result<Self> {
        let mut sources = Vec::new();
        let mut items = Vec::new();
        for row in include_str!("catalog.tsv").lines() {
            let mut fields = row.split('\t');
            let mut next = || fields.next().context("incomplete catalog row");
            let (key, name, value, path) = (next()?, next()?, next()?, next()?);
            if let Some(key) = key.strip_prefix('@') {
                sources.push(Source {
                    key,
                    repo: name,
                    revision: value,
                    evidence: path,
                    kind: "",
                    count: 0,
                });
            } else {
                let source = sources.last_mut().context("missing catalog source")?;
                let format = path.rsplit_once('.').context("missing file extension")?.1;
                let kind = if format == "glb" { "model" } else { "sound" };
                ensure!(source.count == 0 || source.kind == kind, "mixed source");
                source.kind = kind;
                source.count += 1;
                items.push(Item {
                    id: key,
                    author: name,
                    bytes: value.parse()?,
                    format,
                    path,
                    source: source.key,
                    kind,
                });
            }
        }
        Ok(Self { sources, items })
    }

    pub fn source(&self, key: &str) -> Result<Source> {
        self.sources
            .iter()
            .find(|s| s.key == key)
            .copied()
            .with_context(|| format!("unknown source {key:?}, see 'space3d assets sources'"))
    }

    pub fn lookup(&self, id: &str) -> Result<Item> {
        self.items
            .iter()
            .find(|a| a.id == id)
            .copied()
            .with_context(|| format!("unknown asset {id:?}, try 'space3d assets search'"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_is_unambiguous_and_downloads_are_bounded() {
        let catalog = Catalog::load().unwrap();
        // This GLB points at a missing Textures/colormap.png.
        assert!(catalog.lookup("kits-k-mini-forest-tree-high").is_err());
        assert!(catalog.lookup("kits-q-downtown-brick-90angle-l").is_ok());
        let mut ids = HashSet::new();
        for source in &catalog.sources {
            assert!(source.count > 0);
            assert_eq!(source.revision.len(), 40);
            assert!(source.revision.bytes().all(|c| c.is_ascii_hexdigit()));
        }
        for item in &catalog.items {
            assert!(ids.insert(item.id));
            assert!(item.id.starts_with(item.source));
            assert!(
                item.id
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            );
            assert!(!item.path.contains(".."));
            assert!(matches!(item.format, "glb" | "ogg" | "wav" | "flac"));
            assert!((256..=32 * 1024 * 1024).contains(&item.bytes));
        }
    }
}
