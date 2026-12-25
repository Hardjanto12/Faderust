//! Colours and sizes, taken from the web UI's app.css. The colours follow the
//! user's theme (light or dark, accent, signal), so they are functions that
//! read the current palette.

use std::sync::RwLock;

use iced::{Color, Font};

pub const ACCENTS: [(&str, &str, &str); 9] = [
    ("Orange", "Orange", DEFAULT_ACCENT),
    ("Kupfer", "Copper", "#d9834f"),
    ("Bernstein", "Amber", "#e0a43a"),
    ("Rot", "Red", "#e0605a"),
    ("Magenta", "Magenta", "#d9609e"),
    ("Violett", "Violet", "#9b7ce8"),
    ("Blau", "Blue", "#4f9bd9"),
    ("Grün", "Green", "#5fb56a"),
    ("Silber", "Silver", "#a7b0ba"),
];

/// Colours offered for the LCD display; any other works through the picker.
pub const LCD_COLORS: [(&str, &str, &str); 7] = [
    ("Türkis", "Teal", "#58e6d0"),
    ("Grün", "Green", "#6fe06a"),
    ("Bernstein", "Amber", "#ffb12e"),
    ("Orange", "Orange", "#ff8a1f"),
    ("Rot", "Red", "#ff5a4f"),
    ("Blau", "Blue", "#5aa9ff"),
    ("Weiß", "White", "#e8eaec"),
];

pub const SIGNALS: [(&str, &str, &str); 5] = [
    ("Grün", "Green", "#5ccf6a"),
    ("Türkis", "Teal", "#3fc8b4"),
    ("Blau", "Blue", "#4fb3e8"),
    ("Gelb", "Yellow", "#e6d04a"),
    ("Weiß", "White", "#d8dde3"),
];

pub const DEFAULT_ACCENT: &str = "#ff8a1f";
pub const DEFAULT_SIGNAL: &str = "#5ccf6a";

#[derive(Clone, Copy)]
struct Palette {
    accent: Color,
    accent_light: Color,
    signal: Color,
    amber: Color,
    danger: Color,
    bg: Color,
    panel: Color,
    panel_2: Color,
    well: Color,
    border: Color,
    text: Color,
    muted: Color,
}

static PALETTE: RwLock<Option<Palette>> = RwLock::new(None);
static OPENCODE: RwLock<bool> = RwLock::new(false);

pub fn is_opencode() -> bool {
    OPENCODE.read().map(|v| *v).unwrap_or(false)
}

pub fn card_radius() -> f32 {
    if is_opencode() { 0.0 } else { 8.0 }
}

/// Elements whose colour can be chosen on its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Part {
    /// The lit bar of the fader.
    Bar,
    /// The fader cap.
    Cap,
    /// The level meter (one colour instead of signal/amber/red).
    Meter,
    /// The LEDs and pointer of the rotary knobs.
    Knob,
    /// The band and symbol in the strip head.
    Head,
}

impl Part {
    pub const ALL: [Part; 5] = [Part::Bar, Part::Cap, Part::Meter, Part::Knob, Part::Head];

    pub fn key(self) -> &'static str {
        match self {
            Part::Bar => "bar",
            Part::Cap => "cap",
            Part::Meter => "meter",
            Part::Knob => "knob",
            Part::Head => "head",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Part::Bar => "Fader-Bahn",
            Part::Cap => "Fader-Kappe",
            Part::Meter => "Pegelanzeige",
            Part::Knob => "Drehregler",
            Part::Head => "Streifenkopf",
        }
    }
}

static PARTS: RwLock<[Option<Color>; 5]> = RwLock::new([None; 5]);

/// Takes the chosen element colours ("#rrggbb" by key) into use.
pub fn set_parts(map: &std::collections::BTreeMap<String, String>) {
    let mut v = [None; 5];
    for (i, p) in Part::ALL.iter().enumerate() {
        v[i] = map.get(p.key()).and_then(|h| parse_hex(h));
    }
    if let Ok(mut w) = PARTS.write() {
        *w = v;
    }
}

