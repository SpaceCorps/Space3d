//! The layout that all halves share.

use space3d_dotnet_wire::{self as wire, BLOCKS, OPS};

#[test]
fn the_made_files_are_what_the_layout_says() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (path, text) in space3d_dotnet_gen::files() {
        let file = std::fs::read_to_string(root.join(path)).expect(path);
        assert!(
            file.replace("\r\n", "\n") == text,
            "{path}: run `cargo run -p space3d-dotnet-gen`"
        );
    }
}

#[test]
fn blocks_have_no_holes_and_parts_do_not_overlap() {
    for block in BLOCKS {
        assert!(block.size.is_multiple_of(4), "{}", block.name);
        assert_eq!(block.fields[0].offset, 0);
        assert!(
            block.fields.windows(2).all(|two| two[0].offset < two[1].offset),
            "{}",
            block.name
        );
    }
    let row = size_of::<wire::Row>() as u32;
    let parts = [
        (0, size_of::<wire::Header>() as u32),
        (wire::ACTIONS_AT, wire::MAX_ACTIONS * size_of::<wire::Action>() as u32),
        (wire::EVENTS_AT, wire::MAX_EVENTS * size_of::<wire::Event>() as u32),
        (wire::ROWS_AT, wire::MAX_ROWS * row),
        (wire::OUT_AT, size_of::<wire::Out>() as u32),
        (wire::COMMANDS_AT, wire::COMMAND_BYTES),
        (wire::CALL_AT, wire::CALL_BYTES),
    ];
    assert!(parts.windows(2).all(|two| two[0].0 + two[0].1 <= two[1].0));
    assert_eq!(parts[6].0 + parts[6].1, wire::REGION_BYTES);
}

#[test]
fn every_operation_has_a_number_of_its_own() {
    let mut numbers: Vec<u32> = OPS.iter().map(|op| op.number).collect();
    numbers.sort_unstable();
    numbers.dedup();
    assert_eq!(numbers.len(), OPS.len());
}
