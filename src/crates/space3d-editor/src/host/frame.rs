//! The page of a framed editor: its canvas fills the frame. (The platform passes the keys on to it.)

/// Make the page's canvas fill the frame and follow its size.
pub(crate) fn fill_frame() {
    const CSS: &str = "html,body{margin:0;padding:0;width:100%;height:100%;overflow:hidden}\
        canvas{position:fixed!important;left:0!important;top:0!important;width:100%!important;\
        height:100%!important;touch-action:none!important;outline:none!important}";
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Ok(style) = document.create_element("style") else {
        return;
    };
    style.set_text_content(Some(CSS));
    if let Some(root) = document.document_element() {
        let _ = root.append_child(&style);
    }
}
