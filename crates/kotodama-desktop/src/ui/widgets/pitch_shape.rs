// SPDX-License-Identifier: MPL-2.0

//! Reusable Iced Kana Pitch-Shape Widget drawing high/low overlines and drop bars directly above kana.

use iced::alignment::Vertical;
use iced::mouse;
use iced::widget::canvas;
use iced::widget::text::Alignment as TextAlignment;
use iced::widget::{column, container, row, text};
use iced::{Element, Length, Pixels, Point, Renderer, Theme};

use kotodama_core::models::{PitchDiagramSpec, ResolvedTheme};

use crate::ui::theme;

/// Single mora cell rendered inside a [`PitchShapeData`] diagram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PitchShapeCell {
    pub kana: String,
    pub is_high: bool,
    pub drop_after: bool,
}

/// Owned pitch-shape diagram specification usable across Learn guides and Perception drills.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PitchShapeData {
    pub word: Option<String>,
    pub morae: Vec<PitchShapeCell>,
    pub pattern_label: Option<String>,
    pub gloss: Option<String>,
}

impl PitchShapeData {
    /// Converts a static [`PitchDiagramSpec`] from a micro-lesson into owned widget data.
    pub fn from_spec(spec: &PitchDiagramSpec) -> Self {
        Self {
            word: Some(spec.word.to_string()),
            morae: spec
                .morae
                .iter()
                .map(|m| PitchShapeCell {
                    kana: m.kana.to_string(),
                    is_high: m.is_high,
                    drop_after: m.drop_after,
                })
                .collect(),
            pattern_label: Some(spec.pattern_label.to_string()),
            gloss: Some(spec.gloss.to_string()),
        }
    }

    /// Converts a [`CanonicalUtterance`] into owned pitch-shape widget data.
    #[cfg(test)]
    pub fn from_canonical(utterance: &kotodama_core::models::CanonicalUtterance) -> Self {
        let morae = utterance
            .morae
            .iter()
            .enumerate()
            .map(|(idx, m)| PitchShapeCell {
                kana: m.kana.clone(),
                is_high: m.pitch_level == kotodama_core::models::PitchLevel::High,
                drop_after: utterance.downstep_mora_indices.contains(&idx)
                    || m.is_accent_nucleus,
            })
            .collect();
        Self {
            word: Some(utterance.source_text.clone()),
            morae,
            pattern_label: Some(utterance.pitch_pattern_string()),
            gloss: None,
        }
    }
}

struct KanaPitchShapeProgram {
    data: PitchShapeData,
    resolved_theme: ResolvedTheme,
}

impl<Message> canvas::Program<Message> for KanaPitchShapeProgram {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: iced::Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let colors = theme::tokens(self.resolved_theme);
        let mut frame = canvas::Frame::new(renderer, bounds.size());

        let n = self.data.morae.len();
        if n == 0 {
            return vec![frame.into_geometry()];
        }

        let cell_w = 34.0_f32;
        let total_w = cell_w * n as f32;
        let start_x = ((bounds.width - total_w) * 0.5).max(8.0);
        let y_high = 12.0_f32;
        let y_low = 28.0_f32;
        let y_kana = 48.0_f32;

        let line_stroke = canvas::Stroke::default()
            .with_color(colors.text_primary)
            .with_width(2.2);
        let drop_stroke = canvas::Stroke::default()
            .with_color(colors.coral)
            .with_width(2.6);

        for (i, cell) in self.data.morae.iter().enumerate() {
            let x0 = start_x + i as f32 * cell_w + 3.0;
            let x1 = start_x + (i + 1) as f32 * cell_w - 3.0;
            let cx = (x0 + x1) * 0.5;
            let y = if cell.is_high { y_high } else { y_low };

            let bar = canvas::Path::line(Point::new(x0, y), Point::new(x1, y));
            frame.stroke(&bar, line_stroke);

            if i + 1 < n {
                let next = &self.data.morae[i + 1];
                let next_y = if next.is_high { y_high } else { y_low };
                let next_x0 = start_x + (i + 1) as f32 * cell_w + 3.0;
                if (y - next_y).abs() > 0.5 {
                    let conn = canvas::Path::line(Point::new(x1, y), Point::new(next_x0, next_y));
                    let stroke = if cell.drop_after {
                        drop_stroke
                    } else {
                        line_stroke
                    };
                    frame.stroke(&conn, stroke);
                } else {
                    let bridge = canvas::Path::line(Point::new(x1, y), Point::new(next_x0, y));
                    frame.stroke(&bridge, line_stroke);
                }
            }

            if cell.drop_after {
                let drop_x = x1 + 1.5;
                let drop_bar =
                    canvas::Path::line(Point::new(drop_x, y_high), Point::new(drop_x, y_low + 4.0));
                frame.stroke(&drop_bar, drop_stroke);
                let dot = canvas::Path::circle(Point::new(cx, y_high), 2.8);
                frame.fill(&dot, colors.coral);
            }

            frame.fill_text(canvas::Text {
                content: cell.kana.clone(),
                position: Point::new(cx, y_kana),
                color: if cell.drop_after {
                    colors.coral_text
                } else {
                    colors.text_primary
                },
                size: Pixels(17.0),
                align_x: TextAlignment::Center,
                align_y: Vertical::Center,
                ..canvas::Text::default()
            });
        }

        vec![frame.into_geometry()]
    }
}

/// Renders a compact, reusable card containing the kana pitch-shape diagram, badge, and gloss.
pub fn pitch_shape_card<Message: 'static>(
    data: PitchShapeData,
    resolved_theme: ResolvedTheme,
) -> Element<'static, Message> {
    let colors = theme::tokens(resolved_theme);
    let canvas_width = ((data.morae.len().max(1) as f32) * 34.0 + 24.0).max(140.0);

    let mut header = row![].spacing(8).align_y(iced::Alignment::Center);
    if let Some(word) = data.word.clone() {
        header = header.push(text(word).size(15).color(colors.text_primary));
    }
    if let Some(label) = data.pattern_label.clone() {
        header = header.push(
            container(text(label).size(11).color(colors.coral_text))
                .padding([3, 8])
                .style(theme::badge_style(colors.coral_soft, colors.border)),
        );
    }
    let gloss = data.gloss.clone();

    let diagram = canvas::Canvas::new(KanaPitchShapeProgram {
        data,
        resolved_theme,
    })
    .width(Length::Fixed(canvas_width))
    .height(Length::Fixed(66.0));

    let mut body = column![header, diagram].spacing(6);
    if let Some(gloss) = gloss {
        body = body.push(text(gloss).size(12).color(colors.text_muted));
    }

    container(body)
        .padding([10, 14])
        .style(theme::muted_card_style)
        .into()
}
