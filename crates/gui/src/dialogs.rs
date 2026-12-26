//! The dialogs, laid out like the web UI's: panel, 18 px title, small
//! uppercase section headings, grey hints, buttons in the footer.

use crate::i18n::{text, tr};
use crate::style::{check, input as text_input, look_text, pick as pick_list, scroll, Look};
use iced::alignment::{Horizontal, Vertical};
use iced::widget::{
    button, column, container, mouse_area, opaque, row, slider, space, vertical_slider,
};
use iced::{Background, Border, Color, Element, Length};

use crate::style::*;
use faderust_core::names::device_label;

use crate::{App, Dialog, Edit, Message, Target, HIDE_AFTER, RELEASE};

/// Height of the equaliser faders in px.
const EQ_H: f32 = 150.0;

fn edit(e: Edit) -> Message {
    Message::Edit(e)
}

/// An effect setting: a slider, or a rotary knob when the design asks for it.
fn ctl<'a>(
    app: &App,
    range: std::ops::RangeInclusive<f32>,
    value: f32,
    step: f32,
    on_change: impl Fn(f32) -> Message + 'a,
) -> Element<'a, Message> {
    if app.prefs.knobs {
        iced::widget::Canvas::new(crate::widgets::Knob {
            value,
            min: *range.start(),
            max: *range.end(),
            step,
            active: true,
            compact: false,
            on_reset: None,
            on_change: Box::new(on_change),
        })
        .width(64)
        .height(64)
        .into()
    } else {
        slider(range, value, on_change).step(step).into()
    }
}

fn close() -> Message {
    Message::Open(None)
}

fn h3(label: impl Into<String>) -> Element<'static, Message> {
    column![
        space().height(8),
        text(tr(&label.into()).to_uppercase())
            .size(12)
            .font(BOLD)
            .color(muted_color())
    ]
    .into()
}

/// A titled group in a card, so a wide dialog reads as a grid of blocks.
fn card<'a>(
    title: impl Into<String>,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut heading = text(tr(&title.into()).to_uppercase())
        .size(12)
        .color(muted_color());
    if is_opencode() {
        heading = heading.font(MONO);
    } else {
        heading = heading.font(BOLD);
    }
    container(column![heading, content.into()].spacing(10))
        .padding(14)
        .width(Length::Fill)
        .style(|_| container::Style {
            background: Some(Background::Color(card_bg())),
            border: Border {
                color: border(),
                width: 1.0,
                radius: if is_opencode() { 0.0 } else { 4.0 }.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// One column of cards; the portions set how wide it is next to the others.
fn cards<'a>(portion: u16, items: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    column(items)
        .spacing(12)
        .width(Length::FillPortion(portion))
        .into()
}

/// A round-cornered on/off switch in the accent colour.
fn switch<'a>(on: bool, msg: impl Fn(bool) -> Message + 'a) -> Element<'a, Message> {
    iced::widget::toggler(on)
        .on_toggle(msg)
        .size(22)
        .style(|_, status| {
            use iced::widget::toggler::Status;
            let (on, hot) = match status {
                Status::Active { is_toggled } => (is_toggled, false),
                Status::Hovered { is_toggled } => (is_toggled, true),
                Status::Disabled { is_toggled } => (is_toggled, false),
            };
            iced::widget::toggler::Style {
                background: Background::Color(if on { accent() } else { well_light() }),
                background_border_width: 1.0,
                background_border_color: if on || hot { accent() } else { border() },
                foreground: Background::Color(if on { on_accent() } else { muted_color() }),
                foreground_border_width: 0.0,
                foreground_border_color: Color::TRANSPARENT,
                text_color: Some(text_color()),
                border_radius: None,
                padding_ratio: 0.2,
            }
        })
        .into()
}

/// One option as a switch with a title and a short explanation: easier to
/// read than a bare check box.
fn opt<'a>(
    title: &'static str,
    desc: &'static str,
    on: bool,
    msg: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    row![
        column![
            text(title).size(13).font(BOLD).color(text_color()),
            text(desc).size(12).color(muted_color()),
        ]
        .spacing(2)
        .width(Length::Fill),
        switch(on, msg),
    ]
    .spacing(14)
    .align_y(Vertical::Center)
    .into()
}

/// Options of one card, one under the other.
fn opts<'a>(items: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    column(items).spacing(12).into()
}

fn hint(label: impl Into<String>) -> Element<'static, Message> {
    let t = text(label.into()).size(12).color(muted_color());
    if is_opencode() {
        t.font(MONO).into()
    } else {
        t.into()
    }
}

fn btn(label: impl Into<String>, msg: Message, primary: bool) -> Element<'static, Message> {
    let look = if primary {
        Look::Primary
    } else {
        Look::Secondary
    };
    let mut t = text(label.into()).size(12).color(look_text(look));
    if is_opencode() {
        t = t.font(MONO);
    } else {
        t = t.size(13);
    }
    button(t)
        .padding([6, 14])
        .on_press(msg)
        .style(flat(look))
        .into()
}

/// A row of buttons of which one is on, like the web UI's segmented control.
fn segmented(items: Vec<(String, bool, Message)>) -> Element<'static, Message> {
    row(items.into_iter().map(|(label, on, msg)| {
        let look = if on { Look::Primary } else { Look::Secondary };
        button(text(label).size(13).color(look_text(look)))
            .padding([6, 14])
            .on_press(msg)
            .style(flat(look))
            .into()
    }))
    .spacing(1)
    .into()
}

thread_local! {
    /// True while the dialog is drawn in a window of its own.
    static STANDALONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Draws the next dialog for a window of its own instead of an overlay.
pub fn set_standalone(on: bool) {
    STANDALONE.with(|s| s.set(on));
}

fn frame<'a>(
    title: String,
    width: f32,
    tall: bool,
    body: Element<'a, Message>,
    footer: Element<'a, Message>,
) -> Element<'a, Message> {
    // In the settings window the bar above already names the dialog and has
    // the close button; only dialogs without a button there keep a title.
    let standalone = STANDALONE.with(|s| s.get());
    let in_nav = ["Presets", "Windows", "Einstellungen", "Soundboard"].contains(&title.as_str());
    let head: Element<'a, Message> = if standalone {
        if in_nav {
            space().height(0).into()
        } else {
            text(title).size(18).color(text_color()).into()
        }
    } else {
        row![
            text(title).size(18).color(text_color()),
            space().width(Length::Fill),
            button(text("✕").size(12).color(text_color()).center())
                .width(28)
                .height(28)
                .padding(0)
                .on_press(close())
                .style(flat(Look::Secondary)),
        ]
        .align_y(Vertical::Center)
        .into()
    };
    let card = container(
        column![
            head,
            scroll(container(body).padding(iced::Padding::default().right(28))).height(
                if STANDALONE.with(|s| s.get()) {
                    Length::Fill
                } else if tall {
                    Length::Fixed(680.0)
                } else {
                    Length::Shrink
                }
            ),
            container(footer)
                .width(Length::Fill)
                .align_x(iced::alignment::Horizontal::Right),
        ]
        .spacing(12),
    )
    .padding(20)
    .width(Length::Fill)
    .max_width(if STANDALONE.with(|s| s.get()) {
        f32::MAX
    } else {
        width
    })
    .height(if STANDALONE.with(|s| s.get()) {
        Length::Fill
    } else {
        Length::Shrink
    })
    .max_height(if STANDALONE.with(|s| s.get()) {
        f32::MAX
    } else if tall {
        780.0
    } else {
        760.0
    })
    .style(|_| container::Style {
        background: Some(Background::Color(panel())),
        border: Border {
            color: border(),
            width: 1.0,
            radius: 4.0.into(),
        },
        ..container::Style::default()
    });
    if STANDALONE.with(|s| s.get()) {
        return container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    }
    // The backdrop swallows clicks; a click on it closes the dialog.
    opaque(
        mouse_area(
            container(opaque(card))
                .center(Length::Fill)
                .padding(24)
                .style(|_| container::Style {
                    background: Some(Background::Color(Color {
                        a: 0.5,
                        ..Color::BLACK
                    })),
                    ..container::Style::default()
                }),
        )
        .on_press(close()),
    )
}

fn no_footer() -> Element<'static, Message> {
    space().width(0).height(0).into()
}

pub fn view(app: &App, d: Dialog) -> Element<'_, Message> {
    match d {
        Dialog::Fx(i) => fx(app, i),
        Dialog::OutFx(o) => out_fx(app, o),
        Dialog::Apps => apps(app),
        Dialog::Presets => presets(app),
        Dialog::Windows => windows(app),
        Dialog::Settings => settings(app),
        Dialog::Log => log(app),
        Dialog::Selftest => selftest(app),
        Dialog::Soundboard => soundboard(app),
        Dialog::Help => help(),
    }
}

