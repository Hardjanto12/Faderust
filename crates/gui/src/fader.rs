//! Fader with scale, cap and LED meter, drawn in one canvas.

use std::time::{Duration, Instant};

use iced::alignment::{Horizontal, Vertical};
use iced::mouse;
use iced::widget::canvas::{self, Fill, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Pixels, Point, Rectangle, Renderer, Size, Theme};

use crate::scale;
use crate::style::*;
use crate::Message;

/// Which gain a fader sets.
#[derive(Debug, Clone, Copy)]
pub enum Kind {
    Input(usize),
    Master(usize),
}

/// Corner radius of the fader cap in px.
const CAP_RADIUS: f32 = 16.0;
/// The same for the square look.
const CAP_RADIUS_SQUARE: f32 = 4.0;

impl Kind {
    fn message(self, db: f32) -> Message {
        match self {
            Kind::Input(i) => Message::Level(i, db),
            Kind::Master(o) => Message::Master(o, db),
        }
    }
}

/// Colour of the meter at a height (0..1): signal, amber and clip, or the
/// signal colour alone when the block "one colour" is on.
fn band_color(one: bool, at: f32) -> Color {
    if let Some(c) = part(Part::Meter) {
        c
    } else if one || at < 0.72 {
        signal()
    } else if at < 0.80 {
        mix(signal(), amber(), 0.5)
    } else if at < 0.90 {
        amber()
    } else if at < 0.95 {
        mix(amber(), danger(), 0.5)
    } else {
        danger()
    }
}

/// The solid bands of a continuous meter, as (from, to, colour).
fn zones(one: bool) -> [(f32, f32, Color); 5] {
    [
        (0.0, 0.72, band_color(one, 0.0)),
        (0.72, 0.80, band_color(one, 0.76)),
        (0.80, 0.90, band_color(one, 0.85)),
        (0.90, 0.95, band_color(one, 0.925)),
        (0.95, 1.0, band_color(one, 1.0)),
    ]
}

/// Building blocks of the fader that the design dialog switches on and off.
#[derive(Clone, Copy)]
pub struct Parts {
    /// LED segments instead of the continuous bar.
    pub segments: bool,
    /// Peak mark on the meter.
    pub peak: bool,
    /// A line at 0 dB across the slot.
    pub zero_mark: bool,
    /// Square cap instead of a round one.
    pub square_cap: bool,
    /// Numbers and marks of the scale beside the slot.
    pub scale: bool,
    /// Glow around the accent bar.
    pub glow: bool,
    /// The meter in the signal colour only, without amber and red.
    pub one_color: bool,
    /// Cap in the accent colour instead of graphite.
    pub accent_cap: bool,
    /// The dB value in the cap.
    pub cap_value: bool,
    /// Thin track instead of the recessed slot.
    pub thin_track: bool,
    /// Slim grip cap in the accent colour, like a fader handle.
    pub grip_cap: bool,
    /// The meter as a thin line without frame.
    pub meter_line: bool,
    /// 0 bar or segments, 1 round dots, 2 wide blocks.
    pub meter_look: u8,
}

/// Fader track, scale, cap and LED meter of one strip in a single canvas.
pub struct Fader<'a> {
    pub cache: &'a canvas::Cache,
    pub db: f32,
    /// Drawn cap position (0..1), gliding towards `db`.
    pub pos: f32,
    pub muted: bool,
    pub level: f32,
    /// Peak mark of the meter (same domain as `level`).
    pub peak: f32,
    /// The level already includes this fader (an output's master).
    pub post_fader: bool,
    /// Without the scale, for the narrower program strips.
    pub narrow: bool,
    /// Scale (numbers and marks) beside the slot; off in compact mode.
    pub labels: bool,
    pub kind: Kind,
    pub parts: Parts,
    /// Colour of this strip (the accent of its bar and cap), if strips are coloured.
    pub tint: Option<Color>,
}

