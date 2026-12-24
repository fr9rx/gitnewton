//! Paints the branch tree: lines and points, then the names on top of them.

use std::sync::Arc;

use gitnewton_core::tree::Tree;
use gitnewton_glass::{Disc, Line, TreeLight, TreeShape, TreeView, paint_tree};
use gpui::{
    App, Bounds, FontWeight, Pixels, ShapedLine, SharedString, TextAlign, TextRun, Window, font,
    point, px, rgb,
};

use crate::{SANS, ink, motion::NameBox};

/// Text that belongs to a place in the tree.
struct Label {
    text: SharedString,
    place: Place,
    /// The baseline, in tree units.
    y: f32,
    branch: usize,
    color: Option<u32>,
    size: f32,
    weight: FontWeight,
}

/// Where a label goes from left to right, in tree units.
#[derive(Clone, Copy)]
enum Place {
    /// It starts here.
    From(f32),
    /// A branch's name: centered on the branch's first point, or halfway to the second
    /// one if the name is long.
    Name { first: f32, second: Option<f32> },
}

/// Names wider than this are long. A point is 36 wide, and points are 104 apart.
const LONG_NAME: f32 = 80.0;

impl Place {
    /// Where text of this width starts.
    fn start(self, width: f32) -> f32 {
        match self {
            Self::From(x) => x,
            Self::Name {
                first,
                second: Some(second),
            } if width > LONG_NAME => (first + second - width) / 2.0,
            Self::Name { first, .. } => first - width / 2.0,
        }
    }
}

/// The parts of a tree's picture that stay the same from frame to frame.
pub struct TreePicture {
    shape: TreeShape,
    labels: Vec<Label>,
}

impl TreePicture {
    pub fn new(tree: &Tree) -> Self {
        let lines = tree
            .pieces
            .iter()
            .map(|piece| Line {
                from: piece.from,
                to: piece.to,
                branch: piece.branch,
            })
            .collect();
        let colors = tree
            .branches
            .iter()
            .map(|branch| {
                let color = rgb(branch.color);
                [color.r, color.g, color.b]
            })
            .collect();
        // Per branch: its first point, where the second one is, and its last point.
        let mut ends: Vec<Option<([f32; 2], Option<f32>, [f32; 2])>> =
            vec![None; tree.branches.len()];
        let mut discs = Vec::with_capacity(tree.commits.len());
        for (index, commit) in tree.commits.iter().enumerate() {
            let center = tree.position(index);
            discs.push(Disc {
                center,
                branch: commit.branch as u32,
            });
            match &mut ends[commit.branch] {
                Some((_, second, last)) => {
                    second.get_or_insert(center[0]);
                    *last = center;
                }
                empty => *empty = Some((center, None, center)),
            }
        }
        let mut labels = Vec::new();
        for (index, branch) in tree.branches.iter().enumerate() {
            let Some((first, second, last)) = ends[index] else {
                continue;
            };
            let below = if branch.name_above { -31.0 } else { 45.0 };
            labels.push(Label {
                text: branch.name.clone().into(),
                place: Place::Name {
                    first: first[0],
                    second,
                },
                y: first[1] + below,
                branch: index,
                color: Some(branch.color),
                size: 23.0,
                weight: FontWeight::BOLD,
            });
            if branch.here {
                labels.push(Label {
                    text: "You are here".into(),
                    place: Place::From(last[0] + 30.0),
                    y: last[1] + 6.0,
                    branch: index,
                    color: None,
                    size: 16.0,
                    weight: FontWeight::MEDIUM,
                });
            }
        }
        Self {
            shape: TreeShape {
                lines,
                discs,
                colors,
            },
            labels,
        }
    }

    /// Measures where the branch names are, for pointing at them.
    pub fn names(&self, window: &Window) -> Vec<NameBox> {
        let names = self.labels.iter().filter(|label| label.color.is_some());
        names
            .map(|label| {
                let line = label.shape(1.0, 1.0, window);
                let width = f32::from(line.width);
                let (x, y) = (label.place.start(width) as f64, label.y as f64);
                NameBox {
                    branch: label.branch,
                    low: [x, y - f32::from(line.ascent) as f64],
                    high: [x + width as f64, y + f32::from(line.descent) as f64],
                }
            })
            .collect()
    }
}

impl Label {
    fn shape(&self, zoom: f32, opacity: f32, window: &Window) -> ShapedLine {
        let color = self.color.map_or(ink(), rgb);
        let run = TextRun {
            len: self.text.len(),
            font: gpui::Font {
                weight: self.weight,
                ..font(SANS)
            },
            color: gpui::Hsla::from(color).opacity(opacity),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(self.text.clone(), px(self.size * zoom), &[run], None)
    }
}

/// One frame of the tree.
pub struct TreeFrame {
    pub picture: Arc<TreePicture>,
    pub view: TreeView,
    /// The zoom that text is laid out for. While zooming it lags behind the view and the
    /// text is scaled, so no new letter sizes are made for frames that pass by.
    pub text_zoom: f64,
    pub light: TreeLight,
    /// Per branch.
    pub name_opacity: Box<dyn Fn(usize) -> f32>,
}

impl TreeFrame {
    pub fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        paint_tree(window, bounds, &self.picture.shape, self.view, &self.light);

        let (zoom, text_zoom) = (self.view.zoom, self.text_zoom);
        let right: f32 = bounds.right().into();
        let bottom: f32 = bounds.bottom().into();
        for label in &self.picture.labels {
            let to_window = |x: f32| (x as f64 * zoom + self.view.x) as f32;
            let y = (label.y as f64 * zoom + self.view.y) as f32;
            // Roughly, before the text is laid out: no label is wider than 600.
            let near = to_window(label.place.start(0.0));
            if !(-600.0..right + 600.0).contains(&near) || !(-20.0..bottom + 40.0).contains(&y) {
                continue;
            }
            let opacity = (self.name_opacity)(label.branch);
            let line = label.shape(text_zoom as f32, opacity, window);
            let width = f32::from(line.width) / text_zoom as f32;
            let start = point(px(to_window(label.place.start(width))), px(y));
            let height = line.ascent + line.descent;
            let top_left = start - point(px(0.0), line.ascent);
            window.with_text_transformation((zoom / text_zoom) as f32, start, |window| {
                line.paint(top_left, height, TextAlign::Left, None, window, cx)
                    .ok();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Place;

    #[test]
    fn names_are_centered() {
        let name = Place::Name {
            first: 208.0,
            second: Some(312.0),
        };
        assert_eq!(name.start(50.0), 183.0, "short: on the first point");
        assert_eq!(name.start(100.0), 210.0, "long: between the first two");
        let alone = Place::Name {
            first: 208.0,
            second: None,
        };
        assert_eq!(alone.start(100.0), 158.0, "no second point");
    }
}