fn fx(app: &App, i: usize) -> Element<'_, Message> {
    // The strip can be gone (removed in the devices dialog) while this is open.
    let (Some(f), Some(strip)) = (app.fx.get(i), app.strips.get(i)) else {
        return frame("Effekte".into(), 1040.0, false, hint("Lade …"), no_footer());
    };
    let lit = (strip.shown + 90.0).clamp(1.0, 89.0) as u16;
    // One band of the equaliser: value on top, the fader, frequency below.
    let band = |b: usize, name: &'static str, hz: &'static str| {
        column![
            text(format!("{:+.1}", f.eq[b]))
                .font(MONO)
                .size(13)
                .color(text_color()),
            vertical_slider(-12.0..=12.0, f.eq[b], move |v| edit(Edit::Eq(i, b, v)))
                .step(0.5_f32)
                .height(EQ_H),
            text(tr(name)).size(13).color(text_color()),
            text(hz).font(MONO).size(11).color(muted_color()),
        ]
        .spacing(6)
        .align_x(iced::alignment::Horizontal::Center)
        .width(Length::FillPortion(1))
    };
    // Scale on the left, like a hardware equaliser.
    let eq_scale = column![
        space().height(24),
        column(["+12", "+6", "0", "-6", "-12"].into_iter().map(|t| {
            text(t)
                .font(MONO)
                .size(11)
                .color(if t == "0" {
                    text_color()
                } else {
                    muted_color()
                })
                .into()
        }))
        .height(EQ_H)
        .width(30)
        .align_x(iced::alignment::Horizontal::Right)
        .spacing((EQ_H - 5.0 * 14.0) / 4.0),
    ];
    let echo_row = |name: &'static str, value: String, bar: Element<'static, Message>| {
        row![
            container(text(name).size(13).color(text_color())).width(150),
            bar,
            container(text(value).font(MONO).size(13).color(text_color()))
                .width(70)
                .align_right(Length::Fill),
        ]
        .spacing(10)
        .align_y(Vertical::Center)
    };
    // Words instead of percentages: each choice sets one value, the one
    // nearest to the current value is shown as on.
    let nearest = |value: f32, options: &[f32]| -> usize {
        options
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (**a - value).abs().total_cmp(&(**b - value).abs()))
            .map_or(0, |(k, _)| k)
    };
    const FEEDBACK: [(&str, f32); 4] = [
        ("Keine", 0.0),
        ("Wenige", 0.2),
        ("Mittel", 0.45),
        ("Viele", 0.7),
    ];
    const MIX: [(&str, f32); 3] = [("Dezent", 0.15), ("Mittel", 0.3), ("Deutlich", 0.5)];
    const ECHO_STYLES: [(&str, f32, f32, f32); 4] = [
        ("Slapback", 120.0, 0.15, 0.3),
        ("Raum", 250.0, 0.3, 0.25),
        ("Hall", 500.0, 0.5, 0.3),
        ("Weit", 800.0, 0.6, 0.35),
    ];
    const EQ_STYLES: [(&str, [f32; 3]); 4] = [
        ("Flach", [0.0, 0.0, 0.0]),
        ("Stimme klar", [-2.0, 3.0, 1.5]),
        ("Warm", [3.0, -1.0, -3.0]),
        ("Hell", [-3.0, 2.0, 4.0]),
    ];
    let fb_now = nearest(
        f.echo_feedback,
        &FEEDBACK.iter().map(|(_, v)| *v).collect::<Vec<_>>(),
    );
    let mix_now = nearest(f.echo_mix, &MIX.iter().map(|(_, v)| *v).collect::<Vec<_>>());
    let style_now = ECHO_STYLES.iter().position(|(_, ms, fb, mix)| {
        (f.echo_ms - ms).abs() < 5.0
            && (f.echo_feedback - fb).abs() < 0.03
            && (f.echo_mix - mix).abs() < 0.03
    });
    let eq_now = EQ_STYLES
        .iter()
        .position(|(_, g)| (0..3).all(|b| (f.eq[b] - g[b]).abs() < 0.3));
    let echo_style = segmented(
        ECHO_STYLES
            .iter()
            .enumerate()
            .map(|(k, (name, ms, fb, mix))| {
                (
                    tr(name),
                    style_now == Some(k),
                    edit(Edit::EchoStyle(i, *ms, *fb, *mix)),
                )
            })
            .collect(),
    );
    let echo_feedback = segmented(
        FEEDBACK
            .iter()
            .enumerate()
            .map(|(k, (name, v))| (tr(name), fb_now == k, edit(Edit::EchoFeedback(i, *v))))
            .collect(),
    );
    let echo_mix = segmented(
        MIX.iter()
            .enumerate()
            .map(|(k, (name, v))| (tr(name), mix_now == k, edit(Edit::EchoMix(i, *v))))
            .collect(),
    );
    let eq_style = segmented(
        EQ_STYLES
            .iter()
            .enumerate()
            .map(|(k, (name, g))| (tr(name), eq_now == Some(k), edit(Edit::EqStyle(i, *g))))
            .collect(),
    );
    let gate_bar = row![
        space().width(160),
        container(row![
            container(space())
                .width(Length::FillPortion(lit))
                .height(8)
                .style(|_| container::Style {
                    background: Some(Background::Color(signal())),
                    ..container::Style::default()
                }),
            space().width(Length::FillPortion(90 - lit)),
        ])
        .width(Length::Fill)
        .style(|_| container::Style {
            background: Some(Background::Color(panel_2())),
            border: Border {
                radius: 4.0.into(),
                ..Border::default()
            },
            ..container::Style::default()
        }),
    ];
    let denoise_card = card(
        "Rauschfilter",
        column![
            check(f.denoise)
                .label(tr("Hintergrundgeräusche entfernen"))
                .on_toggle(move |v| edit(Edit::Denoise(i, v))),
            hint("Filtert Tastatur, Lüfter und Rauschen aus der Stimme."),
            row![
                container(text("Strength").size(13).color(text_color())).width(150),
                segmented(
                    [("Leicht", 0.4_f32), ("Mittel", 0.7), ("Stark", 1.0)]
                        .into_iter()
                        .map(|(name, amount)| (
                            tr(name),
                            (f.denoise_amount - amount).abs() < 0.05,
                            edit(Edit::DenoiseAmount(i, amount))
                        ))
                        .collect()
                ),
            ]
            .align_y(Vertical::Center),
        ]
        .spacing(8),
    );
    let low_cut_card = card(
        "Low-Cut",
        column![
            segmented(
                [0u16, 80, 120, 160]
                    .into_iter()
                    .map(|hz| (
                        if hz == 0 {
                            "Aus".into()
                        } else {
                            format!("{hz} Hz")
                        },
                        f.low_cut == hz,
                        edit(Edit::LowCut(i, hz))
                    ))
                    .collect()
            ),
            hint("Schneidet Brummen und Trittschall unten ab."),
        ]
        .spacing(8),
    );
    let eq_card = card(
        "EQ",
        column![
            row![
                eq_style,
                space().width(Length::Fill),
                btn("Reset EQ", edit(Edit::EqReset(i)), false),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            row![
                eq_scale,
                band(0, "Bass", "120 Hz"),
                band(1, "Präsenz", "3 kHz"),
                band(2, "Höhen", "8 kHz"),
            ]
            .spacing(8),
            hint("Regler ziehen: ±12 dB in Schritten von 0,5."),
        ]
        .spacing(10),
    );
    let gate_card = card(
        "Gate",
        column![
            check(f.gate)
                .label(tr("Stumm unter der Schwelle"))
                .on_toggle(move |v| edit(Edit::Gate(i, v))),
            row![
                container(text("Schwelle").size(13).color(text_color())).width(150),
                ctl(app, -90.0..=-10.0, f.gate_db, 1.0, move |v| edit(
                    Edit::GateDb(i, v.round())
                )),
                container(
                    text(format!("{} dB", f.gate_db))
                        .font(MONO)
                        .size(13)
                        .color(text_color())
                )
                .width(70)
                .align_right(Length::Fill),
            ]
            .spacing(10)
            .align_y(Vertical::Center),
            gate_bar,
            hint("Der Balken zeigt den Pegel, der Strich die Schwelle."),
        ]
        .spacing(8),
    );
    let echo_card = card(
        "Echo",
        column![
            check(f.echo)
                .label(tr("Echo-Effekt"))
                .on_toggle(move |v| edit(Edit::Echo(i, v))),
            echo_row("Stil", String::new(), echo_style),
            echo_row(
                "Abstand",
                format!("{} ms", f.echo_ms.round()),
                ctl(app, 50.0..=1000.0, f.echo_ms, 10.0, move |v| edit(
                    Edit::EchoMs(i, (v / 10.0).round() * 10.0)
                ))
            ),
            echo_row("Nachhall", String::new(), echo_feedback),
            echo_row("Lautstärke", String::new(), echo_mix),
            hint("Stil stellt alles auf einmal ein. Darunter kannst du Abstand, Nachhall und Lautstärke des Echos einzeln ändern."),
        ]
        .spacing(8),
    );
    let comp_card = card(
        "Compressor",
        column![
            check(f.comp)
                .label("Compressor enabled")
                .on_toggle(move |v| edit(Edit::Comp(i, v))),
            echo_row(
                "Threshold",
                format!("{:.0} dB", f.comp_threshold_db),
                ctl(app, -60.0..=0.0, f.comp_threshold_db, 1.0, move |v| edit(
                    Edit::CompThreshold(i, v.round())
                ))
            ),
            echo_row(
                "Ratio",
                format!("{:.1}:1", f.comp_ratio),
                ctl(app, 1.0..=20.0, f.comp_ratio, 0.5, move |v| edit(
                    Edit::CompRatio(i, (v * 2.0).round() / 2.0)
                ))
            ),
            echo_row(
                "Attack",
                format!("{:.1} ms", f.comp_attack_ms),
                ctl(app, 0.5..=100.0, f.comp_attack_ms, 0.5, move |v| edit(
                    Edit::CompAttack(i, (v * 2.0).round() / 2.0)
                ))
            ),
            echo_row(
                "Release",
                format!("{:.0} ms", f.comp_release_ms),
                ctl(app, 10.0..=1000.0, f.comp_release_ms, 10.0, move |v| edit(
                    Edit::CompRelease(i, (v / 10.0).round() * 10.0)
                ))
            ),
            echo_row(
                "Makeup",
                format!("{:+.1} dB", f.comp_makeup_db),
                ctl(app, 0.0..=24.0, f.comp_makeup_db, 0.5, move |v| edit(
                    Edit::CompMakeup(i, (v * 2.0).round() / 2.0)
                ))
            ),
            hint("Evens out quiet and loud passages of the signal."),
        ]
        .spacing(8),
    );
    let limiter_card = card(
        "Limiter",
        column![
            check(f.limiter)
                .label("Peak limiter enabled")
                .on_toggle(move |v| edit(Edit::Limiter(i, v))),
            echo_row(
                "Ceiling",
                format!("{:.1} dB", f.limiter_ceiling_db),
                ctl(app, -12.0..=0.0, f.limiter_ceiling_db, 0.5, move |v| edit(
                    Edit::LimiterCeiling(i, (v * 2.0).round() / 2.0)
                ))
            ),
            hint("Prevents clipping above the set ceiling level."),
        ]
        .spacing(8),
    );
    let reverb_card = card(
        "Reverb",
        column![
            check(f.reverb)
                .label("Reverb effect")
                .on_toggle(move |v| edit(Edit::Reverb(i, v))),
            echo_row(
                "Room",
                format!("{:.0} %", f.reverb_room * 100.0),
                ctl(app, 0.0..=1.0, f.reverb_room, 0.05, move |v| edit(
                    Edit::ReverbRoom(i, (v * 20.0).round() / 20.0)
                ))
            ),
            echo_row(
                "Damping",
                format!("{:.0} %", f.reverb_damp * 100.0),
                ctl(app, 0.0..=1.0, f.reverb_damp, 0.05, move |v| edit(
                    Edit::ReverbDamp(i, (v * 20.0).round() / 20.0)
                ))
            ),
            echo_row(
                "Mix",
                format!("{:.0} %", f.reverb_mix * 100.0),
                ctl(app, 0.0..=1.0, f.reverb_mix, 0.05, move |v| edit(
                    Edit::ReverbMix(i, (v * 20.0).round() / 20.0)
                ))
            ),
            hint("Adds a smooth stereo room tail."),
        ]
        .spacing(8),
    );
    let pan_label = if f.pan.abs() < 0.02 {
        "C".to_string()
    } else if f.pan < 0.0 {
        format!("L {:.0}", -f.pan * 100.0)
    } else {
        format!("R {:.0}", f.pan * 100.0)
    };
    let pan_card = card(
        "Pan",
        column![
            echo_row(
                "Position",
                pan_label,
                ctl(app, -1.0..=1.0, f.pan, 0.05, move |v| edit(
                    Edit::Pan(i, (v * 20.0).round() / 20.0)
                ))
            ),
            hint("Stereo balance between left (L), center (C), and right (R)."),
        ]
        .spacing(8),
    );
    let body = scroll(
        row![
            cards(
                1,
                vec![denoise_card, low_cut_card, eq_card, comp_card, limiter_card]
            ),
            cards(
                1,
                vec![
                    gate_card,
                    echo_card,
                    reverb_card,
                    pan_card,
                    card("Ducking", duck(app, i))
                ]
            ),
        ]
        .spacing(12)
        .align_y(Vertical::Top),
    );
    let input_rec_label = if strip.recording {
        format!(
            "Stop track ({:.1} s)",
            strip.rec_frames as f64 / 48_000.0
        )
    } else {
        "Record track".to_string()
    };
    frame(
        format!("{}: {}", tr("Effekte"), strip.label),
        1040.0,
        true,
        body.into(),
        row![
            btn(input_rec_label, Message::ToggleInputRecord(i), strip.recording),
            btn("Reset", edit(Edit::ResetFx(i)), false),
        ]
        .spacing(8)
        .into(),
    )
}

