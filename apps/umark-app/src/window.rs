use anyhow::Result;
use gpui::{
    App, AppContext as _, Task, WindowBounds, WindowHandle, WindowKind, WindowOptions, px, size,
};
use gpui_component::{Root, TitleBar};
use umark_ui::shell::UmarkRoot;

pub fn open(cx: &mut App) -> Task<Result<WindowHandle<Root>>> {
    let window_options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(size(px(1120.), px(760.)), cx)),
        window_min_size: Some(size(px(840.), px(560.))),
        kind: WindowKind::Normal,
        ..TitleBar::window_options()
    };

    cx.spawn(async move |cx| {
        let window = cx.open_window(window_options, |window, cx| {
            window.activate_window();
            window.set_window_title("Umark");

            let view = cx.new(|cx| UmarkRoot::new(window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        })?;

        Ok(window)
    })
}