/// The colour chosen for an element, if any.
pub fn part(p: Part) -> Option<Color> {
    let i = Part::ALL.iter().position(|x| *x == p)?;
    PARTS.read().ok().and_then(|v| v[i])
}

fn parse_hex(h: &str) -> Option<Color> {
    let h = h.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some(Color::from_rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

pub fn mix(a: Color, b: Color, t: f32) -> Color {
    Color::from_rgb(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
    )
}

/// Whether Windows prefers light apps (dark everywhere else).
fn system_light() -> bool {
    #[cfg(windows)]
    {
        let out = faderust_core::proc::hidden("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "/v",
                "AppsUseLightTheme",
            ])
            .output();
        if let Ok(o) = out {
            return String::from_utf8_lossy(&o.stdout).contains("0x1");
        }
    }
    false
}

/// Colour of the one-pixel edge around the window: clearly visible on both
/// the dark and the light design.
pub fn frame_color() -> Color {
    mix(border(), accent(), 0.35)
}

/// Sets the palette; `mode` is "dark", "light" or "system".
pub fn set_theme(mode: &str, accent: &str, signal: &str) {
    let pal = palette(mode, accent, signal);
    if let Ok(mut p) = PALETTE.write() {
        *p = Some(pal);
    }
    if let Ok(mut o) = OPENCODE.write() {
        *o = matches!(mode, "opencode" | "opencode-light");
    }
}

/// The colours a design tile shows.
#[derive(Clone, Copy)]
pub struct DesignColors {
    pub bg: Color,
    pub text: Color,
    pub accent: Color,
    pub signal: Color,
}

/// What a design would look like, without taking it into use.
pub fn design_colors(mode: &str, accent: &str, signal: &str) -> DesignColors {
    let p = palette(mode, accent, signal);
    DesignColors {
        bg: p.bg,
        text: p.text,
        accent: p.accent,
        signal: p.signal,
    }
}

fn palette(mode: &str, accent: &str, signal: &str) -> Palette {
    let light = match mode {
        "light" | "paper" | "opencode-light" => true,
        "system" => system_light(),
        // Every other design is dark, whatever Windows prefers.
        _ => false,
    };
    // A design brings its own accent unless one was chosen by hand.
    let own = match mode {
        "sunset" => Some("#ff7a45"),
        "terminal" => Some("#39ff7a"),
        "paper" => Some("#a8381a"),
        "neon" => Some("#22d3ee"),
        // Accent-hover (#0056b3) meets WCAG AA for white button text.
        "opencode" => Some("#0056b3"),
        "opencode-light" => Some("#201d1d"),
        _ => None,
    };
    let accent = match own {
        Some(a) if accent.eq_ignore_ascii_case(DEFAULT_ACCENT) => parse_hex(a),
        _ => parse_hex(accent),
    }
    .unwrap_or_else(|| parse_hex(DEFAULT_ACCENT).unwrap());
    let signal = parse_hex(signal).unwrap_or_else(|| parse_hex(DEFAULT_SIGNAL).unwrap());
    let black = Color::BLACK;
    let white = Color::WHITE;
    let mut pal = if light {
        Palette {
            accent: mix(accent, black, 0.2),
            accent_light: accent,
            signal: mix(signal, black, 0.3),
            amber: rgb(183, 134, 15),
            danger: rgb(197, 59, 59),
            bg: rgb(219, 222, 227),
            panel: rgb(241, 243, 246),
            panel_2: rgb(229, 232, 236),
            well: rgb(34, 37, 42),
            border: rgb(122, 130, 141),
            text: rgb(16, 18, 21),
            muted: rgb(58, 65, 74),
        }
    } else {
        Palette {
            accent,
            accent_light: mix(accent, white, 0.3),
            signal,
            amber: rgb(226, 177, 60),
            danger: rgb(224, 82, 75),
            bg: Color::BLACK,
            panel: Color::BLACK,
            panel_2: rgb(22, 23, 26),
            well: Color::BLACK,
            border: rgb(72, 77, 86),
            text: rgb(236, 238, 241),
            muted: rgb(169, 175, 183),
        }
    };
    // Two more dark designs: only the neutrals change, the accent stays.
    match mode {
        "carbon" => {
            pal.bg = rgb(6, 6, 7);
            pal.panel = rgb(13, 14, 16);
            pal.panel_2 = rgb(23, 24, 27);
            pal.well = rgb(3, 3, 4);
            pal.border = rgb(52, 55, 60);
            pal.text = rgb(236, 236, 236);
            pal.muted = rgb(140, 144, 151);
        }
        "midnight" => {
            pal.bg = rgb(2, 4, 10);
            pal.panel = rgb(7, 13, 24);
            pal.panel_2 = rgb(13, 22, 38);
            pal.well = rgb(2, 4, 9);
            pal.border = rgb(34, 52, 82);
            pal.text = rgb(191, 210, 240);
            pal.muted = rgb(127, 147, 181);
        }
        "github" => {
            pal.bg = rgb(13, 17, 23);
            pal.panel = rgb(22, 27, 34);
            pal.panel_2 = rgb(33, 38, 45);
            pal.well = rgb(1, 4, 9);
            pal.border = rgb(48, 54, 61);
            pal.text = rgb(230, 237, 243);
            pal.muted = rgb(139, 148, 158);
            pal.amber = rgb(210, 153, 34);
            pal.danger = rgb(248, 81, 73);
        }
        "sunset" => {
            pal.bg = rgb(22, 10, 13);
            pal.panel = rgb(36, 18, 22);
            pal.panel_2 = rgb(58, 29, 34);
            pal.well = rgb(12, 5, 7);
            pal.border = rgb(132, 66, 68);
            pal.text = rgb(255, 233, 214);
            pal.muted = rgb(196, 152, 132);
        }
        "terminal" => {
            pal.bg = rgb(2, 10, 5);
            pal.panel = rgb(4, 17, 10);
            pal.panel_2 = rgb(8, 30, 16);
            pal.well = rgb(1, 6, 3);
            pal.border = rgb(36, 120, 62);
            pal.text = rgb(185, 245, 200);
            pal.muted = rgb(96, 168, 116);
        }
        "neon" => {
            pal.bg = rgb(11, 7, 20);
            pal.panel = rgb(18, 11, 34);
            pal.panel_2 = rgb(30, 18, 58);
            pal.well = rgb(6, 3, 14);
            pal.border = rgb(88, 62, 160);
            pal.text = rgb(233, 226, 255);
            pal.muted = rgb(156, 142, 198);
        }
        "paper" => {
            pal.bg = rgb(230, 217, 190);
            pal.panel = rgb(242, 233, 211);
            pal.panel_2 = rgb(219, 204, 172);
            pal.well = rgb(62, 46, 31);
            pal.border = rgb(74, 55, 38);
            pal.text = rgb(44, 30, 19);
            pal.muted = rgb(104, 84, 60);
        }
        "opencode" => {
            pal.bg = rgb(32, 29, 29);
            pal.panel = rgb(38, 35, 35);
            pal.panel_2 = rgb(48, 44, 44);
            pal.well = rgb(24, 21, 21);
            pal.border = rgb(60, 55, 55);
            pal.text = rgb(253, 252, 252);
            pal.muted = rgb(154, 152, 152);
            pal.signal = rgb(48, 209, 88);
            pal.amber = rgb(255, 159, 10);
            pal.danger = rgb(255, 59, 48);
        }
        "opencode-light" => {
            pal.bg = rgb(248, 247, 247);
            pal.panel = rgb(253, 252, 252);
            pal.panel_2 = rgb(241, 238, 238);
            pal.well = rgb(32, 29, 29);
            pal.border = rgb(217, 212, 212);
            pal.text = rgb(32, 29, 29);
            pal.muted = rgb(100, 98, 98);
            pal.amber = rgb(153, 95, 6);
            pal.danger = rgb(215, 0, 21);
        }
        _ => {}
    }
    pal
}

fn pal() -> Palette {
    if let Ok(p) = PALETTE.read() {
        if let Some(p) = *p {
            return p;
        }
    }
    set_theme("dark", DEFAULT_ACCENT, DEFAULT_SIGNAL);
    PALETTE.read().ok().and_then(|p| *p).unwrap()
}

/// "#rrggbb" or "rrggbb" typed by the user, as "#rrggbb" in lower case.
pub fn parse_hex_input(t: &str) -> Option<String> {
    let t = t.trim().trim_start_matches('#');
    (t.len() == 6 && t.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| format!("#{}", t.to_lowercase()))
}

pub fn hex(c: &str) -> Color {
    parse_hex(c).unwrap_or(Color::WHITE)
}

pub fn accent() -> Color {
    pal().accent
}
pub fn accent_light() -> Color {
    pal().accent_light
}
pub fn signal() -> Color {
    pal().signal
}
pub fn amber() -> Color {
    pal().amber
}
pub fn danger() -> Color {
    pal().danger
}
pub fn bg() -> Color {
    pal().bg
}
pub fn panel() -> Color {
    pal().panel
}
pub fn panel_2() -> Color {
    pal().panel_2
}
/// Background of the cards in dialogs: black on dark, a step darker than the
/// dialog on light (the dark meter well would swallow their text there).
pub fn card_bg() -> Color {
    if text_color().r > 0.5 {
        well()
    } else {
        mix(panel(), border(), 0.16)
    }
}
pub fn well() -> Color {
    pal().well
}
pub fn border() -> Color {
    pal().border
}
pub fn text_color() -> Color {
    pal().text
}
/// A quiet outline for groups and cards.
pub fn hairline() -> Color {
    mix(panel(), border(), 0.5)
}
pub fn muted_color() -> Color {
    pal().muted
}

pub const STRIP_W: f32 = 128.0;
pub const PAD: f32 = 18.0;
pub const MONO: Font = Font::MONOSPACE;

pub fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgb8(r, g, b)
}

