//! A player's name as a server takes it.

/// The most characters of a name (the server's limit).
const MOST: usize = 32;

/// A name without control characters and without spaces at its ends, at most 32 characters. Empty when nothing is
/// left.
pub fn clean_name(name: &str) -> String {
    let printable: String = name.chars().filter(|c| !c.is_control()).collect();
    let cut: String = printable.trim().chars().take(MOST).collect();
    cut.trim_end().to_owned()
}