/// Output bus processing: 6-band parametric EQ, brickwall limiter, sync delay,
/// and integrated WAV/AIFF recorder controls.
fn out_fx(app: &App, o: usize) -> Element<'_, Message> {
    let (Some(f), Some(out)) = (app.out_fx.get(o), app.outs.get(o)) else {
        return frame(
            "Output Effects".into(),
            1040.0,
            false,
            hint("Loading ..."),
            no_footer(),
        );
    };
    let fx_row = |name: &'static str, value: String, bar: Element<'static, Message>| {
        row![
            container(text(name).size(13).color(text_color())).width(150),
            bar,
            container(text(value).font(MONO).size(13).color(text_color()))
                .width(76)
                .align_right(Length::Fill),
        ]
        .spacing(10)
        .align_y(Vertical::Center)
    };
    let format_hz = |hz: f32| {
        if hz >= 1000.0 {
            format!("{:.1} kHz", hz / 1000.0)
        } else {
            format!("{:.0} Hz", hz)
        }
    };
    let band_kind = |b: usize| match b {
        0 => "Low-Shelf",
        5 => "High-Shelf",
        _ => "Peak",
    };
    let bands = row(f.eq.iter().enumerate().map(|(b, band)| {
        let hz = band.freq_hz;
        let gain = band.gain_db;
        let q = band.q;
        column![
            text(format!("{gain:+.1}"))
                .font(MONO)
                .size(12)
                .color(text_color()),
            vertical_slider(-18.0..=18.0, gain, move |v| edit(Edit::OutEqGain(
                o,
                b,
                (v * 2.0).round() / 2.0
            )))
            .step(0.5_f32)
            .height(EQ_H),
            text(format_hz(hz)).font(MONO).size(11).color(text_color()),
            text(band_kind(b)).size(10).color(muted_color()),
            ctl(app, 20.0..=20_000.0, hz, 10.0, move |v| edit(
                Edit::OutEqFreq(o, b, v.round())
            )),
            text(format!("Q {q:.1}"))
                .font(MONO)
                .size(10)
                .color(muted_color()),
            ctl(app, 0.2..=10.0, q, 0.1, move |v| edit(Edit::OutEqQ(
                o,
                b,
                (v * 10.0).round() / 10.0
            ))),
        ]
        .spacing(4)
        .align_x(iced::alignment::Horizontal::Center)
        .width(Length::FillPortion(1))
        .into()
    }))
    .spacing(10);
    let eq_card = card(
        "6-Band EQ",
        column![
            row![
                check(f.eq_enabled)
                    .label("Enable 6-band parametric EQ")
                    .on_toggle(move |v| edit(Edit::OutEqEnabled(o, v))),
                space().width(Length::Fill),
                btn("Reset EQ", edit(Edit::OutEqReset(o)), false),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            bands,
            hint("Band 1: low shelf, Bands 2-5: peaking with Q, Band 6: high shelf (+/-18 dB)."),
        ]
        .spacing(10),
    );
    let comp_label = if f.comp_amount <= 0.0 {
        "OFF".to_string()
    } else {
        format!("{:.1}", f.comp_amount)
    };
    let limit_label = if !f.limiter {
        "OFF".to_string()
    } else {
        format!("{:.1} dB", f.limiter_ceiling_db)
    };
    let comp_knob = column![
        text("COMP").font(MONO).size(11).color(muted_color()),
        iced::widget::Canvas::new(crate::widgets::Knob {
            value: f.comp_amount,
            min: 0.0,
            max: 10.0,
            step: 0.1,
            active: f.comp_amount > 0.0,
            compact: false,
            on_reset: Some(edit(Edit::OutComp(o, 0.0))),
            on_change: Box::new(move |v| edit(Edit::OutComp(o, (v * 10.0).round() / 10.0))),
        })
        .width(68)
        .height(68),
        text(comp_label).font(MONO).size(12).color(if f.comp_amount > 0.0 {
            text_color()
        } else {
            muted_color()
        }),
        btn("Reset", edit(Edit::OutComp(o, 0.0)), false),
    ]
    .spacing(6)
    .align_x(Horizontal::Center)
    .width(Length::FillPortion(1));
    let limit_knob = column![
        text("LIMIT").font(MONO).size(11).color(muted_color()),
        iced::widget::Canvas::new(crate::widgets::Knob {
            value: f.limiter_ceiling_db,
            min: -12.0,
            max: 0.0,
            step: 0.5,
            active: f.limiter,
            compact: false,
            on_reset: Some(edit(Edit::OutLimiterReset(o))),
            on_change: Box::new(move |v| edit(Edit::OutLimiterCeiling(
                o,
                (v * 2.0).round() / 2.0
            ))),
        })
        .width(68)
        .height(68),
        text(limit_label).font(MONO).size(12).color(if f.limiter {
            text_color()
        } else {
            muted_color()
        }),
        check(f.limiter)
            .label("Active")
            .on_toggle(move |v| edit(Edit::OutLimiter(o, v))),
    ]
    .spacing(6)
    .align_x(Horizontal::Center)
    .width(Length::FillPortion(1));
    let divider = container(space().width(1).height(112)).style(|_| container::Style {
        background: Some(Background::Color(border())),
        ..container::Style::default()
    });
    let limiter_card = card(
        "Dynamics",
        column![
            row![comp_knob, divider, limit_knob]
                .spacing(12)
                .align_y(Vertical::Top),
            hint("Comp lifts quiet speech. Limit caps peaks."),
        ]
        .spacing(10),
    );
    let delay_card = card(
        "Sync Delay",
        column![
            fx_row(
                "Delay",
                format!("{:.0} ms", f.delay_ms),
                ctl(app, 0.0..=500.0, f.delay_ms, 5.0, move |v| edit(
                    Edit::OutDelayMs(o, (v / 5.0).round() * 5.0)
                ))
            ),
            hint("Aligns latency across speakers or wireless headsets."),
        ]
        .spacing(8),
    );
    let rec_status = if out.recording {
        format!("Recording ({:.1} s)", out.rec_frames as f64 / 48_000.0)
    } else {
        format!("Ready ({})", app.record_format.label())
    };
    let multitrack_active = app.strips.iter().any(|s| s.recording);
    let format_row = row(faderust_core::config::RecordFormat::ALL.into_iter().map(|fmt| {
        let on = app.record_format == fmt;
        let look = if on { Look::Primary } else { Look::Secondary };
        let mut lbl = text(fmt.short_label()).size(11).color(look_text(look)).center();
        if is_opencode() {
            lbl = lbl.font(MONO);
        }
        button(lbl)
            .width(Length::FillPortion(1))
            .padding([6, 4])
            .on_press(Message::RecordFormat(fmt))
            .style(flat(look))
            .into()
    }))
    .spacing(2);
    let rec_card = card(
        "Recording",
        column![
            row![
                text(rec_status).size(13).color(if out.recording {
                    danger()
                } else {
                    text_color()
                }),
                space().width(Length::Fill),
                btn(
                    if out.recording {
                        "Stop"
                    } else {
                        "Record output"
                    },
                    Message::ToggleRecord(o),
                    !out.recording,
                ),
            ]
            .spacing(10)
            .align_y(Vertical::Center),
            format_row,
            row![
                text(if multitrack_active {
                    "Multitrack recording active."
                } else {
                    "Multitrack: separate file per input."
                })
                .size(12)
                .color(if multitrack_active {
                    danger()
                } else {
                    muted_color()
                }),
                space().width(Length::Fill),
                btn(
                    if multitrack_active {
                        "Stop multitrack"
                    } else {
                        "Start multitrack"
                    },
                    Message::ToggleMultitrack,
                    multitrack_active,
                ),
            ]
            .spacing(10)
            .align_y(Vertical::Center),
            hint("Records post-FX audio to WAV or AIFF."),
        ]
        .spacing(10),
    );
    let body = scroll(
        column![
            eq_card,
            row![
                cards(1, vec![limiter_card, delay_card]),
                cards(1, vec![rec_card]),
            ]
            .spacing(12)
            .align_y(Vertical::Top),
        ]
        .spacing(12),
    );
    frame(
        format!("Output Effects: {}", out.label),
        1040.0,
        true,
        body.into(),
        row![btn("Reset", edit(Edit::OutFxReset(o)), false),]
            .spacing(8)
            .into(),
    )
}

/// Ducking: this input gets quieter while another one is loud.
fn duck(app: &App, i: usize) -> Element<'static, Message> {
    let d = app.duck.get(i).copied().unwrap_or_default();
    let off = Choice {
        id: String::new(),
        label: tr("Aus").to_string(),
    };
    let mut choices = vec![off.clone()];
    for (j, s) in app.strips.iter().enumerate().filter(|(j, _)| *j != i) {
        choices.push(Choice {
            id: j.to_string(),
            label: s.label.clone(),
        });
    }
    let current = d
        .trigger
        .and_then(|t| choices.iter().find(|c| c.id == t.to_string()).cloned())
        .unwrap_or(off);
    let line = |name: &'static str,
                range: std::ops::RangeInclusive<f32>,
                value: f32,
                unit: &'static str,
                step: f32,
                make: fn(usize, f32) -> Edit| {
        row![
            container(text(name).size(13).color(text_color())).width(150),
            ctl(app, range, value, step, move |v| edit(make(i, v))),
            container(
                text(format!("{value:.0} {unit}"))
                    .font(MONO)
                    .size(13)
                    .color(text_color())
            )
            .width(70)
            .align_right(Length::Fill),
        ]
        .spacing(10)
        .align_y(Vertical::Center)
    };
    let mut body = column![
        row![
            container(text("Trigger").size(13).color(text_color())).width(150),
            pick_list(choices, Some(current), move |c| edit(Edit::DuckTrigger(
                i,
                c.id.parse().ok()
            )))
            .width(Length::Fill),
        ]
        .spacing(10)
        .align_y(Vertical::Center),
        hint("Wird leiser, sobald der gewählte Eingang spricht, z. B. Musik unter dem Mikrofon."),
    ]
    .spacing(8);
    if d.trigger.is_some() {
        body = body
            .push(line(
                "Schwelle",
                -80.0..=-10.0,
                d.threshold_db,
                "dB",
                1.0,
                Edit::DuckThreshold,
            ))
            .push(line(
                "Absenkung",
                0.0..=40.0,
                d.amount_db,
                "dB",
                1.0,
                Edit::DuckAmount,
            ))
            .push(line(
                "Einsatz",
                1.0..=500.0,
                d.attack_ms,
                "ms",
                1.0,
                Edit::DuckAttack,
            ))
            .push(line(
                "Rückkehr",
                20.0..=3000.0,
                d.release_ms,
                "ms",
                10.0,
                Edit::DuckRelease,
            ));
    }
    body.into()
}

/// A device for a pick list: shown by its label, identified by `id`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

fn error_line(app: &App) -> Element<'static, Message> {
    if app.dialog_error.is_empty() {
        space().height(0).into()
    } else {
        text(app.dialog_error.clone())
            .size(13)
            .color(danger())
            .into()
    }
}

fn apps(app: &App) -> Element<'_, Message> {
    let tab_bar = segmented(vec![
        ("Running Apps".to_string(), app.apps_tab == 0, edit(Edit::AppsTab(0))),
        (
            "Auto-Routing Rules".to_string(),
            app.apps_tab == 1,
            edit(Edit::AppsTab(1)),
        ),
    ]);
    if app.apps_tab == 1 {
        return auto_routing_tab(app, tab_bar);
    }
    let mut list = column![tab_bar].spacing(10);
    match &app.apps_data {
        None => list = list.push(hint("Lade …")),
        Some(data) if !data.supported => {
            list = list.push(hint(
                "Ausgabegeräte pro Programm gibt es nur unter Windows.",
            ))
        }
        Some(data) => {
            if !data.devices.iter().any(|d| d.cable) {
                list = list.push(
                    container(
                        text("No Faderust Cable yet. With \"+ Input\" Faderust captures a program directly. To keep it from also playing through your speakers, it needs a silent device: the Faderust Cable (set it up under Devices).")
                            .size(13)
                            .color(text_color()),
                    )
                    .padding([10, 12])
                    .style(|_| container::Style {
                        border: Border {
                            color: accent(),
                            width: 1.0,
                            radius: 3.0.into(),
                        },
                        ..container::Style::default()
                    }),
                );
            }
            for cable in app.unused_cables() {
                list = list.push(
                    row![
                        text(format!(
                            "{} {}",
                            device_label(&cable),
                            tr("wird von keinem Eingang genutzt.")
                        ))
                        .size(13)
                        .color(text_color()),
                        space().width(Length::Fill),
                        btn(
                            "Als Eingang anlegen",
                            edit(Edit::AppInput(cable.clone(), device_label(&cable))),
                            true
                        ),
                    ]
                    .spacing(8)
                    .align_y(Vertical::Center),
                );
            }
            let quiet = app.quiet_cable();
            let cfg = app.config();
            // Programs playing now, then programs that are inputs but silent.
            let mut rows: Vec<(String, String, Vec<u32>)> = data
                .apps
                .iter()
                .map(|a| {
                    (
                        format!("app:{}", a.exe.to_lowercase()),
                        a.name.clone(),
                        a.pids.clone(),
                    )
                })
                .collect();
            for i in &cfg.inputs {
                let device = i.device.to_lowercase();
                if device.starts_with("app:") && !rows.iter().any(|r| r.0 == device) {
                    rows.push((device, i.label.clone(), vec![]));
                }
            }
            // Switched on first, then by name.
            let on_of = |device: &str| {
                cfg.inputs
                    .iter()
                    .any(|i| i.device.eq_ignore_ascii_case(device))
            };
            rows.sort_by_key(|r| (!on_of(&r.0), r.1.to_lowercase()));
            let total = rows.len();
            let on_count = rows.iter().filter(|r| on_of(&r.0)).count();
            let needle = app.apps_filter.trim().to_lowercase();
            let mut lines: Vec<Element<'_, Message>> = vec![];
            for (device, name, pids) in rows {
                let on = on_of(&device);
                if (app.apps_only_on && !on)
                    || (!needle.is_empty() && !name.to_lowercase().contains(&needle))
                {
                    continue;
                }
                let closed = pids.is_empty();
                let toggle = {
                    let (device, name, pids) = (device.clone(), name.clone(), pids.clone());
                    let cable = quiet.as_ref().map(|q| q.id.clone());
                    switch(on, move |v| {
                        edit(if v {
                            Edit::ProgramOn(
                                device.clone(),
                                name.clone(),
                                pids.clone(),
                                cable.clone(),
                            )
                        } else {
                            Edit::ProgramOff(device.clone(), pids.clone())
                        })
                    })
                };
                let status = if closed {
                    text(tr("beendet")).size(12).color(muted_color())
                } else {
                    text(tr("läuft")).size(12).color(signal())
                };
                lines.push(
                    container(
                        row![
                            toggle,
                            text(name)
                                .size(14)
                                .font(if on { BOLD } else { iced::Font::DEFAULT })
                                .color(text_color())
                                .width(Length::Fill),
                            status,
                        ]
                        .spacing(14)
                        .align_y(Vertical::Center),
                    )
                    .padding([8, 4])
                    .width(Length::Fill)
                    .style(|_| container::Style {
                        border: Border {
                            color: border(),
                            width: 0.0,
                            radius: 0.0.into(),
                        },
                        ..container::Style::default()
                    })
                    .into(),
                );
            }
            if quiet.is_none() && !data.apps.is_empty() {
                list = list.push(
                    row![
                        hint(
                            "Ohne ein Faderust Kabel hörst du ein aufgenommenes Programm doppelt."
                        ),
                        space().width(Length::Fill),
                        btn("Faderust Kabel einrichten", edit(Edit::UsbSetup), true),
                    ]
                    .spacing(8)
                    .align_y(Vertical::Center),
                );
            }
            list = list.push(
                row![
                    text_input("Programm suchen …", &app.apps_filter)
                        .on_input(|t| edit(Edit::AppsFilter(t))),
                    segmented(vec![
                        (tr("Alle"), !app.apps_only_on, edit(Edit::AppsOnlyOn(false))),
                        (
                            format!("{} ({on_count})", tr("Eingeschaltet")),
                            app.apps_only_on,
                            edit(Edit::AppsOnlyOn(true)),
                        ),
                    ]),
                ]
                .spacing(10)
                .align_y(Vertical::Center),
            );
            if lines.is_empty() {
                lines.push(hint(if total == 0 {
                    "Gerade spielt kein Programm Ton ab. Starte die Wiedergabe und tippe auf „Aktualisieren“."
                } else {
                    "Kein Programm gefunden."
                }));
            }
            list = list.push(card("Programme", column(lines).spacing(2)));
        }
    }
    let body = column![
        error_line(app),
        list,
        hint("Eingeschaltet wird ein Programm auf das stille Faderust Kabel gestellt und als Eingang aufgenommen; ausgeschaltet geht es zurück auf Windows-Standard. Manche Programme übernehmen das erst nach einem Neustart."),
    ]
    .spacing(16);
    frame(
        "Programme".into(),
        560.0,
        false,
        body.into(),
        row![btn("Aktualisieren", edit(Edit::Refresh), false),]
            .spacing(8)
            .into(),
    )
}