#[derive(Default)]
pub struct Drag {
    active: bool,
    grab: f32,
    last_click: Option<Instant>,
}

impl Fader<'_> {
    /// Width of the track; the meter lies to the right of it.
    fn hit_width(&self) -> f32 {
        if self.narrow {
            83.0 - self.shift()
        } else {
            104.0
        }
    }
    /// Without the scale the whole drawing moves left by this much.
    fn shift(&self) -> f32 {
        if self.narrow && !self.labels {
            26.0
        } else {
            0.0
        }
    }
    fn top() -> f32 {
        PAD
    }
    /// Travel of the fader inside a canvas `total` high.
    fn height(total: f32) -> f32 {
        total - 2.0 * PAD
    }
    fn pos_at(y: f32, total: f32) -> f32 {
        (1.0 - (y - Self::top()) / Self::height(total)).clamp(0.0, 1.0)
    }
    fn y_of(pos: f32, total: f32) -> f32 {
        Self::top() + (1.0 - pos) * Self::height(total)
    }
}

impl canvas::Program<Message> for Fader<'_> {
    type State = Drag;

    fn update(
        &self,
        state: &mut Drag,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        use iced::Event::Mouse;
        let pos = scale::to_pos(self.db);
        let set = |db: f32| canvas::Action::publish(self.kind.message(scale::clamp(db)));
        match event {
            Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let p = cursor.position_in(bounds)?;
                if p.x > self.hit_width() {
                    return None;
                }
                let now = Instant::now();
                if state
                    .last_click
                    .is_some_and(|t| now.duration_since(t) < Duration::from_millis(350))
                {
                    state.last_click = None;
                    return Some(set(0.0).and_capture());
                }
                state.last_click = Some(now);
                state.active = true;
                let at = Self::pos_at(p.y, bounds.height);
                let cap_half = 20.0 / Self::height(bounds.height);
                state.grab = if (at - pos).abs() <= cap_half {
                    pos - at
                } else {
                    0.0
                };
                if state.grab == 0.0 {
                    return Some(set(scale::from_pos(at)).and_capture());
                }
                Some(canvas::Action::capture())
            }
            Mouse(mouse::Event::CursorMoved { .. }) if state.active => {
                let p = cursor.position_in(bounds).or_else(|| {
                    cursor
                        .position()
                        .map(|c| Point::new(c.x - bounds.x, c.y - bounds.y))
                })?;
                Some(
                    set(scale::from_pos(
                        (Self::pos_at(p.y, bounds.height) + state.grab).clamp(0.0, 1.0),
                    ))
                    .and_capture(),
                )
            }
            Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.active => {
                state.active = false;
                Some(canvas::Action::capture())
            }
            Mouse(mouse::Event::WheelScrolled { delta }) if cursor.is_over(bounds) => {
                // One dB per notch.
                let dy = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y,
                    mouse::ScrollDelta::Pixels { y, .. } => y.signum(),
                };
                let next = if self.db <= scale::OFF {
                    if dy > 0.0 {
                        -59.0
                    } else {
                        scale::OFF
                    }
                } else {
                    self.db + dy
                };
                Some(set(next).and_capture())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &Drag,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let body = self
            .cache
            .draw(renderer, bounds.size(), |f| self.draw_body(f));
        let mut f = Frame::new(renderer, bounds.size());
        self.draw_meter(&mut f);
        vec![body, f.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &Drag,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.active
            || cursor
                .position_in(bounds)
                .is_some_and(|p| p.x <= self.hit_width())
        {
            mouse::Interaction::ResizingVertically
        } else {
            mouse::Interaction::default()
        }
    }
}