pub const BOLD: Font = Font {
    weight: iced::font::Weight::Bold,
    ..Font::DEFAULT
};

// --- widget looks -----------------------------------------------------------

use iced::widget::{button, checkbox, pick_list, text_input};
use iced::{gradient, Background, Border, Shadow, Theme};

/// Readable text on the accent colour (black on a pale accent).
pub fn on_accent() -> Color {
    let c = accent();
    let l = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    if l > 0.6 {
        Color::from_rgb(0.07, 0.08, 0.09)
    } else {
        Color::WHITE
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    /// The accent colour: the main action or an option that is on.
    Primary,
    /// A plain raised key.
    Secondary,
    /// Red: an option that is on and means "off" (mute).
    Danger,
}

pub fn vertical(top: Color, bottom: Color) -> Background {
    Background::Gradient(
        gradient::Linear::new(iced::Radians(std::f32::consts::PI))
            .add_stop(0.0, top)
            .add_stop(1.0, bottom)
            .into(),
    )
}

/// Text colour that goes with a `Look`.
pub fn look_text(look: Look) -> Color {
    match look {
        Look::Primary => on_accent(),
        Look::Secondary => text_color(),
        Look::Danger => Color::WHITE,
    }
}

/// Top colour, bottom colour and edge of a key in a given state.
fn key_colors(look: Look, status: button::Status) -> (Color, Color, Color) {
    let base = match look {
        Look::Primary => accent(),
        Look::Secondary => panel_2(),
        Look::Danger => danger(),
    };
    let lift = if text_color().r > 0.5 {
        Color::WHITE
    } else {
        Color::BLACK
    };
    match status {
        button::Status::Pressed => (
            mix(base, Color::BLACK, 0.18),
            mix(base, Color::BLACK, 0.08),
            accent(),
        ),
        button::Status::Hovered => (mix(base, lift, 0.16), mix(base, lift, 0.06), accent_light()),
        button::Status::Disabled => (mix(base, bg(), 0.5), mix(base, bg(), 0.5), border()),
        button::Status::Active => (
            mix(
                base,
                lift,
                if look == Look::Secondary { 0.14 } else { 0.09 },
            ),
            base,
            if look == Look::Secondary {
                // Clearly set off from the strip behind it in every design.
                mix(border(), text_color(), 0.4)
            } else {
                mix(base, Color::BLACK, 0.3)
            },
        ),
    }
}

static BUTTON_LOOK: RwLock<String> = RwLock::new(String::new());

/// Chooses how keys look: "", "flat", "glow", "pill", "neon", "hardware" or "tile".
pub fn set_button_look(l: &str) {
    if let Ok(mut w) = BUTTON_LOOK.write() {
        *w = l.to_string();
    }
}

/// Reshapes the standard key into the chosen look.
fn restyle(look: Look, status: button::Status, mut st: button::Style) -> button::Style {
    let kind = BUTTON_LOOK.read().map(|k| k.clone()).unwrap_or_default();
    let primary = look != Look::Secondary;
    let tone = if look == Look::Danger {
        danger()
    } else {
        accent()
    };
    let tone_l = if look == Look::Danger {
        mix(danger(), Color::WHITE, 0.3)
    } else {
        accent_light()
    };
    let (top, bottom, _) = key_colors(look, status);
    let solid = Background::Color(mix(top, bottom, 0.5));
    let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let glow = |c: Color, r: f32| Shadow {
        color: Color { a: 0.55, ..c },
        offset: iced::Vector::new(0.0, 0.0),
        blur_radius: r,
    };
    match kind.as_str() {
        "flat" => {
            st.background = Some(solid);
            st.shadow = Shadow::default();
            st.border.radius = 3.0.into();
            st.border.width = 0.0;
        }
        "glow" => {
            if primary {
                st.border.color = tone_l;
                st.border.width = 2.0;
                st.shadow = glow(tone_l, 9.0);
            } else if hot {
                st.border.color = mix(border(), tone_l, 0.5);
            }
        }
        "pill" => {
            st.border.radius = 99.0.into();
            st.border.width = 1.5;
            if primary {
                st.background = Some(Background::Color(tone));
                st.border.color = tone_l;
            } else {
                st.background = Some(Background::Color(if hot {
                    mix(panel(), tone, 0.2)
                } else {
                    Color::TRANSPARENT
                }));
                st.border.color = mix(border(), tone_l, if hot { 0.7 } else { 0.0 });
            }
            st.shadow = Shadow::default();
        }
        "neon" => {
            let c = if primary { tone_l } else { muted_color() };
            let c = if hot { tone_l } else { c };
            st.background = Some(Background::Color(mix(
                well(),
                c,
                if primary { 0.12 } else { 0.0 },
            )));
            st.border.color = c;
            st.border.width = 1.5;
            st.border.radius = 4.0.into();
            st.text_color = c;
            st.shadow = if primary || hot {
                glow(c, 10.0)
            } else {
                Shadow::default()
            };
        }
        "hardware" => {
            st.border.radius = 2.0.into();
            st.border.color = rgb(10, 11, 13);
            let down = matches!(status, button::Status::Pressed);
            st.shadow = Shadow {
                color: Color::BLACK,
                offset: iced::Vector::new(0.0, if down { 1.0 } else { 3.0 }),
                blur_radius: 0.0,
            };
        }
        "tile" => {
            st.background = Some(Background::Color(if primary {
                mix(panel_2(), tone, 0.45)
            } else if hot {
                mix(panel_2(), text_color(), 0.1)
            } else {
                panel_2()
            }));
            st.border.radius = 10.0.into();
            st.border.width = 0.0;
            st.shadow = Shadow::default();
            if primary {
                st.text_color = text_color();
            }
        }
        _ => {}
    }
    st
}

pub fn control_border() -> Color {
    if is_opencode() {
        // Meets WCAG 1.4.11 (3:1 non-text contrast) on OpenCode card/panel surfaces.
        if text_color().r > 0.5 {
            rgb(120, 114, 114)
        } else {
            rgb(138, 133, 133)
        }
    } else {
        border()
    }
}

fn control_radius(default: f32) -> f32 {
    if is_opencode() { 0.0 } else { default }
}

fn key_style(look: Look, status: button::Status, flat: bool) -> button::Style {
    if is_opencode() {
        let primary = look != Look::Secondary;
        let tone = if look == Look::Danger {
            danger()
        } else {
            accent()
        };
        let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg_color = if primary {
            if hot { mix(tone, text_color(), 0.14) } else { tone }
        } else if hot {
            mix(panel_2(), text_color(), 0.08)
        } else {
            panel_2()
        };
        let edge = if primary {
            tone
        } else if hot {
            text_color()
        } else {
            control_border()
        };
        return button::Style {
            background: Some(Background::Color(bg_color)),
            text_color: if primary { on_accent() } else { text_color() },
            border: Border {
                color: edge,
                width: 1.0,
                radius: 0.0.into(),
            },
            shadow: Shadow::default(),
            snap: true,
        };
    }
    restyle(look, status, key_style_base(look, status, flat))
}

fn key_style_base(look: Look, status: button::Status, flat: bool) -> button::Style {
    let (top, bottom, edge) = key_colors(look, status);
    button::Style {
        // Dialog rows of many keys render wrongly with gradients on some
        // graphics drivers, so those use one solid colour.
        background: Some(if flat {
            Background::Color(
                if look == Look::Secondary && status == button::Status::Active {
                    // Plain black on dark, plain white on light.
                    if text_color().r > 0.5 {
                        Color::BLACK
                    } else {
                        Color::WHITE
                    }
                } else {
                    mix(top, bottom, 0.5)
                },
            )
        } else {
            vertical(top, bottom)
        }),
        text_color: look_text(look),
        border: Border {
            color: edge,
            width: 1.0,
            radius: 5.0.into(),
        },
        shadow: Shadow {
            color: Color {
                a: if flat { 0.0 } else { 0.25 },
                ..Color::BLACK
            },
            offset: iced::Vector::new(0.0, 1.0),
            blur_radius: 2.0,
        },
        snap: true,
    }
}

/// A raised key with a soft gradient, a clear edge and hover/press states.
pub fn key(look: Look) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| key_style(look, status, false)
}

