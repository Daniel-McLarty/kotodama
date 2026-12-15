// SPDX-License-Identifier: MPL-2.0

use std::cell::Cell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use iced::alignment::Vertical;
use iced::widget::canvas;
use iced::widget::text::Alignment as TextAlignment;
use iced::{Color, Pixels, Point, Rectangle, Renderer, Size, Theme, mouse};

use kotodama_core::models::ResolvedTheme;

use crate::ui::Message;
use crate::ui::theme;

/// Selects how the live pitch contour horizontal time axis aligns the user's take with native audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PitchContourTimingMode {
    /// Plots unwarped `F0` frames at real elapsed time from speech onset (`t = 0`) so duration diffs remain visible.
    #[default]
    ActualTiming,
    /// Uses dynamic time warping / mora alignment to stretch the user curve onto the native timeline.
    AlignedToNative,
}

impl PitchContourTimingMode {
    /// Human-readable pill label for the pitch contour timing toggle.
    pub const fn label(self) -> &'static str {
        match self {
            Self::ActualTiming => "Actual Timing",
            Self::AlignedToNative => "Aligned to Native",
        }
    }
}

pub(crate) fn compute_semitone_bounds(
    reference: &[Option<f32>],
    user: &[Option<f32>],
) -> (f32, f32) {
    let mut min_val = f32::INFINITY;
    let mut max_val = f32::NEG_INFINITY;

    for val in reference.iter().chain(user.iter()).flatten() {
        if val.is_finite() {
            min_val = min_val.min(*val);
            max_val = max_val.max(*val);
        }
    }

    if !min_val.is_finite() || !max_val.is_finite() {
        return (-6.0, 6.0);
    }

    let min_st = (min_val - 1.0).floor().clamp(-24.0, -6.0);
    let max_st = (max_val + 1.0).ceil().clamp(6.0, 24.0);
    (min_st, max_st)
}

fn trim_shared_outer_unvoiced<'a>(
    reference: &'a [Option<f32>],
    user: &'a [Option<f32>],
) -> (&'a [Option<f32>], &'a [Option<f32>]) {
    if reference.is_empty() {
        return (reference, user);
    }

    if user.is_empty() {
        let first = reference
            .iter()
            .position(|v| v.is_some_and(f32::is_finite))
            .unwrap_or(0);
        let last = reference
            .iter()
            .rposition(|v| v.is_some_and(f32::is_finite))
            .unwrap_or(reference.len().saturating_sub(1));
        if first <= last {
            return (&reference[first..=last], user);
        }
        return (reference, user);
    }

    if reference.len() != user.len() {
        return (reference, user);
    }

    let first = (0..reference.len())
        .find(|&idx| {
            reference[idx].is_some_and(f32::is_finite) || user[idx].is_some_and(f32::is_finite)
        })
        .unwrap_or(0);
    let last = (0..reference.len())
        .rfind(|&idx| {
            reference[idx].is_some_and(f32::is_finite) || user[idx].is_some_and(f32::is_finite)
        })
        .unwrap_or(reference.len().saturating_sub(1));
    if first <= last {
        (&reference[first..=last], &user[first..=last])
    } else {
        (reference, user)
    }
}

fn trim_outer_unvoiced(contour: &[Option<f32>]) -> &[Option<f32>] {
    let Some(first) = contour.iter().position(|v| v.is_some_and(f32::is_finite)) else {
        return &[];
    };
    let Some(last) = contour.iter().rposition(|v| v.is_some_and(f32::is_finite)) else {
        return &[];
    };
    if first <= last {
        &contour[first..=last]
    } else {
        &[]
    }
}