impl Fader<'_> {
    fn draw_body(&self, f: &mut Frame) {
        let acc = self.tint.unwrap_or_else(accent);
        let cap_own = part(Part::Cap);
        let capc = cap_own.unwrap_or(acc);
        let acap = self.parts.accent_cap || cap_own.is_some();
        let acc_l = cap_own
            .or(self.tint)
            .map_or_else(accent_light, |t| mix(t, Color::WHITE, 0.3));
        let total = f.height();
        let pos = self.pos;
        let cap_y = Self::y_of(pos, total);
        let off = self.db <= scale::OFF;
        let (top, h) = (Self::top(), Self::height(total));

        // Narrow: no scale, the cap and slot move left (58 px track).
        let wide = !self.narrow;
        let (sx, cx) = if wide { (53.0, 28.0) } else { (47.0, 33.0) };
        let (sx, cx) = (sx - self.shift(), cx - self.shift());
        // The scale sits left of the slot: labels end at `lx`, marks follow.
        let (lx, marks) = if wide {
            (26.0, [33.0, 51.0])
        } else {
            (21.0, [25.0, 0.0])
        };
        let slot_w = if wide { 18.0 } else { 12.0 };
        let bar_w = if wide { 10.0 } else { 6.0 };
        // A thin track keeps its centre under the cap.
        let (sx, slot_w, bar_w) = if self.parts.thin_track {
            (sx + (slot_w - 6.0) / 2.0, 6.0, 4.0)
        } else {
            (sx, slot_w, bar_w)
        };
        let bar_x = sx + (slot_w - bar_w) / 2.0;
        // Scale: numbers on the left, small marks beside the slot.
        // Fine marks every 3 dB between -24 and +24.
        for d in (-24..=24)
            .step_by(3)
            .map(|d| d as f32)
            .filter(|_| self.labels && self.parts.scale)
        {
            let y = Self::y_of(scale::to_pos(d), total);
            f.fill_rectangle(
                Point::new(marks[1] - 3.0, y - 0.5),
                Size::new(3.0, 1.0),
                mix(panel(), border(), 0.8),
            );
        }
        for (d, label) in scale::TICKS
            .iter()
            .copied()
            .filter(|_| self.labels && self.parts.scale)
        {
            let y = Self::y_of(scale::to_pos(d), total);
            let zero = d == 0.0;
            f.fill_text(Text {
                content: label.to_string(),
                position: Point::new(lx, y),
                color: if zero { text_color() } else { muted_color() },
                size: Pixels(if wide { 13.0 } else { 11.0 }),
                font: MONO,
                align_x: Horizontal::Right.into(),
                align_y: Vertical::Center,
                ..Text::default()
            });
            let mark = if zero { muted_color() } else { border() };
            let long = match (wide, zero) {
                (true, true) => 9.0,
                (true, false) => 6.0,
                (false, true) => 4.0,
                (false, false) => 3.0,
            };
            f.fill_rectangle(Point::new(marks[0], y - 0.5), Size::new(long, 1.0), mark);
            if wide {
                f.fill_rectangle(Point::new(marks[1], y - 0.5), Size::new(6.0, 1.0), mark);
            }
        }

        let oc = is_opencode();
        // Slot with a recessed look and the accent bar up to the cap.
        let slot_r = if oc { 0.0 } else { slot_w / 2.0 };
        let slot = Path::rounded_rectangle(
            Point::new(sx, top),
            Size::new(slot_w, h),
            slot_r.into(),
        );
        f.fill(
            &slot,
            Fill::from(if oc { well() } else { Color::from_rgb8(5, 5, 5) }),
        );
        f.stroke(
            &slot,
            Stroke::default()
                .with_color(if oc { border() } else { rgb(44, 47, 51) })
                .with_width(1.0),
        );
        if self.parts.zero_mark {
            let y = Self::y_of(scale::to_pos(0.0), total);
            f.fill_rectangle(
                Point::new(sx - 3.0, y - 0.5),
                Size::new(slot_w + 6.0, 1.0),
                mix(muted_color(), text_color(), 0.4),
            );
        }
        let fill_h = (total - PAD - 3.0 - cap_y).max(0.0);
        if fill_h > 0.0 {
            let (core, glow) = if self.muted {
                (rgb(100, 98, 98), None)
            } else if oc && self.tint.is_none() {
                let dark = text_color().r > 0.5;
                (if dark { rgb(0, 122, 255) } else { text_color() }, None)
            } else {
                (acc, self.parts.glow.then_some(acc))
            };
            if let Some(g) = glow {
                for (grow, alpha) in [(4.0, 0.06), (2.5, 0.10), (1.0, 0.16)] {
                    f.fill(
                        &Path::rounded_rectangle(
                            Point::new(bar_x - grow, cap_y - grow),
                            Size::new(bar_w + 2.0 * grow, fill_h + 2.0 * grow),
                            (2.0 + grow).into(),
                        ),
                        Fill::from(Color { a: alpha, ..g }),
                    );
                }
            }
            let bar_r = if oc { 0.0 } else { 2.0 };
            f.fill(
                &Path::rounded_rectangle(
                    Point::new(bar_x, cap_y),
                    Size::new(bar_w, fill_h),
                    bar_r.into(),
                ),
                Fill::from(core),
            );
        }

        if oc {
            // Flat architectural cap: solid high-contrast rectangle, no gradient or shadow.
            let cw = if wide { 44.0 } else { 36.0 };
            let ch = 14.0;
            let cx = sx + (slot_w - cw) / 2.0;
            let cy = cap_y - ch / 2.0;
            let cap_fill = if self.muted {
                muted_color()
            } else {
                text_color()
            };
            let cap = Path::rounded_rectangle(Point::new(cx, cy), Size::new(cw, ch), 2.0.into());
            f.fill(&cap, Fill::from(cap_fill));
            f.stroke(
                &cap,
                Stroke::default()
                    .with_color(well())
                    .with_width(1.0),
            );
            return;
        }

        // Cap: graphite gradient, accent edges, index line and a value window.
        let (cw0, ch0) = if wide { (68.0, 44.0) } else { (40.0, 40.0) };
        let grip = self.parts.grip_cap;
        let (cw, ch) = if grip {
            if wide {
                (48.0, 14.0)
            } else {
                (36.0, 14.0)
            }
        } else {
            (cw0, ch0)
        };
        // The cap keeps its centre when its size changes.
        let cx = cx + (cw0 - cw) / 2.0;
        let cy = cap_y - ch / 2.0;
        let win_w = if wide { 52.0 } else { 34.0 };
        let radius = if grip {
            ch / 2.0
        } else if self.parts.square_cap {
            CAP_RADIUS_SQUARE
        } else {
            CAP_RADIUS
        };
        let cap = Path::rounded_rectangle(Point::new(cx, cy), Size::new(cw, ch), radius.into());
        // The body sits 3 px in from the sides, so the accent shows as a rim
        // that follows the rounded corners.
        let inner = Path::rounded_rectangle(
            Point::new(cx + 3.0, cy),
            Size::new(cw - 6.0, ch),
            radius.into(),
        );
        for (grow, alpha) in [(6.0, 0.10), (3.0, 0.18), (1.0, 0.30)] {
            f.fill(
                &Path::rounded_rectangle(
                    Point::new(cx - grow, cy - grow + 3.0),
                    Size::new(cw + 2.0 * grow, ch + 2.0 * grow),
                    (radius + grow).into(),
                ),
                Fill::from(Color {
                    a: alpha * 0.5,
                    ..Color::BLACK
                }),
            );
        }
        let (c0, c1, c2, c3) = if (acap || grip) && !off {
            (
                mix(capc, Color::WHITE, 0.25),
                capc,
                mix(capc, Color::BLACK, 0.2),
                mix(capc, Color::BLACK, 0.1),
            )
        } else {
            (
                rgb(85, 89, 95),
                rgb(47, 51, 56),
                rgb(35, 38, 42),
                rgb(51, 55, 60),
            )
        };
        let body = canvas::gradient::Linear::new(Point::new(0.0, cy), Point::new(0.0, cy + ch))
            .add_stop(0.0, c0)
            .add_stop(0.45, c1)
            .add_stop(0.55, c2)
            .add_stop(1.0, c3);
        let edge = if off { rgb(85, 90, 97) } else { capc };
        f.fill(&cap, Fill::from(edge));
        f.fill(
            &inner,
            Fill {
                style: canvas::Style::Gradient(canvas::Gradient::Linear(body)),
                ..Fill::default()
            },
        );
        f.stroke(
            &cap,
            Stroke::default()
                .with_color(rgb(12, 13, 15))
                .with_width(1.0),
        );
        if grip {
            // A slim handle: one dark groove across the middle.
            f.fill_rectangle(
                Point::new(cx + ch / 2.0, cap_y - 0.5),
                Size::new(cw - ch, 1.0),
                Color {
                    a: 0.55,
                    ..Color::BLACK
                },
            );
            return;
        }
        let line = 2.0;
        f.fill_rectangle(
            Point::new(cx + 3.0, cap_y - line / 2.0),
            Size::new(cw - 6.0, line),
            if off { rgb(133, 139, 147) } else { acc_l },
        );
        if !self.parts.cap_value {
            return;
        }
        let win = Path::rounded_rectangle(
            Point::new(cx + cw / 2.0 - win_w / 2.0, cap_y - 10.0),
            Size::new(win_w, 20.0),
            6.0.into(),
        );
        f.fill(&win, Fill::from(rgb(11, 12, 14)));
        f.fill_text(Text {
            content: scale::format(self.db),
            position: Point::new(cx + cw / 2.0, cap_y),
            color: if off {
                muted_color()
            } else {
                rgb(241, 243, 245)
            },
            size: Pixels(13.0),
            font: MONO,
            align_x: Horizontal::Center.into(),
            align_y: Vertical::Center,
            ..Text::default()
        });
    }

    /// LED meter: 4 px on, 2 px off, signal / amber / clip like the web one.
    fn draw_meter(&self, f: &mut Frame) {
        let total = f.height();
        let (top, h) = (Self::top(), Self::height(total));
        let (mx, mw) = if self.narrow {
            (85.0, 14.0)
        } else {
            (110.0, 16.0)
        };
        let line = self.parts.meter_line;
        let (mx, mw) = if line {
            (mx + (mw - 5.0) / 2.0, 5.0)
        } else {
            (mx, mw)
        };
        let mx = mx - self.shift();
        let frame = Path::rounded_rectangle(Point::new(mx, top), Size::new(mw, h), 2.0.into());
        f.fill(&frame, Fill::from(well()));
        if !line {
            f.stroke(
                &frame,
                Stroke::default().with_color(border()).with_width(1.0),
            );
        }
        let offset = if self.post_fader {
            0.0
        } else {
            self.db.max(scale::OFF)
        };
        let frac_of = |level: f32| ((level + offset + 60.0) / 60.0).clamp(0.0, 1.0);
        let lit = if self.muted { 0.0 } else { frac_of(self.level) };
        let inner = h - 2.0;
        let base = top + h - 1.0;
        let one = self.parts.one_color;
        let band = |at: f32| band_color(one, at);
        let look = self.parts.meter_look;
        if (self.parts.segments || look > 0) && !line {
            // LED segments: 4 px lit, 2 px gap, coloured by height.
            let pitch = match look {
                1 => 9.0,
                2 => 13.0,
                _ => 6.0,
            };
            let n = (inner / pitch).floor().max(1.0) as usize;
            let seg = inner / n as f32;
            let lit_n = (lit * n as f32).round() as usize;
            let peak_n = if self.parts.peak && !self.muted && self.peak > -60.0 {
                ((frac_of(self.peak) * n as f32).round() as usize).clamp(1, n)
            } else {
                0
            };
            for k in 0..n {
                let y = base - seg * (k + 1) as f32;
                let on = k < lit_n;
                let is_peak = peak_n > 0 && k + 1 == peak_n && !on;
                let color = if on {
                    band((k as f32 + 0.5) / n as f32)
                } else if is_peak {
                    if (k as f32 + 0.5) / n as f32 > 0.95 {
                        danger()
                    } else {
                        Color::WHITE
                    }
                } else {
                    mix(well(), border(), 0.5)
                };
                if look == 1 {
                    let r = ((mw - 4.0) / 2.0).min(seg / 2.0 - 1.0).max(1.5);
                    f.fill(
                        &Path::circle(Point::new(mx + mw / 2.0, y + seg / 2.0), r),
                        Fill::from(color),
                    );
                } else if look == 2 {
                    f.fill_rectangle(
                        Point::new(mx + 1.0, y + 1.5),
                        Size::new(mw - 2.0, (seg - 3.0).max(1.0)),
                        color,
                    );
                } else {
                    f.fill_rectangle(
                        Point::new(mx + 2.0, y + 1.0),
                        Size::new(mw - 4.0, (seg - 2.0).max(1.0)),
                        color,
                    );
                }
            }
            return;
        }
        // One continuous bar; signal, amber and clip colours by height.
        // Solid bands, because gradients draw wrongly on some graphics drivers.
        for (from, to, color) in zones(one) {
            let (lo, hi) = (from.min(lit), to.min(lit));
            if hi - lo > 0.0005 {
                f.fill_rectangle(
                    Point::new(mx + 1.0, base - inner * hi),
                    Size::new(mw - 2.0, inner * (hi - lo)),
                    color,
                );
            }
        }
        if self.parts.peak && !self.muted && self.peak > -60.0 {
            let py = base - inner * frac_of(self.peak);
            f.fill_rectangle(
                Point::new(mx + 1.0, (py - 1.5).max(top + 1.0)),
                Size::new(mw - 2.0, 3.0),
                if frac_of(self.peak) > 0.95 {
                    danger()
                } else {
                    Color::WHITE
                },
            );
        }
    }
}