/// Like `key`, but with a solid fill and no shadow (dialogs).
pub fn flat(look: Look) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| key_style(look, status, true)
}

pub fn pick<'a, T, L, V, M>(
    options: L,
    selected: Option<V>,
    on_select: impl Fn(T) -> M + 'a,
) -> pick_list::PickList<'a, T, L, V, M>
where
    T: ToString + PartialEq + Clone + 'a,
    L: std::borrow::Borrow<[T]> + 'a,
    V: std::borrow::Borrow<T> + 'a,
    M: Clone,
{
    pick_list(options, selected, on_select)
        .style(|_, status| {
            let hot = matches!(
                status,
                pick_list::Status::Hovered | pick_list::Status::Opened { .. }
            );
            pick_list::Style {
                text_color: text_color(),
                placeholder_color: muted_color(),
                handle_color: muted_color(),
                background: Background::Color(well_light()),
                border: Border {
                    color: if hot { accent() } else { control_border() },
                    width: 1.0,
                    radius: control_radius(4.0).into(),
                },
            }
        })
        .menu_style(|_| iced::overlay::menu::Style {
            background: Background::Color(panel()),
            border: Border {
                color: accent(),
                width: 1.0,
                radius: control_radius(4.0).into(),
            },
            text_color: text_color(),
            selected_text_color: on_accent(),
            selected_background: Background::Color(accent()),
            shadow: Shadow {
                color: Color {
                    a: 0.45,
                    ..Color::BLACK
                },
                offset: iced::Vector::new(0.0, 4.0),
                blur_radius: 10.0,
            },
        })
}