pub(crate) fn map_contour_points_on_timeline(
    contour: &[Option<f32>],
    total_frames: usize,
    plot: Rectangle,
    min_st: f32,
    max_st: f32,
) -> Vec<Vec<Point>> {
    let span = max_st - min_st;
    if contour.is_empty()
        || plot.width <= 0.0
        || plot.height <= 0.0
        || !span.is_finite()
        || span <= 0.0
    {
        return Vec::new();
    }

    let mut segments: Vec<Vec<Point>> = Vec::new();
    let mut current: Vec<Point> = Vec::new();
    let last_idx = total_frames.max(contour.len()).saturating_sub(1);

    for (idx, value) in contour.iter().enumerate() {
        match value.filter(|v| v.is_finite()) {
            Some(st) => {
                let x = if last_idx == 0 {
                    plot.x + plot.width * 0.5
                } else {
                    plot.x + (idx as f32 / last_idx as f32) * plot.width
                };
                let norm_y = ((st - min_st) / span).clamp(0.0, 1.0);
                let y = plot.y + plot.height * (1.0 - norm_y);
                current.push(Point::new(x, y));
            }
            None => {
                if !current.is_empty() {
                    segments.push(std::mem::take(&mut current));
                }
            }
        }
    }

    if !current.is_empty() {
        segments.push(current);
    }

    segments
}

pub(crate) fn map_contour_points(
    contour: &[Option<f32>],
    plot: Rectangle,
    min_st: f32,
    max_st: f32,
) -> Vec<Vec<Point>> {
    map_contour_points_on_timeline(contour, contour.len(), plot, min_st, max_st)
}

#[derive(Default)]
pub(crate) struct PitchCanvasState {
    cache: canvas::Cache,
    last_key: Cell<u64>,
}

fn pitch_contour_cache_key(
    resolved_theme: ResolvedTheme,
    timing_mode: PitchContourTimingMode,
    reference_semitones: &[Option<f32>],
    user_semitones: &[Option<f32>],
) -> u64 {
    let mut hasher = DefaultHasher::new();
    resolved_theme.hash(&mut hasher);
    timing_mode.hash(&mut hasher);
    reference_semitones.len().hash(&mut hasher);
    for val in reference_semitones {
        val.map(f32::to_bits).hash(&mut hasher);
    }
    user_semitones.len().hash(&mut hasher);
    for val in user_semitones {
        val.map(f32::to_bits).hash(&mut hasher);
    }
    hasher.finish()
}

pub(crate) struct PitchContourProgram<'a> {
    pub reference_semitones: &'a [Option<f32>],
    pub user_semitones: &'a [Option<f32>],
    pub timing_mode: PitchContourTimingMode,
    pub resolved_theme: ResolvedTheme,
}