/// Thin horizontal level bar for the matrix: same bands as the vertical meter.
pub struct HMeter {
    /// Lit part, 0..1 (already including the fader if the level is post-fader).
    pub frac: f32,
    /// Peak mark, 0..1, if shown.
    pub peak: Option<f32>,
    pub muted: bool,
    pub segments: bool,
    pub one_color: bool,
}

impl HMeter {
    /// Fraction of the meter range for a level in dB plus the gain after it.
    pub fn frac_of(level: f32, offset: f32) -> f32 {
        ((level + offset + 60.0) / 60.0).clamp(0.0, 1.0)
    }
}

impl canvas::Program<Message> for HMeter {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut f = Frame::new(renderer, bounds.size());
        let (w, h) = (bounds.width, bounds.height);
        f.fill_rectangle(Point::ORIGIN, Size::new(w, h), well());
        let lit = if self.muted { 0.0 } else { self.frac };
        let one = self.one_color;
        let band = |at: f32| band_color(one, at);
        if self.segments {
            let n = (w / 5.0).floor().max(1.0) as usize;
            let seg = w / n as f32;
            let lit_n = (lit * n as f32).round() as usize;
            for k in 0..n {
                if k < lit_n {
                    f.fill_rectangle(
                        Point::new(seg * k as f32, 0.0),
                        Size::new((seg - 1.5).max(1.0), h),
                        band((k as f32 + 0.5) / n as f32),
                    );
                }
            }
        } else {
            for (from, to, color) in zones(one) {
                let (lo, hi) = (from.min(lit), to.min(lit));
                if hi - lo > 0.0005 {
                    f.fill_rectangle(Point::new(w * lo, 0.0), Size::new(w * (hi - lo), h), color);
                }
            }
        }
        if let (Some(p), false) = (self.peak, self.muted) {
            if p > 0.0 {
                f.fill_rectangle(
                    Point::new((w * p - 2.0).max(0.0), 0.0),
                    Size::new(2.0, h),
                    if p > 0.95 { danger() } else { Color::WHITE },
                );
            }
        }
        vec![f.into_geometry()]
    }
}
