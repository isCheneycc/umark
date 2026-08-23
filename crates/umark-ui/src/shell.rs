//! Formal Umark application shell.
//!
//! The shell owns renderer state, one development document entity, responsive
//! chrome, and native action routing. It deliberately owns no workspace,
//! filesystem lifecycle, fake document sessions, or persistent settings.

use std::rc::Rc;

use gpui::{
    AppContext as _, ClickEvent, Context, DragMoveEvent, Entity, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Render, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, WindowAppearance, deferred, div, px,
};
use gpui_component::{WindowExt as _, h_flex, v_flex};
use umark_document::DocumentBuffer;

use crate::{
    actions::{
        CloseSettings, CycleTheme, OpenAbout, OpenSettings, SHELL_KEY_CONTEXT,
        ShowSourceEditorDevelopment, ShowWelcome, ToggleFileSidebar, ToggleOutlineSidebar,
    },
    document_surface::{SOURCE_EDITOR_DEMO_TEXT, render_welcome_surface},
    file_sidebar::render_file_sidebar,
    outline_sidebar::render_outline_sidebar,
    settings::{ThemeSelectionHandler, render_settings_content},
    shell_layout::ShellLayout,
    shell_state::{AppShellState, ShellSurface, SystemAppearance, ThemePreference},
    source_editor_demo::SourceEditorDemo,
    tab_bar::render_surface_tab,
    theme_adapter::{ShellPalette, ShellTypography, sync_component_theme},
    title_bar::render_title_bar,
};

#[cfg(debug_assertions)]
use crate::{
    actions::{ShowImeSpike, ShowLowLevelInputSpike},
    ime_spike_page::ImeSpikePage,
    spike_page::SpikePage,
};

pub use umark_source_editor::actions::{
    SourceEditorCopy as MenuCopy, SourceEditorCut as MenuCut, SourceEditorFindOpen as MenuFind,
    SourceEditorPaste as MenuPaste, SourceEditorRedo as MenuRedo,
    SourceEditorSelectAll as MenuSelectAll, SourceEditorUndo as MenuUndo,
};

/// Whether development-only shell actions are present in this build.
pub const DEVELOPER_ACTIONS_ENABLED: bool = cfg!(debug_assertions);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SidebarSide {
    Left,
    Right,
}

#[derive(Clone)]
struct SidebarResizeDrag {
    side: SidebarSide,
}

impl Render for SidebarResizeDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

#[cfg(debug_assertions)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DeveloperSurface {
    ImeSpike,
    LowLevelInputSpike,
}

/// Root view for the formal Umark window.
pub struct UmarkRoot {
    state: AppShellState,
    shell_focus: gpui::FocusHandle,
    demo_document: Entity<DocumentBuffer>,
    source_editor_demo: Entity<SourceEditorDemo>,
    last_shell_error: Option<String>,
    #[cfg(debug_assertions)]
    developer_surface: Option<DeveloperSurface>,
    #[cfg(debug_assertions)]
    ime_spike: Option<Entity<ImeSpikePage>>,
    #[cfg(debug_assertions)]
    low_level_input_spike: Option<Entity<SpikePage>>,
    _subscriptions: Vec<Subscription>,
}

impl UmarkRoot {
    /// Creates an honest Welcome shell and exactly one demo document entity.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let system_appearance = map_window_appearance(window.appearance());
        let state = AppShellState::new(system_appearance);
        sync_component_theme(&state.resolved_theme, cx);

        let demo_document = cx.new(|_| DocumentBuffer::from_text(SOURCE_EDITOR_DEMO_TEXT));
        let source_editor_demo = cx.new(|cx| {
            SourceEditorDemo::new(
                demo_document.clone(),
                state.resolved_theme.clone(),
                window,
                cx,
            )
        });
        let shell_focus = cx.focus_handle();
        shell_focus.focus(window, cx);
        let appearance_subscription =
            cx.observe_window_appearance(window, Self::window_appearance_changed);