/// Fields: a light recess so they read against the dialog.
pub fn well_light() -> Color {
    mix(
        panel(),
        if text_color().r > 0.5 {
            Color::WHITE
        } else {
            Color::BLACK
        },
        0.06,
    )
}

pub fn input<'a, M: Clone + 'a>(placeholder: &str, value: &str) -> text_input::TextInput<'a, M> {
    text_input(placeholder, value).style(|_, status| {
        let focused = matches!(status, text_input::Status::Focused { .. });
        let hot = focused || matches!(status, text_input::Status::Hovered);
        text_input::Style {
            background: Background::Color(well_light()),
            border: Border {
                color: if focused {
                    accent()
                } else if hot {
                    accent_light()
                } else {
                    control_border()
                },
                width: 1.0,
                radius: control_radius(4.0).into(),
            },
            icon: muted_color(),
            placeholder: muted_color(),
            value: text_color(),
            selection: Color {
                a: 0.35,
                ..accent()
            },
        }
    })
}

pub fn check<'a, M: 'a>(on: bool) -> checkbox::Checkbox<'a, M> {
    checkbox(on).style(|_, status| {
        let hot = matches!(status, checkbox::Status::Hovered { .. });
        let checked = matches!(
            status,
            checkbox::Status::Active { is_checked: true }
                | checkbox::Status::Hovered { is_checked: true }
        );
        checkbox::Style {
            background: Background::Color(if checked { accent() } else { well_light() }),
            icon_color: on_accent(),
            border: Border {
                color: if checked || hot { accent() } else { control_border() },
                width: 1.0,
                radius: control_radius(3.0).into(),
            },
            text_color: Some(text_color()),
        }
    })
}

