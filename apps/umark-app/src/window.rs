use std::cell::RefCell;
use std::rc::Rc;

use anyhow::{Result, anyhow};
use gpui::{
    App, AppContext as _, Entity, Task, WindowBounds, WindowHandle, WindowKind, WindowOptions, px,
    size,
};
use gpui_component::Root;
use umark_ui::{shell::UmarkRoot, title_bar::umark_title_bar_window_options};

/// The native window handle and the formal Umark shell hosted inside it.
pub struct OpenedUmarkWindow {
    pub window: WindowHandle<Root>,
    pub root: Entity<UmarkRoot>,
}

pub fn open(cx: &mut App) -> Task<Result<OpenedUmarkWindow>> {
    let window_options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(size(px(1120.), px(760.)), cx)),
        window_min_size: Some(size(px(840.), px(560.))),
        kind: WindowKind::Normal,
        ..umark_title_bar_window_options()
    };

    let root_slot = Rc::new(RefCell::new(None));
    cx.spawn(async move |cx| {
        let callback_slot = Rc::clone(&root_slot);
        let window = cx.open_window(window_options, |window, cx| {
            window.activate_window();
            window.set_window_title("Umark");

            let view = cx.new(|cx| UmarkRoot::new(window, cx));
            if let Ok(mut slot) = callback_slot.try_borrow_mut() {
                *slot = Some(view.clone());
            } else {
                eprintln!("failed to retain the Umark shell while constructing its window");
            }
            let weak_view = view.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                match weak_view.update(cx, |root, cx| root.window_should_close(window, cx)) {
                    Ok(should_close) => should_close,
                    Err(error) => {
                        eprintln!(
                            "Umark termination: window close failed closed because the shell was unavailable: {error}"
                        );
                        false
                    }
                }
            });
            cx.new(|cx| Root::new(view, window, cx))
        })?;

        let root = root_slot
            .try_borrow_mut()
            .map_err(|error| anyhow!("failed to access the Umark shell slot: {error}"))?
            .take()
            .ok_or_else(|| anyhow!("the Umark window opened without retaining its shell entity"))?;

        Ok(OpenedUmarkWindow { window, root })
    })
}
