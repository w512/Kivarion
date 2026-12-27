//! Questions inside the window. Unlike a system alert, one disappears with
//! the data when the database is locked, and nothing blocks while it waits.
use crate::desk::Desk;
use gpui::{prelude::FluentBuilder as _, *};
use gpui_component::{
    ActiveTheme as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};

pub type Then = Box<dyn FnOnce(&mut Desk, &mut Window, &mut Context<Desk>)>;
/// Receives the number of the chosen button and the typed text.
type Answer = Box<dyn FnOnce(&mut Desk, usize, String, &mut Window, &mut Context<Desk>)>;

pub struct Prompt {
    pub title: SharedString,
    text: SharedString,
    /// Enter presses the first one, Esc the last one.
    pub choices: Vec<&'static str>,
    /// Enter does not confirm it, and its button is red.
    danger: Option<usize>,
    pub input: Option<Entity<InputState>>,
    typing: Option<Subscription>,
    focus: FocusHandle,
    before: Option<FocusHandle>,
    answer: Answer,
}

impl Desk {
    pub fn ask(
        &mut self,
        (title, text): (impl Into<SharedString>, impl Into<SharedString>),
        choices: &[&'static str],
        danger: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
        answer: impl FnOnce(&mut Desk, usize, String, &mut Window, &mut Context<Desk>) + 'static,
    ) {
        self.show_window(w, cx);
        let focus = cx.focus_handle();
        let before = w.focused(cx);
        focus.focus(w, cx);
        self.prompt = Some(Prompt {
            title: title.into(),
            text: text.into(),
            choices: choices.to_vec(),
            danger,
            input: None,
            typing: None,
            focus,
            before,
            answer: Box::new(answer),
        });
        cx.notify();
    }

    /// The same question with a line to type in.
    pub fn ask_name(
        &mut self,
        title: impl Into<SharedString>,
        (hint, value): (&'static str, String),
        choices: &[&'static str],
        w: &mut Window,
        cx: &mut Context<Self>,
        answer: impl FnOnce(&mut Desk, usize, String, &mut Window, &mut Context<Desk>) + 'static,
    ) {
        self.ask((title, ""), choices, None, w, cx, answer);
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(hint)
                .default_value(value)
        });
        let typing = cx.subscribe_in(&input, w, |desk, _, event, w, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                desk.answer(0, w, cx);
            }
        });
        input.update(cx, |input, cx| input.focus(w, cx));
        if let Some(prompt) = &mut self.prompt {
            prompt.input = Some(input);
            prompt.typing = Some(typing);
        }
    }

    pub fn answer(&mut self, choice: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.prompt.take() else {
            return;
        };
        let text = prompt
            .input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        if let Some(before) = &prompt.before {
            before.focus(w, cx);
        }
        (prompt.answer)(self, choice, text, w, cx);
        cx.notify();
    }

    pub fn render_prompt(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let prompt = self.prompt.as_ref()?;
        let theme = cx.theme();
        let last = prompt.choices.len() - 1;
        let (danger, enter) = (prompt.danger, prompt.input.is_none());
        let buttons = prompt.choices.iter().enumerate().rev().map(|(i, name)| {
            Button::new(("answer", i))
                .label(*name)
                .when(danger == Some(i), |b| b.danger())
                .when(i == 0 && danger != Some(0), |b| b.primary())
                .on_click(cx.listener(move |d, _, w, cx| d.answer(i, w, cx)))
        });
        Some(
            div()
                .id("prompt")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.overlay)
                .track_focus(&prompt.focus)
                .on_key_down(cx.listener(move |d, event: &KeyDownEvent, w, cx| {
                    match event.keystroke.key.as_str() {
                        "escape" => d.answer(last, w, cx),
                        "enter" if enter && danger != Some(0) => d.answer(0, w, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                }))
                .child(
                    v_flex()
                        .id("question")
                        .role(Role::AlertDialog)
                        .aria_label(prompt.title.clone())
                        .w(px(440.))
                        .p_5()
                        .gap_3()
                        .rounded_xl()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.background)
                        .shadow_lg()
                        .child(div().font_semibold().child(prompt.title.clone()))
                        .when(!prompt.text.is_empty(), |card| {
                            card.child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(prompt.text.clone()),
                            )
                        })
                        .children(prompt.input.as_ref().map(Input::new))
                        .child(h_flex().pt_2().gap_2().justify_end().children(buttons)),
                ),
        )
    }
}