fn auto_routing_tab<'a>(app: &'a App, tab_bar: Element<'a, Message>) -> Element<'a, Message> {
    let cfg = app.config();
    let has_groups = cfg.inputs.iter().any(|i| i.device.starts_with("group:"));
    let mut body = column![error_line(app), tab_bar].spacing(12);

    if !has_groups {
        body = body.push(card(
            "Quick Setup",
            column![
                text("Create Voice, Music, and Game category strips with starter auto-routing rules (Discord, Teams, Spotify, Active Game).")
                    .size(13)
                    .color(text_color()),
                btn(
                    "Quick Setup (Voice / Music / Game)",
                    edit(Edit::QuickSetupRouting),
                    true,
                ),
            ]
            .spacing(10),
        ));
    }

    let mut rules_col = column![].spacing(6);
    if cfg.routing_rules.is_empty() {
        rules_col = rules_col.push(hint("No auto-routing rules yet."));
    } else {
        for (idx, rule) in cfg.routing_rules.iter().enumerate() {
            let target_label = cfg
                .inputs
                .iter()
                .find(|i| i.device.eq_ignore_ascii_case(&rule.target_group))
                .map(|i| i.label.clone())
                .unwrap_or_else(|| {
                    rule.target_group
                        .strip_prefix("group:")
                        .unwrap_or(&rule.target_group)
                        .to_string()
                });
            let badge = container(
                text(rule.matcher.kind_label())
                    .size(10)
                    .font(MONO)
                    .color(if rule.enabled { signal() } else { muted_color() }),
            )
            .padding([2, 6])
            .style(move |_| container::Style {
                border: Border {
                    color: control_border(),
                    width: 1.0,
                    radius: if is_opencode() { 0.0 } else { 3.0 }.into(),
                },
                ..container::Style::default()
            });
            rules_col = rules_col.push(
                row![
                    switch(rule.enabled, move |v| edit(Edit::ToggleRule(idx, v))),
                    badge,
                    text(rule.matcher.display_value())
                        .size(13)
                        .font(MONO)
                        .color(text_color())
                        .width(Length::Fill),
                    text("→").size(13).color(muted_color()),
                    text(target_label)
                        .size(13)
                        .font(BOLD)
                        .color(text_color()),
                    btn("Remove", edit(Edit::RemoveRule(idx)), false),
                ]
                .spacing(10)
                .align_y(Vertical::Center),
            );
        }
    }
    body = body.push(card("Active Rules", rules_col));

    let mut targets: Vec<(String, String)> = vec![
        ("group:voice".into(), "Voice".into()),
        ("group:music".into(), "Music".into()),
        ("group:game".into(), "Game".into()),
    ];
    for i in &cfg.inputs {
        if i.device.starts_with("group:")
            && !targets.iter().any(|(d, _)| d.eq_ignore_ascii_case(&i.device))
        {
            targets.push((i.device.to_ascii_lowercase(), i.label.clone()));
        }
    }
    let target_picker = row(targets.into_iter().map(|(dev, lbl)| {
        let active = app.rule_target.eq_ignore_ascii_case(&dev);
        btn(lbl, edit(Edit::RuleTarget(dev)), active)
    }))
    .spacing(6);

    let kind_picker = segmented(vec![
        ("Exe".to_string(), app.rule_kind == 0, edit(Edit::RuleKind(0))),
        (
            "Pattern".to_string(),
            app.rule_kind == 1,
            edit(Edit::RuleKind(1)),
        ),
        (
            "Active Game".to_string(),
            app.rule_kind == 2,
            edit(Edit::RuleKind(2)),
        ),
    ]);

    let mut add_col = column![kind_picker].spacing(8);
    if app.rule_kind != 2 {
        let placeholder = if app.rule_kind == 0 {
            "discord.exe"
        } else {
            "*steamapps*"
        };
        add_col = add_col.push(
            text_input(placeholder, &app.rule_value)
                .on_input(|t| edit(Edit::RuleValue(t)))
                .on_submit(edit(Edit::AddRule)),
        );
    }
    add_col = add_col.push(
        row![
            text("Target strip:").size(12).color(muted_color()),
            target_picker,
            space().width(Length::Fill),
            btn("Add Rule", edit(Edit::AddRule), true),
        ]
        .spacing(8)
        .align_y(Vertical::Center),
    );
    body = body.push(card("Add Rule", add_col));

    body = body.push(
        check(cfg.auto_park_routed)
            .label("Auto-park matched apps to quiet Faderust Cable (prevents double audio)")
            .on_toggle(|v| edit(Edit::AutoParkRouted(v))),
    );

    frame(
        "Auto-Routing".into(),
        600.0,
        false,
        body.into(),
        row![btn("Refresh", edit(Edit::Refresh), false)]
            .spacing(8)
            .into(),
    )
}

fn presets(app: &App) -> Element<'_, Message> {
    let cfg = app.config();
    let active_name = app
        .active_scene
        .as_deref()
        .or(cfg.active_scene.as_deref());
    let mut list = column![].spacing(8);
    if cfg.presets.is_empty() {
        list = list.push(hint("No scenes saved yet."));
    }
    for p in &cfg.presets {
        let is_active = active_name == Some(p.name.as_str());
        let mut meta = row![
            text(p.name.clone())
                .size(14)
                .font(if is_active { BOLD } else { iced::Font::DEFAULT })
                .color(text_color()),
        ]
        .spacing(8)
        .align_y(Vertical::Center);
        if is_active {
            meta = meta.push(
                text("ACTIVE")
                    .size(10)
                    .font(MONO)
                    .color(signal()),
            );
        }
        if p.include_fx {
            meta = meta.push(
                text("FX")
                    .size(10)
                    .font(MONO)
                    .color(muted_color()),
            );
        }
        for t in &p.auto_triggers {
            meta = meta.push(
                text(t.badge())
                    .size(10)
                    .font(MONO)
                    .color(accent_light()),
            );
        }
        list = list.push(
            row![
                container(meta).width(Length::Fill),
                btn("Load", edit(Edit::LoadPreset(p.name.clone())), is_active),
                btn("Export", edit(Edit::ExportPreset(p.name.clone())), false),
                btn("Delete", edit(Edit::DeletePreset(p.name.clone())), false),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
        );
    }

    let trigger_picker = segmented(vec![
        (
            "Manual".to_string(),
            app.scene_trigger_kind == 0,
            edit(Edit::SceneTriggerKind(0)),
        ),
        (
            "Active Game".to_string(),
            app.scene_trigger_kind == 1,
            edit(Edit::SceneTriggerKind(1)),
        ),
        (
            "App .exe".to_string(),
            app.scene_trigger_kind == 2,
            edit(Edit::SceneTriggerKind(2)),
        ),
    ]);

    let mut save_col = column![
        row![
            text_input("Scene name", &app.new_preset)
                .on_input(|t| edit(Edit::NewPreset(t)))
                .on_submit(edit(Edit::SavePreset)),
            btn("Save Scene", edit(Edit::SavePreset), true),
        ]
        .spacing(8),
        check(app.scene_include_fx)
            .label("Include Input & Output FX (EQ, Comp, Limiter, Denoise)")
            .on_toggle(|v| edit(Edit::SceneIncludeFx(v))),
        row![
            text("Auto-switch trigger:").size(12).color(muted_color()),
            trigger_picker,
        ]
        .spacing(8)
        .align_y(Vertical::Center),
    ]
    .spacing(8);

    if app.scene_trigger_kind == 2 {
        save_col = save_col.push(
            text_input("obs64.exe", &app.scene_trigger_exe)
                .on_input(|t| edit(Edit::SceneTriggerExe(t))),
        );
    }

    let mut default_choices: Vec<(Option<String>, String)> = vec![(None, "None".into())];
    for p in &cfg.presets {
        default_choices.push((Some(p.name.clone()), p.name.clone()));
    }
    let default_row = row(default_choices.into_iter().map(|(val, lbl)| {
        let active = cfg.default_scene == val;
        btn(lbl, edit(Edit::DefaultScene(val)), active)
    }))
    .spacing(6);

    let auto_col = column![
        check(cfg.auto_switch_scenes)
            .label("Auto-switch scenes when a matching trigger app or game starts")
            .on_toggle(|v| edit(Edit::SceneAutoSwitch(v))),
        row![
            text("Fallback / default scene:").size(12).color(muted_color()),
            default_row,
        ]
        .spacing(8)
        .align_y(Vertical::Center),
    ]
    .spacing(8);

    let body = column![
        error_line(app),
        card("Saved Scenes", list),
        btn("Import scene …", edit(Edit::ImportPreset), false),
        card("Save Current State as Scene", save_col),
        card("Auto-Switch", auto_col),
        hint("Scenes save faders, mutes, output masters, and optionally all Input & Output FX."),
    ]
    .spacing(10);
    frame("Scenes & Presets".into(), 600.0, false, body.into(), no_footer())
}

fn soundboard(app: &App) -> Element<'_, Message> {
    let mut list = column![].spacing(8);
    for (i, s) in app.sounds.iter().enumerate() {
        list = list.push(
            row![
                button(
                    text(s.name.clone())
                        .size(14)
                        .color(look_text(Look::Primary))
                )
                .width(Length::Fill)
                .padding([8, 14])
                .on_press(edit(Edit::SoundPlay(i)))
                .style(flat(Look::Primary)),
                btn("Entfernen", edit(Edit::SoundRemove(i)), false),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
        );
    }
    let body = column![
        error_line(app),
        row![
            btn("Sounds hinzufügen …", edit(Edit::SoundAdd), false),
            btn("Alle stoppen", edit(Edit::SoundStop), false),
        ]
        .spacing(8),
        if app.sounds.is_empty() {
            hint("Noch keine Sounds. Füge WAV- oder MP3-Dateien hinzu.")
        } else {
            list.into()
        },
        hint(
            "Ein Klick spielt den Sound auf dem Streifen „Soundboard“. Dort stellst du Lautstärke und Ausgänge ein."
        ),
    ]
    .spacing(10);
    frame("Soundboard".into(), 520.0, false, body.into(), no_footer())
}

/// The first steps: what a new user does to hear something.
fn help() -> Element<'static, Message> {
    let step = |n: u8, title: &'static str, body: &'static str| -> Element<'static, Message> {
        row![
            text(format!("{n}")).size(22).color(signal()).width(28),
            column![
                text(title).size(15).font(BOLD).color(text_color()),
                hint(body),
            ]
            .spacing(3)
            .width(Length::Fill),
        ]
        .spacing(10)
        .into()
    };
    let body = column![
        hint("Faderust mischt den Ton von Geräten und Programmen auf deine Ausgänge. So kommst du in einer Minute zum ersten Ton."),
        card(
            "Erste Schritte",
            column![
                step(1, "Ausgang wählen", "Mit „+ Ausgang“ deine Kopfhörer oder Lautsprecher aussuchen."),
                step(2, "Eingang hinzufügen", "„+ Eingang“ nimmt ein Mikrofon oder ein anderes Gerät auf den Streifen."),
                step(3, "Programme einschalten", "„+ Programm“ öffnet die Liste. Der Schalter „Über Faderust“ leitet den Ton eines Programms über Faderust. Dafür braucht es das Faderust Kabel (Einstellungen → Verbindungen)."),
                step(4, "Mischen", "Fader ziehen oder das Mausrad benutzen. M schaltet stumm, A1 bis A3 wählen den Ausgang. Streifen lassen sich am Kopf verschieben."),
                step(5, "Merken", "Presets speichern deine Einstellung. Unter Design änderst du Farben und Aussehen."),
            ]
            .spacing(14),
        ),
        card(
            "Wenn etwas nicht klappt",
            column![
                hint("Kein Ton von einem Programm: Schalter „Über Faderust“ prüfen und das Programm einmal neu abspielen."),
                hint("Bluetooth-Kopfhörer: im Freisprechmodus belegt Windows das Gerät. Dann Ausgang freigeben oder Anrufe auf ein anderes Gerät legen."),
                hint("Probleme melden: Einstellungen → System → Debug-Modus einschalten, dann liegt ein Protokoll und ein Selbsttest bereit, den du in ein Issue auf GitHub kopierst."),
            ]
            .spacing(8),
        ),
    ]
    .spacing(12);
    frame(
        "Erste Schritte".into(),
        640.0,
        false,
        body.into(),
        row![
            space().width(Length::Fill),
            btn("Los geht’s", close(), true)
        ]
        .into(),
    )
}

