//! Application shell: routes between the formal Source Editor Core Demo
//! (default) and the preserved IME Spike page (explicit dev access only).

use gpui::{
    AppContext as _, ClickEvent, Context, Entity, IntoElement, ParentElement as _, Render,
    Styled as _, Window, div,
};
use gpui_component::{
    ActiveTheme as _, StyledExt as _, button::Button, button::ButtonVariants as _, h_flex, v_flex,
};

use crate::source_editor_demo::SourceEditorDemo;
use crate::spike_page::SpikePage;

pub use umark_source_editor::{SourceEditorRedo as MenuRedo, SourceEditorUndo as MenuUndo};

/// Which surface the shell currently shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ShellPage {
    /// The formal document-backed editor demo (default).
    SourceEditorCore,
    /// The Step 3C IME technical-validation spike (dev access).
    ImeSpike,
}

pub struct UmarkRoot {
    page: ShellPage,
    demo: Entity<SourceEditorDemo>,
    spike: Option<Entity<SpikePage>>,
}

impl UmarkRoot {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let demo = cx.new(|cx| SourceEditorDemo::new(window, cx));
        Self {
            page: ShellPage::SourceEditorCore,
            demo,
            spike: None,
        }
    }

    fn show_spike(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.spike.is_none() {
            self.spike = Some(cx.new(|cx| SpikePage::new(window, cx)));
        }
        self.page = ShellPage::ImeSpike;
        cx.notify();
    }

    fn show_formal(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.page = ShellPage::SourceEditorCore;
        cx.notify();
    }
}

impl Render for UmarkRoot {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let spike_button = Button::new("open-ime-spike-dev")
            .label("Dev: IME Spike")
            .on_click(cx.listener(Self::show_spike));
        let formal_button = Button::new("open-formal-editor")
            .primary()
            .label("Formal Editor Demo")
            .on_click(cx.listener(Self::show_formal));

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .child("Umark — Step 6B Source Editor"),
                    )
                    .child(formal_button)
                    .child(spike_button)
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(match self.page {
                                ShellPage::SourceEditorCore => {
                                    "Default product entry: formal document-backed editor"
                                }
                                ShellPage::ImeSpike => "Technical validation spike (dev access)",
                            }),
                    ),
            )
            .child(match self.page {
                ShellPage::SourceEditorCore => div().size_full().child(self.demo.clone()),
                ShellPage::ImeSpike => div().size_full().children(vec![match self.spike.clone() {
                    Some(spike) => spike.into_any_element(),
                    None => div().child("Spike unavailable").into_any_element(),
                }]),
            })
    }
}