        Self {
            state,
            shell_focus,
            demo_document,
            source_editor_demo,
            last_shell_error: None,
            #[cfg(debug_assertions)]
            developer_surface: None,
            #[cfg(debug_assertions)]
            ime_spike: None,
            #[cfg(debug_assertions)]
            low_level_input_spike: None,
            _subscriptions: vec![appearance_subscription],
        }
    }

    /// Returns the current renderer-neutral shell state.
    #[must_use]
    pub const fn state(&self) -> &AppShellState {
        &self.state
    }

    /// Returns the single shell-owned demo document.
    #[must_use]
    pub const fn demo_document(&self) -> &Entity<DocumentBuffer> {
        &self.demo_document
    }

    fn toggle_left_sidebar(&mut self, cx: &mut Context<Self>) {
        self.state.toggle_left_sidebar();
        cx.notify();
    }

    fn toggle_right_sidebar(&mut self, cx: &mut Context<Self>) {
        self.state.toggle_right_sidebar();
        cx.notify();
    }

    fn toggle_left_click(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_left_sidebar(cx);
    }

    fn toggle_right_click(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_right_sidebar(cx);
    }

    fn toggle_left_action(
        &mut self,
        _: &ToggleFileSidebar,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_left_sidebar(cx);
    }

    fn toggle_right_action(
        &mut self,
        _: &ToggleOutlineSidebar,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_right_sidebar(cx);
    }

    fn show_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(debug_assertions)]
        {
            self.developer_surface = None;
        }
        self.state.show_surface(ShellSurface::Welcome);
        self.shell_focus.focus(window, cx);
        cx.notify();
    }

    fn show_welcome_action(
        &mut self,
        _: &ShowWelcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_welcome(window, cx);
    }

    fn show_source_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(debug_assertions)]
        {
            self.developer_surface = None;
        }
        self.state
            .show_surface(ShellSurface::SourceEditorDevelopment);
        cx.defer_in(window, |this, window, cx| {
            this.source_editor_demo
                .update(cx, |demo, cx| demo.focus_editor(window, cx));
        });
        cx.notify();
    }

    fn show_source_editor_click(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_source_editor(window, cx);
    }

    fn show_source_editor_action(
        &mut self,
        _: &ShowSourceEditorDevelopment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_source_editor(window, cx);
    }

    fn open_settings_click(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
    }

    fn open_settings_action(
        &mut self,
        _: &OpenSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings(window, cx);
    }

    fn open_about_action(&mut self, _: &OpenAbout, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.settings_open || window.has_active_dialog(cx) {
            return;
        }

        self.state.open_settings();
        let shell = cx.weak_entity();
        let close_shell = shell.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            let content_shell = shell.clone();
            dialog
                .title("Settings")
                .width(px(500.0))
                .max_w(px(560.0))
                .overlay(true)
                .overlay_closable(true)
                .keyboard(true)
                .on_close({
                    let close_shell = close_shell.clone();
                    move |_, _, cx| {
                        if let Some(shell) = close_shell.upgrade() {
                            shell.update(cx, |this, cx| {
                                this.state.close_settings();
                                cx.notify();
                            });
                        }
                    }
                })
                .content(move |content, _, cx| {
                    let settings = content_shell.read_with(cx, |this, _| {
                        (
                            this.state.theme_preference,
                            ShellPalette::from_theme(&this.state.resolved_theme),
                        )
                    });

                    match settings {
                        Ok((preference, palette)) => {
                            let theme_shell = content_shell.clone();
                            let on_select: ThemeSelectionHandler =
                                Rc::new(move |preference, window, cx| {
                                    if let Some(shell) = theme_shell.upgrade() {
                                        shell.update(cx, |this, cx| {
                                            this.set_theme_preference(preference, window, cx);
                                        });
                                    }
                                });
                            content.child(render_settings_content(preference, &palette, on_select))
                        }
                        Err(error) => {
                            let message = format!("Settings state unavailable: {error}");
                            content.child(div().child(message))
                        }
                    }
                })
        });
        cx.notify();
    }

    fn close_settings_action(
        &mut self,
        _: &CloseSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.state.settings_open {
            return;
        }

        if window.has_active_dialog(cx) {
            window.close_dialog(cx);
        }
        self.state.close_settings();
        cx.notify();
    }

    fn set_theme_preference(
        &mut self,
        preference: ThemePreference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.theme_preference == preference {
            return;
        }

        self.state.set_theme_preference(preference);
        cx.set_window_appearance(match preference {
            ThemePreference::System => None,
            ThemePreference::Light => Some(WindowAppearance::Light),
            ThemePreference::CatppuccinMacchiato => Some(WindowAppearance::Dark),
        });
        self.apply_resolved_theme(window, cx);
    }

    fn cycle_theme_action(&mut self, _: &CycleTheme, window: &mut Window, cx: &mut Context<Self>) {
        let next = match self.state.theme_preference {
            ThemePreference::System => ThemePreference::Light,
            ThemePreference::Light => ThemePreference::CatppuccinMacchiato,
            ThemePreference::CatppuccinMacchiato => ThemePreference::System,
        };
        self.set_theme_preference(next, window, cx);
    }

    fn window_appearance_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.state.resolved_theme.clone();
        self.state
            .set_system_appearance(map_window_appearance(window.appearance()));
        if before != self.state.resolved_theme {
            self.apply_resolved_theme(window, cx);
        }
    }

    fn apply_resolved_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let theme = self.state.resolved_theme.clone();
        sync_component_theme(&theme, cx);
        self.source_editor_demo
            .update(cx, |demo, cx| demo.set_theme(theme, cx));
        window.refresh();
        cx.notify();
    }

    fn resize_sidebar_drag(
        &mut self,
        event: &DragMoveEvent<SidebarResizeDrag>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let requested = match event.drag(cx).side {
            SidebarSide::Left => (event.event.position.x - event.bounds.left()).as_f32(),
            SidebarSide::Right => (event.bounds.right() - event.event.position.x).as_f32(),
        };
        let result = match event.drag(cx).side {
            SidebarSide::Left => self.state.left_sidebar.resize(requested),
            SidebarSide::Right => self.state.right_sidebar.resize(requested),
        };

        match result {
            Ok(_) => self.last_shell_error = None,
            Err(error) => {
                let message = format!("Sidebar resize rejected: {error}");
                eprintln!("Umark shell: {message}");
                self.last_shell_error = Some(message);
            }
        }
        cx.notify();
    }

    #[cfg(debug_assertions)]
    fn show_ime_spike_action(
        &mut self,
        _: &ShowImeSpike,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ime_spike.is_none() {
            self.ime_spike = Some(cx.new(|cx| ImeSpikePage::new(window, cx)));
        }
        self.developer_surface = Some(DeveloperSurface::ImeSpike);
        cx.defer_in(window, |this, window, cx| {
            if let Some(spike) = &this.ime_spike {
                spike.update(cx, |spike, cx| spike.focus_editor(window, cx));
            }
        });
        cx.notify();
    }

    #[cfg(debug_assertions)]
    fn show_low_level_input_spike_action(
        &mut self,
        _: &ShowLowLevelInputSpike,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.low_level_input_spike.is_none() {
            self.low_level_input_spike = Some(cx.new(|cx| SpikePage::new(window, cx)));
        }
        self.developer_surface = Some(DeveloperSurface::LowLevelInputSpike);
        cx.notify();
    }

    fn surface_label(&self) -> &'static str {
        #[cfg(debug_assertions)]
        if let Some(surface) = self.developer_surface {
            return match surface {
                DeveloperSurface::ImeSpike => "Dev: IME Spike",
                DeveloperSurface::LowLevelInputSpike => "Dev: Low-Level Input Spike",
            };
        }

        surface_label(self.state.active_surface)
    }

    fn render_surface(&self, palette: &ShellPalette, cx: &mut Context<Self>) -> gpui::AnyElement {
        #[cfg(debug_assertions)]
        if let Some(surface) = self.developer_surface {
            return match surface {
                DeveloperSurface::ImeSpike => self.ime_spike.clone().map_or_else(
                    || div().child("IME Spike unavailable").into_any_element(),
                    |page| page.into_any_element(),
                ),
                DeveloperSurface::LowLevelInputSpike => {
                    self.low_level_input_spike.clone().map_or_else(
                        || {
                            div()
                                .child("Low-Level Input Spike unavailable")
                                .into_any_element()
                        },
                        |page| page.into_any_element(),
                    )
                }
            };
        }

        match self.state.active_surface {
            ShellSurface::Welcome => render_welcome_surface(
                palette,
                cx.listener(Self::show_source_editor_click),
                cx.listener(Self::open_settings_click),
            ),
            ShellSurface::SourceEditorDevelopment => {
                self.source_editor_demo.clone().into_any_element()
            }
        }
    }
}