/// A vertical scroll area whose bar is visible and keeps its distance.
pub fn scroll<'a, M: 'a>(
    content: impl Into<iced::Element<'a, M>>,
) -> iced::widget::Scrollable<'a, M> {
    use iced::widget::scrollable;
    scrollable(content)
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(8)
                .scroller_width(8)
                .margin(2),
        ))
        .style(scroll_style)
}

pub fn scroll_style(
    _: &Theme,
    status: iced::widget::scrollable::Status,
) -> iced::widget::scrollable::Style {
    use iced::widget::scrollable;
    let hot = matches!(
        status,
        scrollable::Status::Hovered {
            is_vertical_scrollbar_hovered: true,
            ..
        } | scrollable::Status::Dragged { .. }
    );
    let rail = scrollable::Rail {
        background: Some(Background::Color(mix(panel(), border(), 0.25))),
        border: Border {
            radius: 4.0.into(),
            ..Border::default()
        },
        scroller: scrollable::Scroller {
            background: Background::Color(if hot {
                accent()
            } else {
                mix(panel(), muted_color(), 0.55)
            }),
            border: Border {
                radius: 4.0.into(),
                ..Border::default()
            },
        },
    };
    scrollable::Style {
        container: iced::widget::container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: scrollable::AutoScroll {
            background: Background::Color(panel()),
            border: Border::default(),
            shadow: Shadow::default(),
            icon: text_color(),
        },
    }
}

/// Hue in degrees (0..360), saturation and value 0..1.
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> Color {
    let h = h.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    Color::from_rgb(r + m, g + m, b + m)
}

pub fn rgb_to_hsv(c: Color) -> (f32, f32, f32) {
    let max = c.r.max(c.g).max(c.b);
    let min = c.r.min(c.g).min(c.b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == c.r {
        60.0 * ((c.g - c.b) / d).rem_euclid(6.0)
    } else if max == c.g {
        60.0 * ((c.b - c.r) / d + 2.0)
    } else {
        60.0 * ((c.r - c.g) / d + 4.0)
    };
    (h, if max == 0.0 { 0.0 } else { d / max }, max)
}

/// "#rrggbb" for a colour.
pub fn to_hex(c: Color) -> String {
    let b = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b))
}
