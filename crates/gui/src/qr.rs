//! Minimal vector QR code renderer drawn on an `iced` Canvas.

use iced::widget::canvas::{self, Canvas, Geometry, Path, Program};
use iced::{mouse, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme};
use qrcode::{Color as QrColor, QrCode};

pub fn view<'a, M: 'a>(data: &str, size: f32) -> Element<'a, M> {
    let code = QrCode::new(data.as_bytes()).ok();
    Canvas::new(QrCanvas { code })
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

struct QrCanvas {
    code: Option<QrCode>,
}

impl<M> Program<M> for QrCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), Color::WHITE);
        let Some(code) = &self.code else {
            return vec![frame.into_geometry()];
        };
        let width = code.width();
        let quiet = 2usize;
        let total = (width + quiet * 2) as f32;
        let cell = (bounds.width.min(bounds.height)) / total;
        let dark = Color::from_rgb8(0x11, 0x13, 0x18);
        let colors = code.to_colors();
        for y in 0..width {
            for x in 0..width {
                if colors[y * width + x] == QrColor::Dark {
                    let px = (x + quiet) as f32 * cell;
                    let py = (y + quiet) as f32 * cell;
                    let p = Path::rectangle(Point::new(px, py), Size::new(cell + 0.35, cell + 0.35));
                    frame.fill(&p, dark);
                }
            }
        }
        vec![frame.into_geometry()]
    }
}