impl Render for UmarkRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ShellPalette::from_theme(&self.state.resolved_theme);
        let typography = ShellTypography::from_theme(&self.state.resolved_theme);
        let layout = ShellLayout::resolve(
            window.viewport_size().width.as_f32(),
            &self.state.left_sidebar,
            &self.state.right_sidebar,
        );

        let title_bar = render_title_bar(
            &palette,
            layout.left_visible,
            layout.right_visible,
            cx.listener(Self::toggle_left_click),
            cx.listener(Self::open_settings_click),
            cx.listener(Self::toggle_right_click),
        );
        let surface = self.render_surface(&palette, cx);
        let tab_label = self.surface_label();

        let root = v_flex()
            .id("umark-formal-shell")
            .key_context(SHELL_KEY_CONTEXT)
            .track_focus(&self.shell_focus)
            .tab_stop(false)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(palette.window_background)
            .font_family(typography.control.font_family.clone())
            .text_size(typography.control.font_size)
            .font_weight(typography.control.font_weight)
            .line_height(typography.control.line_height)
            .text_color(palette.text_primary)
            .on_action(cx.listener(Self::toggle_left_action))
            .on_action(cx.listener(Self::toggle_right_action))
            .on_action(cx.listener(Self::open_settings_action))
            .on_action(cx.listener(Self::close_settings_action))
            .on_action(cx.listener(Self::open_about_action))
            .on_action(cx.listener(Self::show_welcome_action))
            .on_action(cx.listener(Self::show_source_editor_action))
            .on_action(cx.listener(Self::cycle_theme_action))
            .on_drag_move::<SidebarResizeDrag>(cx.listener(Self::resize_sidebar_drag))
            .child(title_bar)
            .child(
                h_flex()
                    .min_h_0()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .children(layout.left_visible.then(|| {
                        let sidebar =
                            render_file_sidebar(&palette, cx.listener(Self::toggle_left_click));
                        h_flex()
                            .h_full()
                            .w(px(layout.left_width))
                            .flex_none()
                            .child(sidebar)
                            .into_any_element()
                    }))
                    .children(
                        layout
                            .left_visible
                            .then(|| render_sidebar_divider(SidebarSide::Left, &palette)),
                    )
                    .child(
                        v_flex()
                            .min_w_0()
                            .min_h_0()
                            .flex_1()
                            .h_full()
                            .overflow_hidden()
                            .bg(palette.content_background)
                            .child(render_surface_tab(tab_label, &palette))
                            .child(div().min_h_0().flex_1().overflow_hidden().child(surface)),
                    )
                    .children(
                        layout
                            .right_visible
                            .then(|| render_sidebar_divider(SidebarSide::Right, &palette)),
                    )
                    .children(layout.right_visible.then(|| {
                        let sidebar =
                            render_outline_sidebar(&palette, cx.listener(Self::toggle_right_click));
                        h_flex()
                            .h_full()
                            .w(px(layout.right_width))
                            .flex_none()
                            .child(sidebar)
                            .into_any_element()
                    })),
            )
            .children(self.last_shell_error.clone().map(|message| {
                div()
                    .absolute()
                    .bottom_2()
                    .left_2()
                    .right_2()
                    .p_2()
                    .rounded_md()
                    .bg(palette.warning)
                    .text_color(palette.content_background)
                    .text_sm()
                    .child(message)
            }));

        #[cfg(debug_assertions)]
        let root = {
            root.on_action(cx.listener(Self::show_ime_spike_action))
                .on_action(cx.listener(Self::show_low_level_input_spike_action))
        };

        root
    }
}