fn windows(app: &App) -> Element<'_, Message> {
    let mut body = column![error_line(app)].spacing(10);
    match &app.win {
        None => body = body.push(hint("Lade …")),
        Some(w) if !w.supported => {
            body = body.push(hint(
                "Die Windows-Soundeinstellungen gibt es nur unter Windows.",
            ))
        }
        Some(w) => {
            for (title, list) in [("Wiedergabe", &w.playback), ("Aufnahme", &w.recording)] {
                body = body.push(h3(title));
                let choices: Vec<Choice> = list
                    .iter()
                    .map(|e| Choice {
                        id: e.id.clone(),
                        label: device_label(&e.name),
                    })
                    .collect();
                let pick = |label: &'static str, comm: bool| {
                    let current = list
                        .iter()
                        .find(|e| {
                            if comm {
                                e.is_default_communications
                            } else {
                                e.is_default
                            }
                        })
                        .and_then(|e| choices.iter().find(|c| c.id == e.id).cloned());
                    row![
                        container(text(label).size(13).color(text_color())).width(130),
                        pick_list(choices.clone(), current, move |c| edit(Edit::WinDefault(
                            c.id, comm
                        )))
                        .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(Vertical::Center)
                };
                body = body
                    .push(pick("Standardgerät", false))
                    .push(pick("Für Anrufe", true));
                for e in list {
                    let id = e.id.clone();
                    let badge = if e.is_default {
                        "  Standard"
                    } else if e.is_default_communications {
                        "  Anrufe"
                    } else {
                        ""
                    };
                    let mute_id = id.clone();
                    let muted = e.muted;
                    body = body.push(
                        row![
                            container(
                                text(format!("{}{badge}", device_label(&e.name)))
                                    .size(13)
                                    .color(text_color())
                            )
                            .width(230),
                            slider(0.0..=100.0, e.volume * 100.0, move |v| edit(
                                Edit::WinVolume(id.clone(), v)
                            )),
                            container(
                                text(format!("{} %", (e.volume * 100.0).round()))
                                    .font(MONO)
                                    .size(13)
                                    .color(text_color())
                            )
                            .width(54)
                            .align_right(Length::Fill),
                            button(text(if muted { "Stumm" } else { "Laut" }).size(12).color(
                                look_text(if muted { Look::Danger } else { Look::Secondary })
                            ))
                            .padding([4, 8])
                            .width(64)
                            .on_press(edit(Edit::WinMute(mute_id, !muted)))
                            .style(flat(if muted {
                                Look::Danger
                            } else {
                                Look::Secondary
                            })),
                        ]
                        .spacing(10)
                        .align_y(Vertical::Center),
                    );
                }
            }
            body = body.push(hint(
                "Faderust nimmt Geräte direkt ab. Der Windows-Standard bestimmt nur, wohin Programme ohne eigene Zuordnung spielen und welches Mikrofon sie nutzen.",
            ));
        }
    }
    frame(
        "Windows-Sound".into(),
        700.0,
        false,
        body.into(),
        row![btn("Aktualisieren", edit(Edit::Refresh), false),]
            .spacing(8)
            .into(),
    )
}

/// The appearance page: a few clear choices, everything else under
/// "Anpassen".
fn appearance(app: &App) -> Element<'_, Message> {
    let swatch = |hex: &'static str, on: bool, msg: Message| {
        let c = hex_color(hex);
        button(space())
            .width(28)
            .height(28)
            .style(move |_, _| button::Style {
                background: Some(Background::Color(c)),
                border: Border {
                    color: if on { text_color() } else { border() },
                    width: if on { 3.0 } else { 1.0 },
                    radius: 14.0.into(),
                },
                ..button::Style::default()
            })
            .on_press(msg)
    };
    let accent_now = app.accent();
    let signal_now = app.signal();
    let mode_now = app.mode();
    let accents = ACCENTS.iter().fold(row![].spacing(8), |r, (_, _, hex)| {
        r.push(swatch(
            hex,
            accent_now.eq_ignore_ascii_case(hex),
            edit(Edit::Accent((*hex).into())),
        ))
    });
    let signals = SIGNALS.iter().fold(row![].spacing(8), |r, (_, _, hex)| {
        r.push(swatch(
            hex,
            signal_now.eq_ignore_ascii_case(hex),
            edit(Edit::Signal((*hex).into())),
        ))
    });
    let _lang_now = app.lang();
    let accent_card = card(
        "Akzentfarbe",
        column![
            accents,
            custom_color(
                app.accent_input
                    .clone()
                    .unwrap_or_else(|| accent_now.clone()),
                Target::Accent,
                app.picker,
                |t| edit(Edit::AccentHex(t)),
            ),
        ]
        .spacing(10),
    );
    let signal_card = card(
        "Signalfarbe",
        column![
            signals,
            custom_color(
                app.signal_input
                    .clone()
                    .unwrap_or_else(|| signal_now.clone()),
                Target::Signal,
                app.picker,
                |t| edit(Edit::SignalHex(t)),
            ),
        ]
        .spacing(10),
    );
    let lcd_now = app.lcd_hex();
    let lcd_custom = !app.prefs.lcd_color.is_empty();
    let lcd_swatches = LCD_COLORS.iter().fold(row![].spacing(8), |r, (_, _, hex)| {
        r.push(swatch(
            hex,
            lcd_custom && lcd_now.eq_ignore_ascii_case(hex),
            edit(Edit::Lcd((*hex).into())),
        ))
    });
    let lcd_card = card(
        "Display-Farbe",
        column![
            lcd_swatches,
            custom_color(
                app.lcd_input.clone().unwrap_or_else(|| lcd_now.clone()),
                Target::Lcd,
                app.picker,
                |t| edit(Edit::LcdHex(t)),
            ),
        ]
        .spacing(10),
    );
    let looks = [
        ("", "Standard"),
        ("flat", "Flach"),
        ("glow", "Leuchtend"),
        ("pill", "Pille"),
        ("neon", "Neon"),
        ("hardware", "Hardware"),
        ("tile", "Kachel"),
    ];
    let button_card = card(
        "Knopf-Look",
        column![
            segmented(
                looks[..4]
                    .iter()
                    .map(|(k, n)| (
                        (*n).into(),
                        app.prefs.button_look == *k,
                        edit(Edit::ButtonLook(k))
                    ))
                    .collect()
            ),
            segmented(
                looks[4..]
                    .iter()
                    .map(|(k, n)| (
                        (*n).into(),
                        app.prefs.button_look == *k,
                        edit(Edit::ButtonLook(k))
                    ))
                    .collect()
            ),
        ]
        .spacing(8),
    );
    let parts_card = card(
        "Farben einzeln",
        crate::style::Part::ALL
            .iter()
            .fold(column![].spacing(12), |col, &x| {
                let set = app.prefs.part_colors.get(x.key()).cloned();
                let shown = match &app.part_input {
                    Some((p, t)) if *p == x => t.clone(),
                    _ => set.clone().unwrap_or_default(),
                };
                let custom = set.is_some();
                col.push(
                    column![
                        row![
                            text(tr(x.label())).size(13).font(BOLD),
                            space().width(Length::Fill),
                            if custom {
                                btn(tr("Standard"), edit(Edit::PartHex(x, String::new())), false)
                            } else {
                                text(tr("Standard")).size(12).color(muted_color()).into()
                            },
                        ]
                        .align_y(Vertical::Center),
                        custom_color(
                            if shown.is_empty() {
                                app.part_default(x)
                            } else {
                                shown
                            },
                            Target::Part(x),
                            app.picker,
                            move |t| edit(Edit::PartHex(x, t)),
                        ),
                    ]
                    .spacing(6),
                )
            }),
    );
    let edge_card = card(
        "Grüner Rand bei Signal",
        opts(vec![
            opt(
                "Ausgänge",
                "Der Streifen leuchtet grün, solange Ton durchläuft.",
                !app.prefs.output_edge_off,
                |v| edit(Edit::OutputEdge(v)),
            ),
            opt(
                "Geräte",
                "Wie bei den Ausgängen, für Mikrofone und andere Geräte.",
                !app.prefs.device_edge_off,
                |v| edit(Edit::DeviceEdge(v)),
            ),
            opt(
                "Programme",
                "Wie bei den Ausgängen, für Programme.",
                !app.prefs.program_edge_off,
                |v| edit(Edit::ProgramEdge(v)),
            ),
        ]),
    );
    let cap = if app.prefs.grip_cap {
        2
    } else {
        u8::from(app.prefs.cap_square)
    };
    let cap_btn = |n: u8, label: &str| (label.to_string(), cap == n, edit(Edit::CapShape(n)));
    let cap_row = column![
        hint("Form der Fader-Kappe"),
        segmented(vec![
            cap_btn(0, "Rund"),
            cap_btn(1, "Eckig"),
            cap_btn(2, "Griff"),
        ]),
    ]
    .spacing(6);
    let fader_card = card(
        "Fader",
        opts(vec![
            cap_row.into(),
            opt(
                "Skala am Fader",
                "Zahlen in dB neben der Bahn.",
                !app.prefs.scale_off,
                |v| edit(Edit::Scale(v)),
            ),
            opt(
                "Wert in der Kappe",
                "Die aktuelle dB-Zahl steht auf der Fader-Kappe.",
                !app.prefs.cap_value_off,
                |v| edit(Edit::CapValue(v)),
            ),
            opt(
                "Nullstrich am Fader",
                "Eine Linie markiert 0 dB.",
                app.prefs.zero_mark,
                |v| edit(Edit::ZeroMark(v)),
            ),
            opt(
                "Leuchten am Fader",
                "Die Bahn leuchtet bis zur Kappe.",
                !app.prefs.glow_off,
                |v| edit(Edit::Glow(v)),
            ),
            opt(
                "Kappe in Akzentfarbe",
                "Die Kappe nimmt die Akzentfarbe an.",
                app.prefs.accent_cap,
                |v| edit(Edit::AccentCap(v)),
            ),
            opt(
                "Schmale Bahn",
                "Dünnere Führungsschiene.",
                app.prefs.thin_track,
                |v| edit(Edit::ThinTrack(v)),
            ),
            opt(
                "Wert im Display",
                "Die dB-Zahl unter dem Fader steht in einem eigenen Display.",
                app.prefs.readout_display,
                |v| edit(Edit::ReadoutDisplay(v)),
            ),
        ]),
    );
    let form = if app.prefs.meter_line {
        4
    } else if app.prefs.meter_look == 2 {
        3
    } else if app.prefs.meter_look == 1 {
        2
    } else if app.prefs.meter_segments {
        1
    } else {
        0
    };
    let form_btn = |n: u8, label: &str| (label.to_string(), form == n, edit(Edit::MeterForm(n)));
    let meter_card = card(
        "Pegel",
        column![
            hint("Form der Pegelanzeige am Fader"),
            segmented(vec![
                form_btn(0, "Balken"),
                form_btn(1, "Segmente"),
                form_btn(2, "Punkte"),
            ]),
            segmented(vec![form_btn(3, "Blöcke"), form_btn(4, "Linie")]),
        ]
        .spacing(10),
    );
    let both_card = card(
        "Pegel in Pult und Matrix",
        opts(vec![
            opt(
                "Pegel einfarbig",
                "Ohne Farbverlauf von Grün nach Rot.",
                app.prefs.one_color,
                |v| edit(Edit::OneColor(v)),
            ),
            opt(
                "Spitzenwert-Marke",
                "Eine Marke hält kurz den höchsten Pegel.",
                !app.prefs.peak_off,
                |v| edit(Edit::PeakMark(v)),
            ),
        ]),
    );
    let matrix_card = card(
        "Matrix",
        opts(vec![opt(
            "Pegelbalken in der Matrix",
            "Ein dünner Pegelbalken unter jeder Zeile.",
            !app.prefs.matrix_meters_off,
            |v| edit(Edit::MatrixMeters(v)),
        )]),
    );
    let matrix_fx_card = card(
        "Effekte",
        opts(vec![opt(
            "Drehregler mit LED-Kranz",
            "Die Regler der Effekte sind Drehknöpfe statt Schieber.",
            app.prefs.knobs,
            |v| edit(Edit::Knobs(v)),
        )]),
    );
    let space_save_card = card(
        "Platz sparen",
        opts(vec![
            opt(
                "dB-Zahl unter dem Fader ausblenden",
                "Der Wert steht schon in der Kappe, die Zeile wird frei.",
                app.prefs.hide_readout,
                |v| edit(Edit::HideReadout(v)),
            ),
            opt(
                "Mute, Effekte und Echo in einer Reihe",
                "Drei kleine Tasten nebeneinander statt untereinander.",
                app.prefs.button_row,
                |v| edit(Edit::ButtonRow(v)),
            ),
            opt(
                "Schmale Ausgänge und Geräte",
                "So schmal wie die Programme: mehr Programme auf einmal sichtbar.",
                app.prefs.slim_strips,
                |v| edit(Edit::SlimStrips(v)),
            ),
        ]),
    );
    let head_card = card(
        "Streifen und Leiste",
        opts(vec![
            opt(
                "Streifenkopf mit Symbol",
                "Symbol und Farbe des Programms oben am Streifen.",
                app.prefs.strip_head,
                |v| edit(Edit::StripHead(v)),
            ),
            opt(
                "Pegelverlauf im Kopf (30 s)",
                "Eine kleine Kurve zeigt die letzten 30 Sekunden.",
                app.prefs.strip_history,
                |v| edit(Edit::StripHistory(v)),
            ),
            opt(
                "Echo-Taste auf jedem Streifen",
                "Schaltet den Echo-Effekt direkt am Streifen.",
                app.prefs.echo_button,
                |v| edit(Edit::EchoButton(v)),
            ),
            opt(
                "Eigene Farbe pro Streifen",
                "Jeder Streifen bekommt seinen eigenen Farbton.",
                app.prefs.strip_colors,
                |v| edit(Edit::StripColors(v)),
            ),
            opt(
                "Streifen als erhabene Platten",
                "Die Streifen wirken wie Platten mit Schatten.",
                app.prefs.relief,
                |v| edit(Edit::Relief(v)),
            ),
        ]),
    );
    let designs = [
        ("dark", "Dunkel"),
        ("light", "Hell"),
        ("system", "Wie Windows"),
        ("carbon", "Carbon"),
        ("github", "GitHub-Dunkel"),
        ("midnight", "Mitternacht"),
        ("sunset", "Sonnenuntergang"),
        ("terminal", "Terminal-Grün"),
        ("neon", "Neon-Pult"),
        ("paper", "Papier"),
        ("opencode", "OpenCode TUI"),
        ("opencode-light", "OpenCode Cream"),
    ];
    // The basic three, unless all are asked for or another one is in use.
    let basic = designs[..3].iter().any(|(k, _)| *k == mode_now);
    let all = app.all_designs || !basic;
    let shown = if all { &designs[..] } else { &designs[..3] };
    let tiles = shown.chunks(4).fold(column![].spacing(10), |col, four| {
        let mut line = row![].spacing(10);
        for &(key, name) in four {
            line = line.push(design_tile(
                key,
                name,
                mode_now == key,
                &accent_now,
                &signal_now,
            ));
        }
        for _ in four.len()..4 {
            line = line.push(space().width(Length::Fixed(TILE_W)));
        }
        col.push(line)
    });
    let density = app.prefs.density.unwrap_or(1);
    let space_card = card(
        "Dichte",
        column![
            hint("Abstand der Streifen"),
            segmented(vec![
                ("Kompakt".into(), density == 0, edit(Edit::Density(0))),
                ("Normal".into(), density == 1, edit(Edit::Density(1))),
                ("Luftig".into(), density == 2, edit(Edit::Density(2))),
            ]),
        ]
        .spacing(8),
    );
    let profile_rows = app
        .prefs
        .profiles
        .keys()
        .fold(column![].spacing(6), |col, name| {
            col.push(
                row![
                    button(
                        text(name.clone())
                            .size(13)
                            .color(look_text(Look::Secondary))
                    )
                    .width(Length::Fill)
                    .padding([6, 12])
                    .on_press(edit(Edit::ProfileLoad(name.clone())))
                    .style(flat(Look::Secondary)),
                    button(
                        text("✕")
                            .size(12)
                            .color(look_text(Look::Secondary))
                            .center()
                    )
                    .width(28)
                    .padding([6, 0])
                    .on_press(edit(Edit::ProfileDelete(name.clone())))
                    .style(flat(Look::Secondary)),
                ]
                .spacing(6),
            )
        });
    let mut save = text_input("Name", &app.profile_name)
        .on_input(|t| edit(Edit::ProfileName(t)))
        .width(Length::Fill);
    if !app.profile_name.trim().is_empty() {
        save = save.on_submit(edit(Edit::ProfileSave));
    }
    let reset: Element<'_, Message> = if app.reset_armed {
        row![
            btn("Wirklich zurücksetzen", edit(Edit::ResetDesign), true),
            btn("Abbrechen", edit(Edit::ResetAsk(false)), false),
        ]
        .spacing(8)
        .into()
    } else {
        btn(
            "Standard-Design wiederherstellen",
            edit(Edit::ResetAsk(true)),
            false,
        )
    };
    let profile_card = card(
        "Profile",
        column![
            hint("Speichert das ganze Design unter einem Namen. Ein Klick lädt es wieder."),
            profile_rows,
            row![
                save,
                if app.profile_name.trim().is_empty() {
                    Element::from(text(tr("Speichern")).size(13).color(muted_color()))
                } else {
                    btn(tr("Speichern"), edit(Edit::ProfileSave), true)
                },
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            reset,
        ]
        .spacing(8),
    );
    let preview_card = card(
        "Vorschau",
        column![
            container(app.preview()).center_x(Length::Fill),
            hint("Zeigt jede Änderung sofort: Probier die Schalter einfach aus."),
        ]
        .spacing(8),
    );
    if app.design_tab == 0 {
        let styles = ["Schlicht", "Studio", "Kompakt"].iter().zip(0u8..).fold(
            row![].spacing(10),
            |r, (name, n)| {
                let mut with = app.prefs.clone();
                with.apply_style(n);
                let on = with.design_json() == app.prefs.design_json();
                r.push(style_tile(n, name, on))
            },
        );
        let more: Element<'_, Message> = if basic {
            link(
                if all { "Weniger" } else { "Weitere ›" },
                edit(Edit::AllDesigns(!all)),
            )
        } else {
            space().height(0).into()
        };
        let colors = ACCENTS.iter().fold(row![].spacing(10), |r, (_, _, hex)| {
            r.push(swatch(
                hex,
                accent_now.eq_ignore_ascii_case(hex),
                edit(Edit::Accent((*hex).into())),
            ))
        });
        return column![
            section_title("Design"),
            tiles,
            more,
            space().height(8),
            section_title("Stil"),
            styles,
            space().height(8),
            section_title("Farbe"),
            colors,
            space().height(8),
            line(),
            setting_row(
                "Ansicht",
                segmented(vec![
                    (
                        "Pult".into(),
                        matches!(app.view, crate::View::Desk),
                        Message::SetView(crate::View::Desk),
                    ),
                    (
                        "Matrix".into(),
                        matches!(app.view, crate::View::Matrix),
                        Message::SetView(crate::View::Matrix),
                    ),
                ]),
            ),
            line(),
            setting_row("Anpassen", btn("Öffnen ›", edit(Edit::DesignTab(1)), false)),
        ]
        .spacing(10)
        .max_width(620)
        .into();
    }
    let tab = app.design_tab;
    let tabs = segmented(vec![
        ("Pult".into(), tab == 1, edit(Edit::DesignTab(1))),
        ("Matrix".into(), tab == 2, edit(Edit::DesignTab(2))),
        ("Farben".into(), tab == 3, edit(Edit::DesignTab(3))),
        ("Mehr".into(), tab == 4, edit(Edit::DesignTab(4))),
    ]);
    // One column of cards beside the preview.
    let content: Element<'_, Message> = match tab {
        1 => column![
            space_save_card,
            head_card,
            edge_card,
            fader_card,
            meter_card
        ],
        2 => column![matrix_card, matrix_fx_card],
        3 => column![accent_card, signal_card, lcd_card, parts_card],
        _ => column![button_card, space_card, both_card, profile_card],
    }
    .spacing(12)
    .into();
    column![
        link("‹ Aussehen", edit(Edit::DesignTab(0))),
        row![
            container(preview_card).width(Length::Fixed(490.0)),
            column![tabs, content].spacing(12).width(Length::Fill),
        ]
        .spacing(12)
        .align_y(Vertical::Top),
    ]
    .spacing(10)
    .into()
}

