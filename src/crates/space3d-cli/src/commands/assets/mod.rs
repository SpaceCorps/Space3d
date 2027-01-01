//! Open models and effects, including offline discovery and project audits.
mod catalog;
mod files;
mod inspect;

use crate::Ctx;
use crate::args::{AssetArgs, AssetCommand};
use anyhow::{Context, Result, ensure};
use catalog::Catalog;
use files::Receipt;
use serde_json::json;

pub(crate) fn run(ctx: &Ctx, args: &AssetArgs) -> Result<i32> {
    let json = args.json;
    let catalog = Catalog::load()?;
    match &args.command {
        AssetCommand::Sources => {
            if json {
                println!("{}", json!({"license":"CC0-1.0","sources":catalog.sources}));
            } else {
                println!("CC0-1.0 selections • offline index • no account needed");
                for s in catalog.sources {
                    println!(
                        "{:9} {} {:5}  https://github.com/{}/tree/{}",
                        s.key, s.kind, s.count, s.repo, s.revision
                    );
                }
            }
        }
        AssetCommand::Search {
            query,
            kind,
            source,
            format,
            max_bytes,
            offset,
            limit,
        } => {
            if let Some(key) = source {
                catalog.source(key)?;
            }
            let terms = query.as_deref().unwrap_or_default().to_lowercase();
            let matches: Vec<_> = catalog
                .items
                .iter()
                .filter(|a| {
                    if kind.as_ref().is_some_and(|k| k != a.kind)
                        || source.as_ref().is_some_and(|s| s != a.source)
                        || format.as_ref().is_some_and(|f| f != a.format)
                        || max_bytes.is_some_and(|n| a.bytes > n)
                    {
                        return false;
                    }
                    let text = format!("{} {} {}", a.id, a.author, a.path).to_lowercase();
                    terms.split_whitespace().all(|word| text.contains(word))
                })
                .collect();
            let total = matches.len();
            let page: Vec<_> = matches.into_iter().skip(*offset).take(*limit as usize).collect();
            if json {
                println!(
                    "{}",
                    json!({"total":total,"offset":offset,"license":"CC0-1.0","items":page})
                );
            } else {
                println!("{total} matches (CC0-1.0), showing {} from offset {offset}", page.len());
                for a in &page {
                    println!("{:44} {:4} {:9} B  {}", a.id, a.format, a.bytes, a.author);
                }
                let next = offset.saturating_add(page.len());
                if next < total {
                    println!("More results with --offset {next}");
                }
            }
        }
        AssetCommand::Show { id } | AssetCommand::Fetch { id } => {
            let item = catalog.lookup(id)?;
            let mut receipt = Receipt::new(item, catalog.source(item.source)?);
            let status = if matches!(args.command, AssetCommand::Fetch { .. }) {
                files::fetch(ctx, item, &mut receipt)?
            } else {
                "available"
            };
            if json {
                println!("{}", json!({"status":status,"asset":receipt}));
            } else {
                println!(
                    "{status}  {} ({} bytes)\n{} • {} • {}\n{}\n{}",
                    receipt.file,
                    receipt.bytes,
                    item.author,
                    receipt.license,
                    receipt.evidence,
                    receipt.url,
                    receipt.sha256.as_deref().unwrap_or_default()
                );
            }
        }
        AssetCommand::Credits => {
            let list = files::receipts(&ctx.cwd)?;
            if json {
                println!("{}", serde_json::to_string(&list)?);
            } else {
                for r in list {
                    println!("{} — {} ({})\n  {}\n  {}", r.id, r.author, r.license, r.url, r.evidence);
                }
            }
        }
        AssetCommand::Verify => {
            let list = files::receipts(&ctx.cwd)?;
            let mut failures = Vec::new();
            for r in &list {
                if let Err(e) = r.check(&ctx.cwd) {
                    if !json {
                        eprintln!("{}: {e:#}", r.id);
                    }
                    failures.push(json!({"id":r.id,"error":format!("{e:#}")}));
                }
            }
            if json {
                println!("{}", json!({"checked":list.len(),"failures":failures}));
            } else {
                println!("{} receipts checked, {} failed", list.len(), failures.len());
            }
            return Ok(i32::from(!failures.is_empty()));
        }
        AssetCommand::Inspect {
            file,
            max_bytes,
            max_triangles,
        } => {
            let format = file
                .extension()
                .and_then(|f| f.to_str())
                .context("file has no extension")?
                .to_ascii_lowercase();
            ensure!(
                format == "glb" || max_triangles.is_none(),
                "--max-triangles requires a GLB"
            );
            let data = files::read(&ctx.cwd.join(file), 512 * 1024 * 1024)?;
            let model = inspect::check(&format, &data)?;
            let bytes = data.len() as u64;
            let mut exceeded = Vec::new();
            if max_bytes.is_some_and(|b| bytes > b) {
                exceeded.push("bytes");
            }
            if let Some(stats) = &model
                && max_triangles.is_some_and(|n| stats.triangles > n)
            {
                exceeded.push("triangles");
            }
            if json {
                println!(
                    "{}",
                    json!({"file":file,"bytes":bytes,"format":format,"model":model,"exceeded":exceeded})
                );
            } else {
                println!("{}  {bytes} bytes ({format})", file.display());
                if let Some(stats) = model {
                    println!("{}", serde_json::to_string_pretty(&stats)?);
                }
                if !exceeded.is_empty() {
                    eprintln!("Exceeded budget for {}", exceeded.join(", "));
                }
            }
            return Ok(i32::from(!exceeded.is_empty()));
        }
        AssetCommand::Guide { blender_script } => {
            let guide = if *blender_script {
                include_str!("measure.py")
            } else {
                include_str!("guide.md")
            };
            if json {
                println!("{}", json!({"guide":guide}));
            } else {
                print!("{guide}");
            }
        }
    }
    Ok(0)
}