fn render_sidebar_divider(side: SidebarSide, palette: &ShellPalette) -> gpui::AnyElement {
    deferred(
        div()
            .relative()
            .h_full()
            .w(px(1.0))
            .flex_none()
            .bg(palette.border_subtle)
            .child(
                div()
                    .id(match side {
                        SidebarSide::Left => "left-sidebar-resize-handle",
                        SidebarSide::Right => "right-sidebar-resize-handle",
                    })
                    .absolute()
                    .left(px(-4.0))
                    .top_0()
                    .h_full()
                    .w(px(9.0))
                    .cursor_col_resize()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_drag(SidebarResizeDrag { side }, |dragged, _, _, cx| {
                        cx.stop_propagation();
                        cx.new(|_| dragged.clone())
                    }),
            ),
    )
    .into_any_element()
}

const fn map_window_appearance(appearance: WindowAppearance) -> SystemAppearance {
    match appearance {
        WindowAppearance::Light | WindowAppearance::VibrantLight => SystemAppearance::Light,
        WindowAppearance::Dark | WindowAppearance::VibrantDark => SystemAppearance::Dark,
    }
}

const fn surface_label(surface: ShellSurface) -> &'static str {
    match surface {
        ShellSurface::Welcome => "Welcome",
        ShellSurface::SourceEditorDevelopment => "Source Editor",
    }
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;

    use super::*;
    use umark_source_editor::actions::{
        SourceEditorCopy, SourceEditorCut, SourceEditorFindOpen, SourceEditorPaste,
        SourceEditorRedo, SourceEditorSelectAll, SourceEditorUndo,
    };

    #[test]
    fn labels_describe_real_shell_surfaces_only() {
        assert_eq!(surface_label(ShellSurface::Welcome), "Welcome");
        assert_eq!(
            surface_label(ShellSurface::SourceEditorDevelopment),
            "Source Editor"
        );
    }

    #[test]
    fn edit_menu_aliases_are_the_formal_source_editor_actions() {
        assert_eq!(TypeId::of::<MenuUndo>(), TypeId::of::<SourceEditorUndo>());
        assert_eq!(TypeId::of::<MenuRedo>(), TypeId::of::<SourceEditorRedo>());
        assert_eq!(TypeId::of::<MenuCut>(), TypeId::of::<SourceEditorCut>());
        assert_eq!(TypeId::of::<MenuCopy>(), TypeId::of::<SourceEditorCopy>());
        assert_eq!(TypeId::of::<MenuPaste>(), TypeId::of::<SourceEditorPaste>());
        assert_eq!(
            TypeId::of::<MenuSelectAll>(),
            TypeId::of::<SourceEditorSelectAll>()
        );
        assert_eq!(
            TypeId::of::<MenuFind>(),
            TypeId::of::<SourceEditorFindOpen>()
        );
    }

    #[test]
    fn developer_actions_follow_the_build_configuration() {
        assert_eq!(DEVELOPER_ACTIONS_ENABLED, cfg!(debug_assertions));
    }

    #[test]
    fn formal_shell_views_contain_no_product_color_literals() {
        let sources = [
            include_str!("shell.rs"),
            include_str!("document_surface.rs"),
            include_str!("empty_state.rs"),
            include_str!("file_sidebar.rs"),
            include_str!("mode_switcher.rs"),
            include_str!("outline_sidebar.rs"),
            include_str!("settings.rs"),
            include_str!("tab_bar.rs"),
            include_str!("title_bar.rs"),
        ];
        let forbidden = [
            concat!("hs", "la("),
            concat!("rg", "ba("),
            concat!("from_", "rgb_hex"),
        ];
        for source in sources {
            assert!(forbidden.iter().all(|pattern| !source.contains(pattern)));
        }
    }
}