/// Width of a design or style picture.
const TILE_W: f32 = 116.0;

fn section_title(label: &str) -> Element<'static, Message> {
    text(label.to_string())
        .size(14)
        .font(BOLD)
        .color(text_color())
        .into()
}

/// A thin rule between two settings.
fn line() -> Element<'static, Message> {
    container(space().height(1))
        .width(Length::Fill)
        .style(|_| container::Style {
            background: Some(Background::Color(mix(border(), panel(), 0.5))),
            ..container::Style::default()
        })
        .into()
}

fn setting_row<'a>(label: &str, control: Element<'a, Message>) -> Element<'a, Message> {
    row![
        text(label.to_string()).size(14).color(text_color()),
        space().width(Length::Fill),
        control,
    ]
    .align_y(Vertical::Center)
    .into()
}

/// A quiet text button.
fn link(label: &str, msg: Message) -> Element<'static, Message> {
    button(text(label.to_string()).size(13).color(accent_light()))
        .padding([4, 0])
        .on_press(msg)
        .style(|_, _| button::Style::default())
        .into()
}

/// One style as a small sketch of its strips, with its name.
fn style_tile(n: u8, name: &'static str, on: bool) -> Element<'static, Message> {
    let (width, gap) = match n {
        0 => (3.0, 14.0),
        1 => (12.0, 6.0),
        _ => (7.0, 3.0),
    };
    let strips = (0..4).fold(row![].spacing(gap), |r, _| {
        r.push(
            container(space().width(width).height(30.0)).style(|_| container::Style {
                background: Some(Background::Color(muted_color())),
                border: Border {
                    radius: 2.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            }),
        )
    });
    tile(
        container(strips).center_x(Length::Fill).center_y(38).into(),
        name,
        on,
        edit(Edit::Style(n)),
    )
}

/// The frame the design and style pictures share.
fn tile(
    picture: Element<'static, Message>,
    name: &'static str,
    on: bool,
    msg: Message,
) -> Element<'static, Message> {
    button(
        column![
            picture,
            text(name)
                .size(11)
                .color(text_color())
                .center()
                .width(Length::Fill),
        ]
        .spacing(4),
    )
    .width(Length::Fixed(TILE_W))
    .padding(4)
    .on_press(msg)
    .style(move |_, status| button::Style {
        background: Some(Background::Color(panel_2())),
        text_color: text_color(),
        border: Border {
            color: if on {
                crate::style::accent()
            } else if matches!(status, button::Status::Hovered) {
                accent_light()
            } else {
                border()
            },
            width: if on { 2.0 } else { 1.0 },
            radius: 6.0.into(),
        },
        ..button::Style::default()
    })
    .into()
}

pub fn tip<'a>(
    content: impl Into<Element<'a, Message>>,
    tip: impl Into<String>,
) -> Element<'a, Message> {
    iced::widget::tooltip(
        content,
        container(text(tip.into()).size(12).color(text_color()))
            .padding(6)
            .style(|_| container::Style {
                background: Some(Background::Color(panel_2())),
                border: Border {
                    color: border(),
                    width: 1.0,
                    radius: 3.0.into(),
                },
                ..container::Style::default()
            }),
        iced::widget::tooltip::Position::Bottom,
    )
    .into()
}

/// One design as a small picture of its own colours, with its name.
fn design_tile(
    mode: &'static str,
    name: &'static str,
    on: bool,
    accent: &str,
    signal: &str,
) -> Element<'static, Message> {
    let block = |w: f32, h: f32, c: Color| {
        container(space().width(w).height(h)).style(move |_| container::Style {
            background: Some(Background::Color(c)),
            border: Border {
                radius: 2.0.into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
    };
    // "Like Windows" shows both sides it can take.
    let sides: &[&str] = if mode == "system" {
        &["dark", "light"]
    } else {
        std::slice::from_ref(&mode)
    };
    let picture = sides.iter().fold(row![], |r, side| {
        let c = crate::style::design_colors(side, accent, signal);
        let fader = |h: f32| {
            column![block(12.0, 4.0, c.text), block(4.0, h, c.accent)]
                .spacing(1)
                .align_x(Horizontal::Center)
        };
        let faders = row![
            fader(14.0),
            fader(22.0),
            fader(9.0),
            block(5.0, 24.0, c.signal)
        ]
        .spacing(6)
        .align_y(Vertical::Bottom);
        r.push(
            container(faders)
                .center_x(Length::Fill)
                .height(38)
                .align_y(Vertical::Bottom)
                .padding(iced::Padding::ZERO.bottom(5))
                .style(move |_| container::Style {
                    background: Some(Background::Color(c.bg)),
                    ..container::Style::default()
                }),
        )
    });
    tile(row![picture].into(), name, on, edit(Edit::Mode(mode)))
}

/// Any colour: a picker (opened by the swatch) and a field for #rrggbb.
fn custom_color(
    value: String,
    target: Target,
    picker: Option<(Target, (f32, f32, f32))>,
    on_input: impl Fn(String) -> Message + 'static,
) -> Element<'static, Message> {
    let valid = crate::style::parse_hex_input(&value);
    let preview = valid.as_deref().map(crate::style::hex);
    let open = picker.filter(|(t, _)| *t == target);
    let swatch = button(space())
        .width(34)
        .height(28)
        .padding(0)
        .on_press(edit(Edit::Picker(target)))
        .style(move |_, status| button::Style {
            background: Some(Background::Color(preview.unwrap_or(Color::TRANSPARENT))),
            border: Border {
                color: if open.is_some() || matches!(status, button::Status::Hovered) {
                    accent_light()
                } else if preview.is_some() {
                    border()
                } else {
                    danger()
                },
                width: 2.0,
                radius: 6.0.into(),
            },
            ..button::Style::default()
        });
    let head = row![
        text("Eigene Farbe").size(13).color(muted_color()),
        swatch,
        text_input("#rrggbb", &value).on_input(on_input).width(84),
        btn(
            if open.is_some() {
                "Schließen"
            } else {
                "Wähler"
            },
            edit(Edit::Picker(target)),
            false
        ),
    ]
    .spacing(8)
    .align_y(Vertical::Center);
    match open {
        Some((_, hsv)) => column![
            head,
            iced::widget::canvas(crate::picker::Picker { hsv, target })
                .width(crate::picker::W)
                .height(crate::picker::H),
        ]
        .spacing(10)
        .into(),
        None => head.into(),
    }
}

fn hex_color(h: &str) -> Color {
    crate::style::hex(h)
}

fn deck_section(app: &App) -> Element<'_, Message> {
    let Some(deck) = &app.deck else {
        return hint("Lade …");
    };
    let Some(bundled) = &deck.bundled else {
        return hint("Dieses Faderust enthält kein Stream-Deck-Plugin.");
    };
    let label = if deck.refused {
        "Das Plugin ist zu alt und darf sich nicht mehr verbinden. Bitte aktualisieren:".to_string()
    } else if !deck.connected {
        "Stream Deck nicht verbunden. Plugin einrichten oder neu installieren:".to_string()
    } else if deck.update {
        format!(
            "Plugin {} → {bundled} {}",
            deck.installed.as_deref().unwrap_or("(alt)"),
            tr("verfügbar")
        )
    } else {
        format!(
            "Plugin {} {}",
            deck.installed.as_deref().unwrap_or(""),
            tr("ist aktuell")
        )
    };
    let action = if deck.connected && !deck.update {
        None
    } else if deck.connected || deck.refused {
        Some("Plugin aktualisieren")
    } else {
        Some("Plugin installieren")
    };
    let mut r = row![hint(label), space().width(Length::Fill)]
        .spacing(8)
        .align_y(Vertical::Center);
    if let Some(a) = action {
        r = r.push(btn(a, edit(Edit::InstallDeck), false));
    }
    column![r, error_text(&app.deck_error)].spacing(6).into()
}

