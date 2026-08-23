use gpui::{App, Menu, MenuItem, OsAction};
use umark_ui::{
    actions::{
        OpenAbout, OpenSettings, QuitUmark, ShowWelcome, ToggleFileSidebar, ToggleOutlineSidebar,
    },
    shell::{MenuCopy, MenuCut, MenuFind, MenuPaste, MenuRedo, MenuSelectAll, MenuUndo},
};

#[cfg(debug_assertions)]
use umark_ui::actions::{ShowImeSpike, ShowLowLevelInputSpike, ShowSourceEditorDevelopment};

pub fn run() {
    gpui_platform::application().run(|cx: &mut App| {
        gpui_component::init(cx);
        umark_ui::init(cx);

        cx.on_action(|_: &QuitUmark, cx| cx.quit());

        let menus = vec![
            Menu::new("Umark").items([
                MenuItem::action("About Umark", OpenAbout),
                MenuItem::separator(),
                MenuItem::action("Settings…", OpenSettings),
                MenuItem::separator(),
                MenuItem::action("Quit Umark", QuitUmark),
            ]),
            Menu::new("Edit").items([
                MenuItem::os_action("Undo", MenuUndo, OsAction::Undo),
                MenuItem::os_action("Redo", MenuRedo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Cut", MenuCut, OsAction::Cut),
                MenuItem::os_action("Copy", MenuCopy, OsAction::Copy),
                MenuItem::os_action("Paste", MenuPaste, OsAction::Paste),
                MenuItem::os_action("Select All", MenuSelectAll, OsAction::SelectAll),
                MenuItem::separator(),
                MenuItem::action("Find", MenuFind),
            ]),
            Menu::new("View").items([
                MenuItem::action("Toggle File Sidebar", ToggleFileSidebar),
                MenuItem::action("Toggle Outline", ToggleOutlineSidebar),
                MenuItem::separator(),
                MenuItem::action("Show Welcome", ShowWelcome),
            ]),
        ];

        #[cfg(debug_assertions)]
        let menus = {
            let mut menus = menus;
            menus.push(Menu::new("Developer").items([
                MenuItem::action("Source Editor Demo", ShowSourceEditorDevelopment),
                MenuItem::action("IME Spike", ShowImeSpike),
                MenuItem::action("Low-Level Input Spike", ShowLowLevelInputSpike),
            ]));
            menus
        };

        cx.set_menus(menus);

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
