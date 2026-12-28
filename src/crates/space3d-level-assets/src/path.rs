//! What a component's path means.

use space3d_assets::AssetPath;

/// The file in the assets folder that `path` names, with or without `assets/` in front. An error
/// for everything that could be somewhere else.
pub(crate) fn in_assets(path: &str) -> Result<String, &'static str> {
    let climbs = path.split(['/', '\\']).any(|part| part == "..");
    if climbs || path.starts_with(['/', '\\']) || path.contains(':') {
        return Err("a level can only use files in the assets folder");
    }
    let path = AssetPath::new(path);
    let path = path.path();
    Ok(path.strip_prefix("assets/").unwrap_or(path).to_owned())
}

/// Whether a file that a model names itself (a buffer, a picture) is in the assets folder.
pub(crate) fn is_inside(path: &AssetPath) -> bool {
    // (A `:` would be a drive on Windows, which takes the place of the folder.)
    !path.escapes_root() && !path.path().contains(':') && !path.path().is_empty()
}
