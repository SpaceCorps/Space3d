//! The three files made from `space3d-dotnet-wire`.

use space3d_dotnet_wire::{BLOCKS, COUNTS, Kind, NUMBERS, OPS, layout_hash};
use std::fmt::Write;

const NOTE: &str = "Made by space3d-dotnet-gen from src/crates/space3d-dotnet-wire. Do not edit.";

/// Path from the root of the repository, and the text, of each made file.
pub fn files() -> [(&'static str, String); 3] {
    [
        ("dotnet/src/Space3d/Wire.g.cs", csharp()),
        ("dotnet/web/wire.g.js", javascript()),
        ("dotnet/docs/wire.md", document()),
    ]
}

/// `rows_used` to `RowsUsed`, `ROWS_AT` to `RowsAt`.
fn pascal(name: &str) -> String {
    name.split('_')
        .map(|part| part[..1].to_uppercase() + &part[1..].to_lowercase())
        .collect()
}

fn csharp() -> String {
    let mut out = format!(
        "// {NOTE}\nusing System.Numerics;\nusing System.Runtime.InteropServices;\n\nnamespace Space3d;\n\n\
         internal static class Wire\n{{\n    public const ulong Hash = 0x{:016x};\n",
        layout_hash()
    );
    for (name, value) in NUMBERS {
        writeln!(out, "    public const int {} = {value};", pascal(name)).unwrap();
    }
    out += "}\n\ninternal static class Op\n{\n";
    for op in OPS {
        writeln!(
            out,
            "    /// <summary>{}</summary>\n    public const uint {} = {};",
            op.args.replace("->", "gives"),
            pascal(op.name),
            op.number
        )
        .unwrap();
    }
    out += "}\n";
    for block in BLOCKS {
        // Games may use rows directly.
        let access = if block.name == "Row" { "public" } else { "internal" };
        writeln!(
            out,
            "\n[StructLayout(LayoutKind.Explicit, Size = {})]\n{access} struct {}\n{{",
            block.size, block.name
        )
        .unwrap();
        for field in block.fields {
            let ty = match field.kind {
                Kind::U32 => "uint",
                Kind::F32 => "float",
                Kind::Vec3 => "Vector3",
                Kind::Quat => "Quaternion",
            };
            writeln!(
                out,
                "    [FieldOffset({})] public {ty} {};",
                field.offset,
                pascal(field.name)
            )
            .unwrap();
        }
        out += "}\n";
    }
    let counts: Vec<String> = COUNTS.iter().map(|name| format!("double {}", pascal(name))).collect();
    write!(
        out,
        "\n/// <summary>What the engine counted. Times are in milliseconds.</summary>\n\
         public readonly record struct Counts(\n    {});\n",
        counts.join(",\n    ")
    )
    .unwrap();
    out += "\n/// <summary>Where a text or a button stands on the screen.</summary>\npublic enum Corner\n{\n";
    for (name, value) in NUMBERS {
        if let Some(corner) = name.strip_prefix("CORNER_") {
            writeln!(out, "    {} = {value},", pascal(corner)).unwrap();
        }
    }
    out += "}\n";
    out
}

fn javascript() -> String {
    let mut out = format!(
        "// {NOTE}\nexport const HASH = \"{:016x}\";\nexport const FLUSH = {};\n",
        layout_hash(),
        space3d_dotnet_wire::FLUSH
    );
    for (name, value) in NUMBERS
        .iter()
        .filter(|(name, _)| name.ends_with("_AT") || name.ends_with("_BYTES"))
    {
        writeln!(out, "export const {name} = {value};").unwrap();
    }
    writeln!(out, "export const COUNTS = {COUNTS:?};").unwrap();
    for block in BLOCKS
        .iter()
        .filter(|block| ["Header", "Out", "Row"].contains(&block.name))
    {
        let name = block.name.to_uppercase();
        writeln!(out, "export const {name}_SIZE = {};", block.size).unwrap();
        for field in block.fields {
            writeln!(
                out,
                "export const {name}_{} = {};",
                field.name.to_uppercase(),
                field.offset
            )
            .unwrap();
        }
    }
    out
}

fn document() -> String {
    let mut out = format!(
        "# The shared memory\n\n{NOTE}\n\nLayout hash: `{:016x}`\n\n## Numbers\n\n| Name | Value |\n| --- | --- |\n",
        layout_hash()
    );
    for (name, value) in NUMBERS {
        writeln!(out, "| {name} | {value} |").unwrap();
    }
    out += "\n## Operations\n\nBelow 64: commands. From 64 on: direct calls.\n\n| Name | Number | Arguments |\n| --- | --- | --- |\n";
    for op in OPS {
        writeln!(out, "| {} | {} | {} |", op.name, op.number, op.args).unwrap();
    }
    for block in BLOCKS {
        writeln!(
            out,
            "\n## {} ({} bytes)\n\n| Offset | Field | Type |\n| --- | --- | --- |",
            block.name, block.size
        )
        .unwrap();
        for field in block.fields {
            writeln!(out, "| {} | {} | {:?} |", field.offset, field.name, field.kind).unwrap();
        }
    }
    out
}
