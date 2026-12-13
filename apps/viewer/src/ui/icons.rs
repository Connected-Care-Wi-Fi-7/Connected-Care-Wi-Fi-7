//! Small line symbols in a shared 24-unit coordinate space. These scale with
//! Inter and use the same strokes in the legend, the plan and the alert rail.

use bevy_egui::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, vec2};

use crate::alarms::Priority;

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Signal,
    Receiver,
    Person,
    Bell,
    Clock,
    Panels,
    Layers,
    Expand,
    Restore,
    Plus,
    Minus,
    Fit,
    Check,
    More,
    Trail,
    Warning,
    Zone,
    Info,
    Pulse,
    Up,
    Down,
}

impl From<Priority> for Icon {
    fn from(priority: Priority) -> Self {
        match priority {
            Priority::High => Self::Warning,
            Priority::Medium => Self::Zone,
            Priority::Low => Self::Info,
        }
    }
}

impl Icon {
    pub(super) fn paint(self, p: &Painter, c: Pos2, size: f32, colour: Color32) {
        let k = size / 24.0;
        let at = |x, y| c + vec2(x - 12.0, y - 12.0) * k;
        let stroke = Stroke::new((1.9 * k).max(1.25), colour);
        let line = |points: &[(f32, f32)]| {
            p.add(Shape::line(
                points.iter().map(|&(x, y)| at(x, y)).collect(),
                stroke,
            ));
        };
        let dot = |x, y, r: f32| {
            p.circle_filled(at(x, y), r * k, colour);
        };
        let ring = |x, y, r: f32| {
            p.circle_stroke(at(x, y), r * k, stroke);
        };
        let outline = |left, top, right, bottom| {
            p.rect_stroke(
                Rect::from_min_max(at(left, top), at(right, bottom)),
                k * 2.0,
                stroke,
                StrokeKind::Middle,
            );
        };
        match self {
            Self::Up => line(&[(5., 15.), (12., 8.), (19., 15.)]),
            Self::Down => line(&[(5., 9.), (12., 16.), (19., 9.)]),
            Self::Signal => {
                for r in [14.0, 9.7, 5.4] {
                    let wave = (-9..=9)
                        .map(|i| {
                            let a = i as f32 * 0.096;
                            at(12.0 + r * a.sin(), 19.0 - r * a.cos())
                        })
                        .collect();
                    p.add(Shape::line(wave, stroke));
                }
                dot(12., 19., 1.7);
            }
            Self::Receiver => {
                outline(3., 13., 21., 20.);
                line(&[(7., 13.), (7., 5.)]);
                line(&[(17., 13.), (17., 5.)]);
                dot(8., 16.5, 1.1);
                dot(12., 16.5, 1.1);
            }
            Self::Person => {
                ring(12., 7.5, 4.);
                line(&[
                    (4.5, 21.),
                    (4.5, 19.),
                    (5., 17.),
                    (7., 15.),
                    (9., 14.5),
                    (15., 14.5),
                    (17., 15.),
                    (19., 17.),
                    (19.5, 19.),
                    (19.5, 21.),
                ]);
            }
            Self::Bell => {
                line(&[
                    (3., 17.),
                    (5., 14.),
                    (5.5, 9.),
                    (6., 7.),
                    (7.5, 5.),
                    (10., 3.5),
                    (14., 3.5),
                    (16.5, 5.),
                    (18., 7.),
                    (18.5, 9.),
                    (19., 14.),
                    (21., 17.),
                    (3., 17.),
                ]);
                line(&[(9.5, 19.5), (10.5, 21.), (13.5, 21.), (14.5, 19.5)]);
            }
            Self::Clock => {
                ring(12., 12., 9.);
                line(&[(12., 6.), (12., 12.), (16., 14.)]);
            }
            Self::Panels => {
                outline(2., 4., 22., 20.);
                line(&[(8., 4.), (8., 20.)]);
                line(&[(16., 4.), (16., 20.)]);
            }
            Self::Layers => {
                line(&[(12., 2.5), (22., 8.), (12., 13.5), (2., 8.), (12., 2.5)]);
                for y in [12., 16.] {
                    line(&[(2., y), (12., y + 5.5), (22., y)]);
                }
            }
            Self::Fit | Self::Expand | Self::Restore => {
                for i in [-1., 1.] {
                    for j in [-1., 1.] {
                        let (a, b) = if matches!(self, Self::Restore) {
                            (3., 9.)
                        } else {
                            (9., 3.)
                        };
                        line(&[
                            (12. + a * i, 12. + b * j),
                            (12. + a * i, 12. + a * j),
                            (12. + b * i, 12. + a * j),
                        ]);
                    }
                }
                if matches!(self, Self::Fit) {
                    ring(12., 12., 3.5);
                }
            }
            Self::Plus | Self::Minus => {
                line(&[(4., 12.), (20., 12.)]);
                if matches!(self, Self::Plus) {
                    line(&[(12., 4.), (12., 20.)]);
                }
            }
            Self::Check => line(&[(4., 12.), (9.5, 17.5), (20., 6.5)]),
            Self::More => {
                for x in [5., 12., 19.] {
                    dot(x, 12., 1.8);
                }
            }
            Self::Trail => {
                dot(3., 17., 2.);
                line(&[
                    (3., 17.),
                    (13., 17.),
                    (15., 16.),
                    (15., 13.),
                    (13., 12.),
                    (10., 12.),
                    (8., 11.),
                    (8., 8.),
                    (10., 7.),
                    (20., 7.),
                ]);
                ring(20., 7., 2.);
            }
            Self::Warning => {
                line(&[
                    (10.5, 4.),
                    (11., 3.),
                    (13., 3.),
                    (13.5, 4.),
                    (22., 18.),
                    (21., 20.),
                    (3., 20.),
                    (2., 18.),
                    (10.5, 4.),
                ]);
                line(&[(12., 8.), (12., 13.)]);
                dot(12., 16.4, 1.2);
            }
            Self::Zone => {
                line(&[
                    (9., 8.),
                    (9., 4.),
                    (21., 4.),
                    (21., 20.),
                    (9., 20.),
                    (9., 16.),
                ]);
                line(&[(2., 12.), (15., 12.)]);
                line(&[(11., 8.), (15., 12.), (11., 16.)]);
            }
            Self::Info => {
                outline(3., 3., 21., 21.);
                line(&[(12., 11.), (12., 17.)]);
                dot(12., 7.5, 1.25);
            }
            Self::Pulse => line(&[
                (1., 12.),
                (6., 12.),
                (9., 4.),
                (14., 20.),
                (17., 12.),
                (23., 12.),
            ]),
        }
    }
}
