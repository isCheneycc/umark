use gpui::{App, Menu, MenuItem, OsAction};
use umark_ui::shell::{MenuRedo, MenuUndo};

pub fn run() {
    gpui_platform::application().run(|cx: &mut App| {
        gpui_component::init(cx);
        umark_ui::init(cx);

        cx.set_menus([
            Menu::new("Umark"),
            Menu::new("Edit").items([
                MenuItem::os_action("Undo", MenuUndo, OsAction::Undo),
                MenuItem::os_action("Redo", MenuRedo, OsAction::Redo),
            ]),
        ]);

        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        cx.activate(true);

        let open_window = crate::window::open(cx);
        cx.spawn(async move |cx| {
            if let Err(error) = open_window.await {
                eprintln!("failed to open the Umark window: {error:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}
