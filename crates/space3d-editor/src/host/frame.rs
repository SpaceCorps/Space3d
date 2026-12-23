//! The page of a framed editor: its canvas fills the frame, and keys go to it.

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
    pass_focus_to_the_canvas();
}

/// Keys go to the canvas: hand it the focus when the page around focuses the frame.
fn pass_focus_to_the_canvas() {
    use wasm_bindgen::{JsCast, closure::Closure};
    let Some(window) = web_sys::window() else {
        return;
    };
    let focus = Closure::<dyn FnMut()>::new(|| {
        let canvas = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.query_selector("canvas").ok().flatten())
            .and_then(|canvas| canvas.dyn_into::<web_sys::HtmlElement>().ok());
        if let Some(canvas) = canvas {
            let _ = canvas.focus();
        }
    });
    let _ = window.add_event_listener_with_callback("focus", focus.as_ref().unchecked_ref());
    focus.forget();
}