fn error_text(e: &str) -> Element<'static, Message> {
    if e.is_empty() {
        space().height(0).into()
    } else {
        text(e.to_string()).size(13).color(danger()).into()
    }
}

fn log(app: &App) -> Element<'_, Message> {
    // As high as the window allows, so the buttons never fall off the bottom.
    let log_height = app
        .size_keep
        .map_or(480.0, |s| (s.height - 360.0).clamp(140.0, 520.0));
    let empty = match &app.log_text {
        None => Some("Lade …"),
        Some(t) if t.trim().is_empty() => Some("Noch nichts protokolliert."),
        Some(_) => None,
    };
    let view: Element<'_, Message> = match empty {
        Some(t) => text(t).size(12).color(muted_color()).into(),
        None => iced::widget::text_editor(&app.log_view)
            .on_action(Message::LogAction)
            .size(12)
            .height(log_height)
            .padding(10)
            .style(|_, _| iced::widget::text_editor::Style {
                background: Background::Color(bg()),
                border: Border {
                    color: border(),
                    width: 1.0,
                    radius: 3.0.into(),
                },
                placeholder: muted_color(),
                value: text_color(),
                selection: Color { a: 0.4, ..accent() },
            })
            .into(),
    };
    let body = column![
        hint("Was Faderust zuletzt gemeldet hat. Gezeigt sind die letzten 150 Zeilen; Text lässt sich markieren und mit Strg+C kopieren. „Kopieren“ legt die gezeigten Zeilen in die Zwischenablage, „Alles kopieren“ die ganze Datei. Bei einem Fehler bitte in ein Issue einfügen."),
        row![
            btn("Aktualisieren", edit(Edit::Refresh), false),
            btn("Kopieren", edit(Edit::CopyLog), false),
            btn("Alles kopieren", edit(Edit::CopyLogAll), false),
            btn("Ordner öffnen", edit(Edit::OpenLogFolder), false),
        ]
        .spacing(8),
        view,
    ]
    .spacing(10);
    frame("Protokoll".into(), 900.0, false, body.into(), no_footer())
}

fn selftest(app: &App) -> Element<'_, Message> {
    use faderust_core::selftest::Status;
    let mut body = column![
        error_line(app),
        hint("Prüft Geräte, Puffer, Fernsteuerung und Plugin. Der Bericht lässt sich in ein Issue kopieren."),
    ]
    .spacing(10);
    match &app.checks {
        None => body = body.push(hint("Prüfe …")),
        Some(checks) => {
            let problems = checks
                .iter()
                .filter(|c| matches!(c.status, Status::Warn | Status::Fail))
                .count();
            body = body.push(
                text(if problems == 0 {
                    "Alles in Ordnung".to_string()
                } else {
                    format!("{problems} {}", tr("Punkte brauchen einen Blick"))
                })
                .size(15)
                .color(if problems == 0 { signal() } else { amber() }),
            );
            for c in checks {
                let (mark, color) = match c.status {
                    Status::Ok => ("✓", signal()),
                    Status::Warn => ("!", amber()),
                    Status::Fail => ("✕", danger()),
                    Status::Info => ("i", muted_color()),
                };
                body = body.push(
                    row![
                        container(text(mark).size(14).font(BOLD).color(color)).width(20),
                        column![
                            text(c.title.clone())
                                .size(13)
                                .font(BOLD)
                                .color(text_color()),
                            text(c.detail.clone()).size(12).color(muted_color()),
                        ]
                        .spacing(2),
                    ]
                    .spacing(8),
                );
            }
        }
    }
    frame(
        "Selbsttest".into(),
        700.0,
        false,
        body.into(),
        row![
            btn("Nochmal prüfen", edit(Edit::Refresh), false),
            btn("Bericht kopieren", edit(Edit::CopyChecks), false),
        ]
        .spacing(8)
        .into(),
    )
}