impl canvas::Program<Message> for PitchContourProgram<'_> {
    type State = PitchCanvasState;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let key = pitch_contour_cache_key(
            self.resolved_theme,
            self.timing_mode,
            self.reference_semitones,
            self.user_semitones,
        );
        if state.last_key.get() != key {
            state.cache.clear();
            state.last_key.set(key);
        }

        let geometry = state.cache.draw(renderer, bounds.size(), |frame| {
            let colors = theme::tokens(self.resolved_theme);
            let width = bounds.width.max(1.0);
            let height = bounds.height.max(1.0);

            let bg = canvas::Path::rounded_rectangle(
                Point::ORIGIN,
                Size::new(width, height),
                12.0.into(),
            );
            frame.fill(&bg, colors.card_muted);
            frame.stroke(
                &bg,
                canvas::Stroke::default()
                    .with_color(colors.border)
                    .with_width(1.0),
            );

            let left_pad = 44.0_f32;
            let right_pad = 16.0_f32;
            let top_pad = 16.0_f32;
            let bottom_pad = 24.0_f32;
            let plot = Rectangle {
                x: left_pad,
                y: top_pad,
                width: (width - left_pad - right_pad).max(1.0),
                height: (height - top_pad - bottom_pad).max(1.0),
            };

            let (min_st, max_st) =
                compute_semitone_bounds(self.reference_semitones, self.user_semitones);
            let span = (max_st - min_st).max(1.0);

            for &tick in &[-12.0_f32, -6.0, -3.0, 0.0, 3.0, 6.0, 12.0] {
                if tick < min_st - 0.01 || tick > max_st + 0.01 {
                    continue;
                }
                let norm_y = ((tick - min_st) / span).clamp(0.0, 1.0);
                let y = plot.y + plot.height * (1.0 - norm_y);
                let is_zero = tick.abs() < 0.01;
                let line_color = if is_zero {
                    Color::from_rgba(
                        colors.text_muted.r,
                        colors.text_muted.g,
                        colors.text_muted.b,
                        0.50,
                    )
                } else {
                    Color::from_rgba(colors.border.r, colors.border.g, colors.border.b, 0.85)
                };

                let grid_line = canvas::Path::line(
                    Point::new(plot.x, y),
                    Point::new(plot.x + plot.width, y),
                );
                frame.stroke(
                    &grid_line,
                    canvas::Stroke::default()
                        .with_color(line_color)
                        .with_width(if is_zero { 1.4 } else { 1.0 }),
                );

                let label = if tick > 0.0 {
                    format!("+{tick:.0}st")
                } else {
                    format!("{tick:.0}st")
                };
                frame.fill_text(canvas::Text {
                    content: label,
                    position: Point::new(left_pad - 8.0, y),
                    color: colors.text_muted,
                    size: Pixels(11.0),
                    align_x: TextAlignment::Right,
                    align_y: Vertical::Center,
                    ..canvas::Text::default()
                });
            }

            let (ref_segments, user_segments, timeline_frames) = match self.timing_mode {
                PitchContourTimingMode::ActualTiming => {
                    let trimmed_ref = trim_outer_unvoiced(self.reference_semitones);
                    let trimmed_user = trim_outer_unvoiced(self.user_semitones);
                    let shared_frames = trimmed_ref.len().max(trimmed_user.len());
                    (
                        map_contour_points_on_timeline(
                            trimmed_ref,
                            shared_frames,
                            plot,
                            min_st,
                            max_st,
                        ),
                        map_contour_points_on_timeline(
                            trimmed_user,
                            shared_frames,
                            plot,
                            min_st,
                            max_st,
                        ),
                        (shared_frames > 1).then_some(shared_frames),
                    )
                }
                PitchContourTimingMode::AlignedToNative => {
                    let (trimmed_ref, trimmed_user) =
                        trim_shared_outer_unvoiced(self.reference_semitones, self.user_semitones);
                    (
                        map_contour_points(trimmed_ref, plot, min_st, max_st),
                        map_contour_points(trimmed_user, plot, min_st, max_st),
                        None,
                    )
                }
            };

            if ref_segments.is_empty() && user_segments.is_empty() {
                frame.fill_text(canvas::Text {
                    content: "Play native or record a take to see the pitch curve".to_string(),
                    position: Point::new(plot.x + plot.width * 0.5, plot.y + plot.height * 0.5),
                    color: colors.text_muted,
                    size: Pixels(13.0),
                    align_x: TextAlignment::Center,
                    align_y: Vertical::Center,
                    ..canvas::Text::default()
                });
            } else {
                draw_contour_segments(frame, &ref_segments, colors.sage, 2.8);
                draw_contour_segments(frame, &user_segments, colors.coral, 3.0);
                if let Some(frames) = timeline_frames {
                    let total_secs = (frames.saturating_sub(1) as f32 * 10.0) / 1000.0;
                    let axis_y = plot.y + plot.height + 10.0;
                    frame.fill_text(canvas::Text {
                        content: "0.0s".to_string(),
                        position: Point::new(plot.x, axis_y),
                        color: colors.text_muted,
                        size: Pixels(10.0),
                        align_x: TextAlignment::Left,
                        align_y: Vertical::Center,
                        ..canvas::Text::default()
                    });
                    frame.fill_text(canvas::Text {
                        content: format!("{total_secs:.2}s"),
                        position: Point::new(plot.x + plot.width, axis_y),
                        color: colors.text_muted,
                        size: Pixels(10.0),
                        align_x: TextAlignment::Right,
                        align_y: Vertical::Center,
                        ..canvas::Text::default()
                    });
                }
            }
        });

        vec![geometry]
    }
}

fn draw_contour_segments(
    frame: &mut canvas::Frame,
    segments: &[Vec<Point>],
    color: Color,
    stroke_width: f32,
) {
    let stroke = canvas::Stroke::default()
        .with_color(color)
        .with_width(stroke_width);

    for segment in segments {
        if segment.len() == 1 {
            let dot = canvas::Path::circle(segment[0], stroke_width);
            frame.fill(&dot, color);
        } else if segment.len() > 1 {
            let path = canvas::Path::new(|builder| {
                builder.move_to(segment[0]);
                for point in &segment[1..] {
                    builder.line_to(*point);
                }
            });
            frame.stroke(&path, stroke);
        }
    }
}
