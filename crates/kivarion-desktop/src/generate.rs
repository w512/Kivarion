//! The password generator under the password field, and the strength meter.
use crate::{desk::Desk, edit::Text, look};
use gpui::{prelude::FluentBuilder as _, *};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    progress::Progress,
    slider::{Slider, SliderEvent, SliderState},
    v_flex,
};
use gpui_kit_assets::IconName as Symbol;
use kivarion_core::generator::{PasswordOptions, entropy, generate, strength};
use zeroize::Zeroizing;

pub struct Generator {
    pub options: PasswordOptions,
    /// Reaches the draft only when the person asks for it.
    pub candidate: Zeroizing<String>,
    length: Entity<SliderState>,
    _sliding: Subscription,
    /// Another app is in front.
    pub hidden: bool,
}

impl Generator {
    fn new(mut options: PasswordOptions, cx: &mut Context<Desk>) -> Self {
        options.length = options.length.clamp(4, 64);
        let length = cx.new(|_| {
            SliderState::new()
                .min(4.)
                .max(64.)
                .step(1.)
                .default_value(options.length as f32)
        });
        let sliding = cx.subscribe(&length, |desk, _, event: &SliderEvent, cx| {
            if let SliderEvent::Change(value) = event {
                let length = value.end().round() as u32;
                desk.generate_with(cx, |options| options.length = length);
            }
        });
        let mut generator = Self {
            options,
            candidate: Zeroizing::default(),
            length,
            _sliding: sliding,
            hidden: false,
        };
        generator.renew();
        generator
    }

    fn renew(&mut self) {
        self.candidate = generate(&self.options).unwrap_or_default();
    }
}

/// From red to green, by the thresholds of the labels.
pub fn meter(id: &'static str, bits: f64, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let color = match bits {
        b if b >= 80. => theme.success,
        b if b >= 40. => theme.warning,
        _ => theme.danger,
    };
    h_flex()
        .gap_2()
        .child(
            div().flex_1().child(
                Progress::new(id)
                    .value((bits / 120. * 100.).min(100.) as f32)
                    .color(color)
                    .accessibility_label("Password strength")
                    .h_1(),
            ),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!("{} · {} bits", strength(bits), bits.round())),
        )
}

pub fn typed_meter(id: &'static str, text: &str, cx: &App) -> Option<impl IntoElement> {
    (!text.is_empty()).then(|| meter(id, entropy(text), cx))
}

impl Desk {
    pub fn toggle_generator(&mut self, cx: &mut Context<Self>) {
        let open = self.editor().is_some_and(|e| e.generator.is_none());
        let generator = open.then(|| Generator::new(self.settings.values().generator, cx));
        if let Some(editor) = self.editor() {
            editor.generator = generator;
        }
        cx.notify();
    }

    pub fn generate_with(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut PasswordOptions),
    ) {
        if let Some(generator) = self.editor().and_then(|e| e.generator.as_mut()) {
            let before = generator.options;
            change(&mut generator.options);
            // A slider reports the same length many times on its way.
            if generator.options != before || generator.candidate.is_empty() {
                generator.renew();
            }
            cx.notify();
        }
    }

    pub fn use_generated(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor() else { return };
        let Some(generator) = editor.generator.take() else {
            return;
        };
        if generator.candidate.is_empty() {
            return;
        }
        let (password, options) = (generator.candidate.to_string(), generator.options);
        editor.draft.set("Password", password.clone());
        if let Some(Text::Line(line)) = editor.input("Password") {
            line.update(cx, |line, cx| {
                line.set_masked(true, w, cx);
                line.set_value(password, w, cx);
            });
        }
        if options != self.settings.values().generator {
            _ = self.settings.change(|values| values.generator = options);
        }
        cx.notify();
    }

    pub fn render_generator(
        &self,
        generator: &Generator,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let options = generator.options;
        let empty = generator.candidate.is_empty();
        let shown = if generator.hidden {
            "•".repeat(12)
        } else {
            generator.candidate.to_string()
        };
        let (muted, danger, mono) = (
            theme.muted_foreground,
            theme.danger,
            theme.mono_font_family.clone(),
        );
        let (border, back) = (theme.border, theme.background);
        type Set = fn(&mut PasswordOptions, bool);
        let sets: [(&str, bool, Set); 5] = [
            ("A–Z", options.upper, |o, on| o.upper = on),
            ("a–z", options.lower, |o, on| o.lower = on),
            ("0–9", options.digits, |o, on| o.digits = on),
            ("!@#", options.symbols, |o, on| o.symbols = on),
            (
                "No similar (I, l, O, 0, 1)",
                options.exclude_similar,
                |o, on| {
                    o.exclude_similar = on;
                },
            ),
        ];
        v_flex()
            .gap_3()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(back)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(mono)
                            .when(empty, |line| line.text_color(danger))
                            .map(|line| {
                                if empty {
                                    line.child("Select at least one character set.")
                                } else if generator.hidden {
                                    line.child(shown)
                                } else {
                                    line.child(look::password(shown, cx))
                                }
                            }),
                    )
                    .child(
                        Button::new("again")
                            .icon(look::symbol(Symbol::RefreshCw))
                            .tooltip("Generate another")
                            .ghost()
                            .small()
                            .on_click(cx.listener(|d, _, _, cx| {
                                d.generate_with(cx, |_| {});
                                if let Some(g) = d.editor().and_then(|e| e.generator.as_mut()) {
                                    g.renew();
                                }
                            })),
                    ),
            )
            .child(meter("generated", options.entropy(), cx))
            .child(
                h_flex()
                    .gap_3()
                    .child(div().text_sm().text_color(muted).child("Length"))
                    .child(
                        div()
                            .flex_1()
                            .child(Slider::new(&generator.length).accessibility_label("Length")),
                    )
                    .child(div().w_6().text_right().child(options.length.to_string())),
            )
            .child(h_flex().flex_wrap().gap_x_4().gap_y_2().children(
                sets.into_iter().enumerate().map(|(i, (label, on, set))| {
                    Checkbox::new(("set", i))
                        .label(label)
                        .checked(on)
                        .on_change(cx.listener(move |d, on: &bool, _, cx| {
                            d.generate_with(cx, |options| set(options, *on));
                        }))
                }),
            ))
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("no-password")
                            .label("Cancel")
                            .small()
                            .on_click(cx.listener(|d, _, _, cx| d.toggle_generator(cx))),
                    )
                    .child(
                        Button::new("use-password")
                            .label("Use Password")
                            .primary()
                            .small()
                            .disabled(empty)
                            .on_click(cx.listener(|d, _, w, cx| d.use_generated(w, cx))),
                    ),
            )
    }
}