fn settings(app: &App) -> Element<'_, Message> {
    let Some(draft) = &app.draft else {
        return frame(
            "Einstellungen".into(),
            720.0,
            true,
            hint("Lade …"),
            no_footer(),
        );
    };
    let device_choices = |list: &[faderust_core::Device], current: &str| -> (Vec<Choice>, Choice) {
        let mut choices: Vec<Choice> = list
            .iter()
            .map(|d| Choice {
                id: d.name.clone(),
                label: device_label(&d.name),
            })
            .collect();
        let lower = current.to_lowercase();
        let selected = list
            .iter()
            .find(|d| d.id == current)
            .or_else(|| list.iter().find(|d| d.name.to_lowercase().contains(&lower)))
            .map(|d| Choice {
                id: d.name.clone(),
                label: device_label(&d.name),
            })
            .unwrap_or(Choice {
                id: current.to_string(),
                label: device_label(current),
            });
        // A configured device that is unplugged right now stays selectable.
        if !choices.contains(&selected) {
            choices.insert(0, selected.clone());
        }
        (choices, selected)
    };
    let arrow = |label: &'static str, msg: Option<Message>| {
        let b = button(text(label).size(13).color(text_color()))
            .padding([4, 8])
            .style(flat(Look::Secondary));
        match msg {
            Some(m) => b.on_press(m),
            None => b,
        }
    };
    let program = |d: &str| d.starts_with("app:");
    let last_dev = draft.inputs.iter().rposition(|i| !program(&i.device));
    let first_dev = draft.inputs.iter().position(|i| !program(&i.device));
    let mut inputs = column![].spacing(8);
    for (i, input) in draft.inputs.iter().enumerate() {
        if program(&input.device) {
            continue;
        }
        let (choices, current) = device_choices(&app.devs.inputs, &input.device);
        let prev = draft.inputs[..i].iter().rposition(|x| !program(&x.device));
        let next = draft.inputs[i + 1..]
            .iter()
            .position(|x| !program(&x.device))
            .map(|p| p + i + 1);
        inputs = inputs.push(
            column![
                row![
                    text_input("Name", &input.label)
                        .on_input(move |t| edit(Edit::InLabel(i, t)))
                        .width(Length::Fill),
                    arrow(
                        "↑",
                        (first_dev != Some(i)).then(|| edit(Edit::InMove(
                            i,
                            prev.map_or(0, |p| p as isize - i as isize)
                        )))
                    ),
                    arrow(
                        "↓",
                        (last_dev != Some(i)).then(|| edit(Edit::InMove(
                            i,
                            next.map_or(0, |n| n as isize - i as isize)
                        )))
                    ),
                    btn("✕", edit(Edit::InRemove(i)), false),
                ]
                .spacing(8)
                .align_y(Vertical::Center),
                pick_list(choices, Some(current), move |c| edit(Edit::InDevice(
                    i, c.id
                )))
                .width(Length::Fill),
            ]
            .spacing(6),
        );
    }
    let mut outputs = column![].spacing(8);
    let n_out = draft.outputs.len();
    for (o, output) in draft.outputs.iter().enumerate() {
        let (choices, current) = device_choices(&app.devs.outputs, &output.device);
        let release = RELEASE
            .iter()
            .find(|(s, _)| *s == output.release_secs)
            .copied()
            .unwrap_or((output.release_secs, "Other"));
        outputs = outputs.push(
            column![
                row![
                    text_input("Name", &output.label)
                        .on_input(move |t| edit(Edit::OutLabel(o, t)))
                        .width(Length::Fill),
                    arrow("←", (o > 0).then(|| edit(Edit::OutMove(o, -1)))),
                    arrow("→", (o + 1 < n_out).then(|| edit(Edit::OutMove(o, 1)))),
                    btn("✕", edit(Edit::OutRemove(o)), false),
                ]
                .spacing(8)
                .align_y(Vertical::Center),
                pick_list(choices, Some(current), move |c| edit(Edit::OutDevice(
                    o, c.id
                )))
                .width(Length::Fill),
                row![
                    text("Buffer (ms)").size(12).color(muted_color()),
                    text_input("ms", &output.buffer_ms.to_string())
                        .on_input(move |t| edit(Edit::OutBuffer(o, t)))
                        .width(64),
                    space().width(8),
                    pick_list(
                        RELEASE.iter().map(|(_, n)| *n).collect::<Vec<_>>(),
                        Some(release.1),
                        move |n| edit(Edit::OutRelease(
                            o,
                            RELEASE
                                .iter()
                                .find(|(_, x)| *x == n)
                                .map_or(30, |(s, _)| *s)
                        ))
                    )
                    .width(Length::Fill),
                ]
                .spacing(8)
                .align_y(Vertical::Center),
                check(output.exclusive)
                    .label("Exclusive (WASAPI)")
                    .on_toggle(move |v| edit(Edit::OutExclusive(o, v))),
            ]
            .spacing(6),
        );
    }
    let cable_section: Element<'_, Message> = match &app.usb {
        None => hint("Lade …"),
        Some(u) if !u.supported => hint("Das Faderust Kabel gibt es nur unter Windows."),
        Some(u) => {
            let mut col = column![hint(
                "Virtuelle Kabel für Programm-Mikro und Programme, die du nicht über die Boxen hören willst. Faderust stellt sie selbst als USB-Soundgerät bereit, ohne zusätzliche Treiber-Apps. Einmalige Einrichtung, dafür sind Administratorrechte nötig.",
            )]
            .spacing(10);
            if !u.installed {
                col = col.push(btn(
                    if app.usb_busy {
                        "Richte ein …"
                    } else {
                        "Faderust Kabel einrichten"
                    },
                    edit(Edit::UsbSetup),
                    true,
                ));
            } else {
                let cables = draft.resolved_cables();
                let profiles = [
                    faderust_core::config::CableProfile::LowLatency,
                    faderust_core::config::CableProfile::Balanced,
                    faderust_core::config::CableProfile::HiRes,
                    faderust_core::config::CableProfile::Custom,
                ];
                let resamplers = [
                    faderust_core::config::ResamplerQuality::Fast,
                    faderust_core::config::ResamplerQuality::Standard,
                    faderust_core::config::ResamplerQuality::HqSinc,
                ];
                let top_row = check(u.running)
                    .label(tr("Faderust Kabel verwenden"))
                    .on_toggle(|v| edit(Edit::UsbEnable(v)));
                col = col.push(top_row);

                let mut primary_row = row![btn(
                    if app.usb_busy {
                        "Applying …"
                    } else {
                        "Apply Cables"
                    },
                    edit(Edit::CableApply),
                    true,
                )]
                .spacing(8)
                .align_y(Vertical::Center);
                if cables.len() < 8 {
                    primary_row = primary_row.push(btn("+ Cable", edit(Edit::CableAdd), false));
                }
                col = col.push(primary_row);

                let maint_row = row![
                    btn(
                        if app.usb_busy {
                            "Arbeite …"
                        } else {
                            "Reparieren"
                        },
                        edit(Edit::UsbRepair),
                        false,
                    ),
                    btn("Entfernen", edit(Edit::UsbRemove), false),
                ]
                .spacing(8)
                .align_y(Vertical::Center);
                col = col.push(maint_row);

                col = col.push(hint(
                    "UAC2 High-Speed (32-bit, 44.1–384 kHz). Names are prefixed with 'Faderust '; click Apply Cables after editing.",
                ));

                for (i, cable) in cables.iter().enumerate() {
                    let attached = u.attached.get(i).copied().unwrap_or(false);
                    let rate = u.rates.get(i).copied().unwrap_or(48_000);
                    let rate_label = if rate % 1000 == 0 {
                        format!("{} kHz", rate / 1000)
                    } else {
                        format!("{:.1} kHz", rate as f32 / 1000.0)
                    };
                    let status_text = if !u.running {
                        "off".to_string()
                    } else if attached {
                        format!("● {rate_label}")
                    } else {
                        "connecting …".to_string()
                    };

                    let mut name_row = row![
                        text_input("Faderust Cable", &cable.name)
                            .on_input(move |s| edit(Edit::CableName(i, s)))
                            .width(Length::Fill),
                        text(status_text)
                            .size(12)
                            .color(if attached { accent() } else { muted_color() }),
                    ]
                    .spacing(8)
                    .align_y(Vertical::Center);
                    if cables.len() > 1 {
                        name_row = name_row.push(btn("×", edit(Edit::CableRemove(i)), false));
                    }

                    let profile_row = row![
                        pick_list(profiles, Some(cable.profile), move |p| {
                            edit(Edit::CableProfile(i, p))
                        })
                        .width(Length::Fill),
                        check(cable.direct_mode)
                            .label("Direct")
                            .on_toggle(move |v| edit(Edit::CableDirect(i, v))),
                    ]
                    .spacing(10)
                    .align_y(Vertical::Center);

                    let mut item = column![name_row, profile_row].spacing(6);

                    if cable.profile == faderust_core::config::CableProfile::Custom {
                        let buf = cable.buffer_ms.unwrap_or(10);
                        let res = cable
                            .resampler
                            .unwrap_or(faderust_core::config::ResamplerQuality::Standard);
                        item = item.push(
                            row![
                                pick_list([4u16, 8, 10, 15, 20, 30, 40], Some(buf), move |ms| {
                                    edit(Edit::CableBufferMs(i, ms))
                                })
                                .width(Length::Fixed(72.0)),
                                text("ms").size(12).color(muted_color()),
                                pick_list(resamplers, Some(res), move |q| {
                                    edit(Edit::CableResampler(i, q))
                                })
                                .width(Length::Fill),
                            ]
                            .spacing(6)
                            .align_y(Vertical::Center),
                        );
                    }
                    let item_box = container(item)
                        .padding(8)
                        .width(Length::Fill)
                        .style(|_| container::Style {
                            background: Some(Background::Color(panel_2())),
                            border: Border {
                                color: border(),
                                width: 1.0,
                                radius: 6.0.into(),
                            },
                            ..container::Style::default()
                        });
                    col = col.push(item_box);
                }
            }
            col.into()
        }
    };
    let audio_quality_card = card(
        "Audio Quality",
        column![
            check(draft.hq_drift)
                .label("HQ Drift Resampling (256-tap Sinc)")
                .on_toggle(|v| edit(Edit::HqDrift(v))),
            hint("Uses full Sinc resampling even when input and output sample rates match, eliminating the ~-1.4 dB roll-off at 18 kHz under clock drift (uses slightly more CPU)."),
        ]
        .spacing(8),
    );
    let mobile_card = {
        let m = app.mobile.as_ref();
        let running = m.is_some_and(|s| s.running);
        let mut body = column![
            check(running)
                .label("Enable LAN Mobile Remote (Android / iOS)")
                .on_toggle(|v| edit(Edit::MobileToggle(v))),
            hint("Control volume, mute, A1/A2 routing, FX, and presets from your phone over Wi-Fi. Uses 0% CPU and 0 RAM when disabled."),
        ]
        .spacing(8);
        if let Some(s) = m {
            if s.running {
                let qr_widget = crate::qr::view(&s.qr_url, 152.0);
                let clients_label = if s.clients == 1 {
                    "1 device connected".to_string()
                } else {
                    format!("{} devices connected", s.clients)
                };
                body = body.push(
                    row![
                        qr_widget,
                        column![
                            text(s.url.clone()).size(13).color(text_color()),
                            text(clients_label).size(12).color(muted_color()),
                            row![
                                btn("Copy URL", edit(Edit::MobileCopyUrl), false),
                                btn("Regenerate Token", edit(Edit::MobileRegen), false),
                            ]
                            .spacing(8),
                            hint("Scan with your phone camera, then choose 'Add to Home Screen' for fullscreen app mode."),
                        ]
                        .spacing(8)
                        .width(Length::Fill),
                    ]
                    .spacing(12)
                    .align_y(Vertical::Center),
                );
            }
        }
        card("Mobile Remote", body)
    };
    let debug_card = {
        let mut c = column![
            check(app.prefs.debug)
                .label(tr("Messungen, Selbsttest und Protokoll einschalten"))
                .on_toggle(|v| edit(Edit::Debug(v))),
            hint("Aus spart Leistung: dann laufen keine Messungen (CPU je Thread, Kabel, Zeiten) und es werden keine Zeilen dafür geschrieben."),
        ]
        .spacing(8);
        if app.prefs.debug {
            c = c.push(
                row![
                    hint("Prüft Geräte, Puffer, Fernsteuerung und Plugin."),
                    space().width(Length::Fill),
                    btn("Starten", Message::Open(Some(Dialog::Selftest)), false),
                    btn("Protokoll", Message::Open(Some(Dialog::Log)), false),
                ]
                .spacing(8)
                .align_y(Vertical::Center),
            );
        }
        card("Debug-Modus", c)
    };
    let test_card = {
        let build = faderust_core::update::own_build();
        let mine = if build.is_empty() {
            format!(
                "{} {}",
                tr("Dieses Faderust ist ein Release:"),
                env!("CARGO_PKG_VERSION")
            )
        } else {
            let name = faderust_core::update::own_name();
            let label = if name.is_empty() {
                build.to_string()
            } else {
                format!("{name} ({build})")
            };
            format!("{} {}", tr("Dieses Faderust ist ein Test-Build:"), label)
        };
        let mut c = column![
            check(app.prefs.test_channel)
                .label(tr("Testversionen: Updates auch von Test-Builds"))
                .on_toggle(|v| edit(Edit::TestChannel(v))),
            hint("Ein Test-Build ist der Stand von main vor dem Release. Er entsteht nach jedem Merge automatisch in GitHub (Actions, „Test build“). Faderust sucht alle 30 min im Hintergrund und lädt den neuesten schon herunter, mit „Jetzt suchen“ sofort."),
            hint(mine),
        ]
        .spacing(8);
        if app.prefs.test_channel {
            let latest = app.test_builds.iter().find(|b| b.tag == "main");
            c = c.push(match latest {
                Some(b) => hint(format!("{} {}", tr("Neueste Testversion:"), b)),
                None => hint("Noch keine Testversion geladen: „Jetzt suchen“ fragt nach."),
            });
            let found = match &app.update {
                Some(u) => format!("{} {}", tr("Gefunden:"), u.label()),
                None => tr("Kein neueres Build gefunden.").to_string(),
            };
            let mut line = row![hint(found), space().width(Length::Fill)]
                .spacing(8)
                .align_y(Vertical::Center);
            if app.update.is_some() && !app.updating {
                line = line.push(btn("Installieren", Message::InstallUpdate, true));
            }
            c = c.push(line.push(btn("Jetzt suchen", Message::CheckTest, false)));
        }
        card("Testversionen", c)
    };
    let start_card = card(
        "Start und Tray",
        opts(vec![
            opt(
                "Einblendung bei Stream Deck",
                "Kurze Anzeige am Bildschirmrand, wenn du am Stream Deck drehst.",
                !app.prefs.osd_off,
                |v| edit(Edit::Osd(v)),
            ),
            opt(
                "Mit Windows starten",
                "Faderust startet beim Anmelden im Tray, ohne Fenster.",
                app.autostart,
                |v| edit(Edit::Autostart(v)),
            ),
            opt(
                "Kleiner Mixer neben der Taskbar",
                "Ein Klick auf das Tray-Symbol öffnet einen kleinen Mixer.",
                app.prefs.tray_popup,
                |v| edit(Edit::TrayPopup(v)),
            ),
            opt(
                "Soundboard",
                "Zeigt das Soundboard oben in der Leiste.",
                app.prefs.soundboard,
                |v| edit(Edit::Soundboard(v)),
            ),
            opt(
                "Keep meters live when unfocused (5 FPS)",
                "Update meters slowly when unfocused on a second monitor. Off = 0% GPU when unfocused.",
                app.prefs.unfocused_live_meters,
                |v| edit(Edit::UnfocusedLiveMeters(v)),
            ),
        ]),
    );
    let hide = HIDE_AFTER
        .iter()
        .map(|h| {
            (
                h.to_string(),
                app.hide_after == *h,
                edit(Edit::HideAfter(h)),
            )
        })
        .collect();
    let hide_card = card(
        "Stille Programme ausblenden",
        column![
            segmented(hide),
            hint("„Beendete“ blendet nur Programme aus, die geschlossen sind. Stille, aber geöffnete bleiben sichtbar."),
        ]
        .spacing(8),
    );
    let help_card = card(
        "Hilfe",
        column![
            hint("Die ersten Schritte noch einmal anzeigen."),
            btn("Erste Schritte", Message::Open(Some(Dialog::Help)), false),
        ]
        .spacing(8),
    );
    let tab = app.devices_tab;
    let pages = [
        (0u8, "Audio"),
        (3, "Aussehen"),
        (1, "Verbindungen"),
        (2, "System"),
    ];
    let sidebar = pages
        .iter()
        .fold(column![].spacing(4), |c, &(n, name)| {
            let on = tab == n;
            c.push(
                button(
                    text(name)
                        .size(14)
                        .color(if on { text_color() } else { muted_color() }),
                )
                .width(Length::Fill)
                .padding([8, 14])
                .on_press(edit(Edit::DevicesTab(n)))
                .style(move |_, status| button::Style {
                    background: (on || matches!(status, button::Status::Hovered))
                        .then(|| Background::Color(panel_2())),
                    text_color: text_color(),
                    border: Border {
                        radius: 7.0.into(),
                        ..Border::default()
                    },
                    ..button::Style::default()
                }),
            )
        })
        .width(if app.dialog_w < 820.0 { 136 } else { 164 });
    let content: Element<'_, Message> = match tab {
        1 => row![
            cards(
                1,
                vec![
                    card("Faderust Kabel", cable_section),
                    card("Stream Deck", deck_section(app)),
                ]
            ),
            cards(
                1,
                vec![
                    card("Programm-Mikro", mic_section(app)),
                    card("Ton von anderem Rechner", net_section(app)),
                ]
            ),
        ]
        .spacing(12)
        .align_y(Vertical::Top)
        .into(),
        2 => row![
            cards(1, vec![start_card, hide_card, help_card]),
            cards(1, vec![audio_quality_card, mobile_card, test_card, debug_card]),
        ]
        .spacing(12)
        .align_y(Vertical::Top)
        .into(),
        3 => appearance(app),
        _ => row![cards(
            3,
            vec![
                card(
                    "Eingänge",
                    column![inputs, btn("+ Eingang", edit(Edit::InAdd), false)].spacing(10),
                ),
                card(
                    "Ausgänge",
                    column![outputs, btn("+ Ausgang", edit(Edit::OutAdd), false)].spacing(10),
                ),
            ]
        ),]
        .into(),
    };
    let body = column![
        error_line(app),
        row![sidebar, content].spacing(24).align_y(Vertical::Top),
    ]
    .spacing(12);
    frame(
        "Einstellungen".into(),
        1180.0,
        true,
        body.into(),
        hint("Änderungen werden automatisch gespeichert."),
    )
}

/// "Programm-Mikro": an output on a virtual cable, so Discord, Teams & co.
/// get Faderust's microphone mix by recording the cable's other end.
/// Pairing with senders on other computers (the network input).
fn net_section(app: &App) -> Element<'_, Message> {
    use faderust_core::net::pair;
    let mut col = column![hint(
        "Ton von einem anderen Rechner im Heimnetz (Linux, Mac, Windows) als Eingang. Auf dem anderen Rechner läuft faderust-send; es findet diesen PC selbst. Gekoppelt wird einmal mit einem Code, danach nimmt Faderust nur noch Ton von gekoppelten Geräten an. Der Ton wird verschlüsselt, der Code wird per SPAKE2 geprüft.",
    )]
    .spacing(10);
    match pair::pairing() {
        Some((code, left)) => {
            col = col
                .push(
                    text(format!("{} {}", &code[..3], &code[3..]))
                        .size(34)
                        .font(BOLD)
                        .color(signal()),
                )
                .push(hint(format!(
                    "{} {left} s. {}",
                    tr("Gibt diesen Code in faderust-send ein, noch"),
                    tr("Fünf falsche Eingaben beenden das Koppeln.")
                )))
                .push(btn("Koppeln beenden", edit(Edit::NetPairStop), false));
        }
        None => {
            col = col.push(btn("Koppeln starten", edit(Edit::NetPair), true));
        }
    }
    if !app.net_error.is_empty() {
        col = col.push(
            text(app.net_error.clone())
                .size(12)
                .color(Color::from_rgb(1.0, 0.45, 0.35)),
        );
    }
    let paired = pair::paired();
    if paired.is_empty() {
        col = col.push(hint("Noch kein Gerät gekoppelt."));
    } else {
        for (token, name) in paired {
            col = col.push(
                row![
                    text(name).size(13).color(text_color()),
                    space().width(Length::Fill),
                    btn("Pause / Weiter", edit(Edit::NetMedia(token.clone())), false),
                    btn("Entfernen", edit(Edit::NetUnpair(token)), false),
                ]
                .spacing(8)
                .align_y(Vertical::Center),
            );
        }
    }
    col.into()
}

fn mic_section(app: &App) -> Element<'_, Message> {
    if let Some(device) = &app.mic_device {
        return column![
            text(tr("Programm-Mikro angelegt."))
                .size(13)
                .font(BOLD)
                .color(signal()),
            hint(format!(
                "{} {}. {}",
                tr("Wähle in Discord, Teams usw. als Mikrofon"),
                device_label(device),
                tr("Die Spalte „Programm-Mikro“ bestimmt, was dort ankommt.")
            )),
            check(app.mic_default)
                .label(tr("Als Windows-Mikrofon für Anrufe setzen"))
                .on_toggle(|v| edit(Edit::MicDefault(v))),
        ]
        .spacing(6)
        .into();
    }
    if app.mic_cable().is_some() {
        return row![
            btn("+ Programm-Mikro", edit(Edit::MicAdd), false),
            hint("Ausgang auf einem virtuellen Kabel, den Programme als Mikrofon nutzen"),
        ]
        .spacing(10)
        .align_y(Vertical::Center)
        .into();
    }
    hint(if app.has_cable() {
        "Für ein Programm-Mikro (Discord, Teams …) braucht es ein freies virtuelles Kabel. Alle Kabel sind schon belegt: erhöhe die Anzahl unter „Faderust Kabel“."
    } else {
        "Für ein Programm-Mikro (Discord, Teams …) braucht es ein virtuelles Kabel."
    })
}
