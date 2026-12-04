use iced::mouse;
use iced::widget::canvas::{self, Canvas, Geometry, Path, Stroke};
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Size, Theme};

/// HSV color representation (`h`: `0.0..=360.0`, `s`: `0.0..=1.0`, `v`: `0.0..=1.0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

pub fn rgb_to_hsv(rgb: [u8; 3]) -> Hsv {
    let r = rgb[0] as f32 / 255.0;
    let g = rgb[1] as f32 / 255.0;
    let b = rgb[2] as f32 / 255.0;

    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let h = if delta < 1e-5 {
        0.0
    } else if (max - r).abs() < 1e-5 {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() < 1e-5 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };

    let s = if max < 1e-5 { 0.0 } else { delta / max };
    Hsv { h, s, v: max }
}

pub fn hsv_to_rgb(hsv: Hsv) -> [u8; 3] {
    let h = hsv.h.rem_euclid(360.0);
    let s = hsv.s.clamp(0.0, 1.0);
    let v = hsv.v.clamp(0.0, 1.0);

    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;

    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };

    [
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

fn hsv_to_color(hsv: Hsv) -> Color {
    let [r, g, b] = hsv_to_rgb(hsv);
    Color::from_rgb8(r, g, b)
}

#[derive(Default)]
pub struct DragState {
    dragging: bool,
}

struct SvSquareProgram<'a, M> {
    hsv: Hsv,
    cache: &'a canvas::Cache,
    on_change: Box<dyn Fn(f32, f32) -> M>,
}

impl<'a, M> canvas::Program<M> for SvSquareProgram<'a, M> {
    type State = DragState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<M>> {
        let pos = match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if cursor.is_over(bounds) {
                    state.dragging = true;
                    cursor.position_in(bounds)
                } else {
                    None
                }
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.dragging = false;
                None
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) if state.dragging => {
                cursor.position().map(|p| {
                    Point::new(
                        (p.x - bounds.x).clamp(0.0, bounds.width),
                        (p.y - bounds.y).clamp(0.0, bounds.height),
                    )
                })
            }
            _ => None,
        };

        if let Some(p) = pos {
            let s = (p.x / bounds.width).clamp(0.0, 1.0);
            let v = 1.0 - (p.y / bounds.height).clamp(0.0, 1.0);
            return Some(canvas::Action::publish((self.on_change)(s, v)).and_capture());
        }

        None
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let geom = self.cache.draw(renderer, bounds.size(), |frame| {
            // Render a crisp 40x40 grid of SV cells (cached until HSV changes).
            const STEPS: usize = 40;
            let cell_w = bounds.width / STEPS as f32;
            let cell_h = bounds.height / STEPS as f32;

            for iy in 0..STEPS {
                let v = 1.0 - (iy as f32 + 0.5) / STEPS as f32;
                for ix in 0..STEPS {
                    let s = (ix as f32 + 0.5) / STEPS as f32;
                    let color = hsv_to_color(Hsv {
                        h: self.hsv.h,
                        s,
                        v,
                    });
                    frame.fill_rectangle(
                        Point::new(ix as f32 * cell_w, iy as f32 * cell_h),
                        Size::new(cell_w + 0.75, cell_h + 0.75),
                        color,
                    );
                }
            }

            // Crosshair / selector ring
            let cx = self.hsv.s.clamp(0.0, 1.0) * bounds.width;
            let cy = (1.0 - self.hsv.v.clamp(0.0, 1.0)) * bounds.height;
            let ring_color = if self.hsv.v > 0.55 && self.hsv.s < 0.45 {
                Color::BLACK
            } else {
                Color::WHITE
            };
            frame.stroke(
                &Path::circle(Point::new(cx, cy), 6.5),
                Stroke::default().with_color(ring_color).with_width(2.0),
            );
        });

        vec![geom]
    }

    fn mouse_interaction(
        &self,
        _state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if cursor.is_over(bounds) {
            mouse::Interaction::Crosshair
        } else {
            mouse::Interaction::default()
        }
    }
}

struct HueBarProgram<'a, M> {
    hue: f32,
    cache: &'a canvas::Cache,
    on_change: Box<dyn Fn(f32) -> M>,
}

impl<'a, M> canvas::Program<M> for HueBarProgram<'a, M> {
    type State = DragState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<M>> {
        let pos = match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if cursor.is_over(bounds) {
                    state.dragging = true;
                    cursor.position_in(bounds)
                } else {
                    None
                }
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.dragging = false;
                None
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) if state.dragging => {
                cursor.position().map(|p| {
                    Point::new(
                        (p.x - bounds.x).clamp(0.0, bounds.width),
                        (p.y - bounds.y).clamp(0.0, bounds.height),
                    )
                })
            }
            _ => None,
        };

        if let Some(p) = pos {
            let hue = ((p.x / bounds.width).clamp(0.0, 1.0) * 359.9).clamp(0.0, 359.9);
            return Some(canvas::Action::publish((self.on_change)(hue)).and_capture());
        }

        None
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let geom = self.cache.draw(renderer, bounds.size(), |frame| {
            const STEPS: usize = 72;
            let step_w = bounds.width / STEPS as f32;
            for i in 0..STEPS {
                let h = (i as f32 / STEPS as f32) * 360.0;
                let color = hsv_to_color(Hsv { h, s: 1.0, v: 1.0 });
                frame.fill_rectangle(
                    Point::new(i as f32 * step_w, 0.0),
                    Size::new(step_w + 0.75, bounds.height),
                    color,
                );
            }

            let x = (self.hue.clamp(0.0, 360.0) / 360.0) * bounds.width;
            frame.stroke(
                &Path::rectangle(
                    Point::new((x - 3.0).max(0.0), 1.0),
                    Size::new(6.0, bounds.height - 2.0),
                ),
                Stroke::default().with_color(Color::WHITE).with_width(2.0),
            );
        });

        vec![geom]
    }

    fn mouse_interaction(
        &self,
        _state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if cursor.is_over(bounds) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
}

pub fn sv_square<'a, M: 'a>(
    hsv: Hsv,
    cache: &'a canvas::Cache,
    size: f32,
    on_change: impl Fn(f32, f32) -> M + 'static,
) -> Element<'a, M> {
    Canvas::new(SvSquareProgram {
        hsv,
        cache,
        on_change: Box::new(on_change),
    })
    .width(Length::Fixed(size))
    .height(Length::Fixed(size))
    .into()
}

pub fn hue_bar<'a, M: 'a>(
    hue: f32,
    cache: &'a canvas::Cache,
    width: f32,
    height: f32,
    on_change: impl Fn(f32) -> M + 'static,
) -> Element<'a, M> {
    Canvas::new(HueBarProgram {
        hue,
        cache,
        on_change: Box::new(on_change),
    })
    .width(Length::Fixed(width))
    .height(Length::Fixed(height))
    .into()
}
