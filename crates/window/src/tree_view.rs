//! Paints the branch tree: lines and points, then the names on top of them.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc, sync::Arc};

use gitnewton_core::tree::{Link, Mark, Tree};
use gitnewton_glass::{Disc, Line, TreeLight, TreeShape, TreeView, paint_tree};
use gpui::{
    App, BorderStyle, Bounds, FontWeight, Hsla, Pixels, ShapedLine, SharedString, TextAlign,
    TextRun, Window, fill, font, point, px, quad, rgb, size,
};

use crate::{
    SANS, ink,
    motion::NameBox,
    newton::{Ball, Moves},
};

/// The ball of the cradle, as big as a commit with its ring.
const BALL_RADIUS: f32 = 18.0;
const BALL_RING: f32 = 4.0;

/// Text that belongs to a place in the tree.
struct Label {
    text: SharedString,
    /// It moves along with this commit.
    commit: usize,
    place: Place,
    /// The baseline, in tree units.
    y: f32,
    branch: usize,
    color: Option<u32>,
    size: f32,
    weight: FontWeight,
    /// Drawn on a small plate, so it stays readable on top of lines.
    plate: bool,
}

/// Longer branch names are cut off in the tree. The sidebar and the hover box have room.
const LONGEST_NAME: usize = 26;
/// A commit shows this many labels, and then only how many more there are.
const MOST_MARKS: usize = 3;

fn shortened(name: &str) -> SharedString {
    if name.chars().count() <= LONGEST_NAME {
        return name.to_owned().into();
    }
    let start: String = name.chars().take(LONGEST_NAME - 1).collect();
    format!("{start}…").into()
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

/// Where a branch starts and ends.
#[derive(Clone, Copy)]
struct Ends {
    first: [f32; 2],
    /// Where its second point is, from left to right.
    second: Option<f32>,
    last: [f32; 2],
    first_commit: usize,
    last_commit: usize,
}

/// The parts of a tree's picture that stay the same from frame to frame.
pub struct TreePicture {
    shape: TreeShape,
    links: Vec<Link>,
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
        let mut ends: Vec<Option<Ends>> = vec![None; tree.branches.len()];
        let mut discs = Vec::with_capacity(tree.commits.len());
        for (index, commit) in tree.commits.iter().enumerate() {
            let center = tree.position(index);
            discs.push(Disc {
                center,
                branch: commit.branch as u32,
            });
            match &mut ends[commit.branch] {
                Some(ends) => {
                    ends.second.get_or_insert(center[0]);
                    ends.last = center;
                    ends.last_commit = index;
                }
                empty => {
                    *empty = Some(Ends {
                        first: center,
                        second: None,
                        last: center,
                        first_commit: index,
                        last_commit: index,
                    });
                }
            }
        }
        let mut labels = Vec::new();
        for (index, branch) in tree.branches.iter().enumerate() {
            let Some(Ends {
                first,
                second,
                last,
                first_commit,
                last_commit,
            }) = ends[index]
            else {
                continue;
            };
            let below = if branch.name_above { -31.0 } else { 45.0 };
            labels.push(Label {
                text: shortened(&branch.name),
                commit: first_commit,
                plate: false,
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
                    commit: last_commit,
                    plate: false,
                    place: Place::From(last[0] + 30.0),
                    y: last[1] + 6.0,
                    branch: index,
                    color: None,
                    size: 16.0,
                    weight: FontWeight::MEDIUM,
                });
            }
        }
        labels.extend(marks(tree));
        Self {
            shape: TreeShape {
                lines,
                discs,
                colors,
            },
            links: tree.links.clone(),
            labels,
        }
    }

    /// The shape with some commits out of their places. The lines between them stretch.
    fn moved(&self, moves: &Moves) -> TreeShape {
        let mut shape = self.shape.clone();
        for &(commit, by) in &moves.commits {
            if let Some(disc) = shape.discs.get_mut(commit) {
                disc.center = add(disc.center, by, 1.0);
            }
        }
        for link in &self.links {
            let start = link.parent.map_or([0.0; 2], |parent| moves.of(parent));
            let end = moves.of(link.child);
            if start == [0.0; 2] && end == [0.0; 2] {
                continue;
            }
            let lines = &mut shape.lines[link.first_piece..link.end_piece];
            let length = |line: &Line| {
                let along = [line.to[0] - line.from[0], line.to[1] - line.from[1]];
                along[0].hypot(along[1])
            };
            let whole: f32 = lines.iter().map(length).sum();
            let mut done = 0.0;
            for line in lines {
                let from = done / whole;
                done += length(line);
                let to = done / whole;
                line.from = add(add(line.from, start, 1.0 - from), end, from);
                line.to = add(add(line.to, start, 1.0 - to), end, to);
            }
        }
        shape
    }
}

fn add(at: [f32; 2], by: [f32; 2], share: f32) -> [f32; 2] {
    [at[0] + by[0] * share, at[1] + by[1] * share]
}

fn paint_ball(ball: Ball, view: TreeView, window: &mut Window) {
    let zoom = view.zoom as f32;
    let radius = px(BALL_RADIUS * zoom);
    let center = point(
        px((ball.center[0] as f64 * view.zoom + view.x) as f32),
        px((ball.center[1] as f64 * view.zoom + view.y) as f32),
    );
    let bounds = Bounds {
        origin: center - point(radius, radius),
        size: size(radius * 2.0, radius * 2.0),
    };
    window.paint_quad(quad(
        bounds,
        radius,
        Hsla::from(rgb(0x8d939d)).opacity(ball.opacity),
        px(BALL_RING * zoom),
        Hsla::from(ink()).opacity(ball.opacity),
        BorderStyle::Solid,
    ));
}

/// One label per commit that something points at, on the side where no branch name is.
fn marks(tree: &Tree) -> Vec<Label> {
    let mut by_commit: BTreeMap<usize, Vec<&Mark>> = BTreeMap::new();
    for mark in &tree.marks {
        by_commit.entry(mark.commit).or_default().push(mark);
    }
    by_commit
        .into_iter()
        .map(|(commit, marks)| {
            let shown = marks.iter().take(MOST_MARKS);
            let mut text: Vec<String> = shown.map(|m| shortened(&m.text).to_string()).collect();
            if marks.len() > MOST_MARKS {
                text.push(format!("{} more", marks.len() - MOST_MARKS));
            }
            let branch = tree.commits[commit].branch;
            let [x, y] = tree.position(commit);
            Label {
                text: text.join("  ·  ").into(),
                commit,
                plate: true,
                place: Place::Name {
                    first: x,
                    second: None,
                },
                y: if tree.branches[branch].name_above {
                    y + 39.0
                } else {
                    y - 30.0
                },
                branch,
                color: None,
                size: 14.0,
                weight: FontWeight::MEDIUM,
            }
        })
        .collect()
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
    /// What is out of its place.
    pub moves: Moves,
    /// Per branch.
    pub name_opacity: Box<dyn Fn(usize) -> f32>,
    /// Filled with the places of the names that are painted, for pointing at them.
    pub names: Names,
}

pub type Names = Rc<RefCell<Vec<NameBox>>>;

impl TreeFrame {
    pub fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        if self.moves.commits.is_empty() {
            paint_tree(window, bounds, &self.picture.shape, self.view, &self.light);
        } else {
            let shape = self.picture.moved(&self.moves);
            paint_tree(window, bounds, &shape, self.view, &self.light);
        }
        if let Some(ball) = self.moves.ball {
            paint_ball(ball, self.view, window);
        }

        let (zoom, text_zoom) = (self.view.zoom, self.text_zoom);
        let right: f32 = bounds.right().into();
        let bottom: f32 = bounds.bottom().into();
        let mut names = self.names.borrow_mut();
        names.clear();
        for label in &self.picture.labels {
            let by = self.moves.of(label.commit);
            let to_window = |x: f32| ((x + by[0]) as f64 * zoom + self.view.x) as f32;
            let y = ((label.y + by[1]) as f64 * zoom + self.view.y) as f32;
            // Roughly, before the text is laid out: no label is wider than 600.
            let near = to_window(label.place.start(0.0));
            if !(-600.0..right + 600.0).contains(&near) || !(-20.0..bottom + 40.0).contains(&y) {
                continue;
            }
            let opacity = (self.name_opacity)(label.branch);
            let line = label.shape(text_zoom as f32, opacity, window);
            let width = f32::from(line.width) / text_zoom as f32;
            let start_x = label.place.start(width);
            let start = point(px(to_window(start_x)), px(y));
            let height = line.ascent + line.descent;
            if label.color.is_some() {
                let (x, y) = ((start_x + by[0]) as f64, (label.y + by[1]) as f64);
                names.push(NameBox {
                    branch: label.branch,
                    low: [x, y - f32::from(line.ascent) as f64 / text_zoom],
                    high: [
                        x + width as f64,
                        y + f32::from(line.descent) as f64 / text_zoom,
                    ],
                });
            }
            let top_left = start - point(px(0.0), line.ascent);
            if label.plate {
                let unit = zoom as f32;
                let room = point(px(8.0 * unit), px(3.0 * unit));
                let text = size(px(width * unit), height * (zoom / text_zoom) as f32);
                let ascent = line.ascent * (zoom / text_zoom) as f32;
                let plate = Bounds {
                    origin: start - point(px(0.0), ascent) - room,
                    size: text + size(room.x * 2.0, room.y * 2.0),
                };
                let color = gpui::Hsla::from(rgb(0x343842)).opacity(opacity);
                window.paint_quad(fill(plate, color).corner_radii(px(8.0 * unit)));
            }
            window.with_text_transformation((zoom / text_zoom) as f32, start, |window| {
                line.paint(top_left, height, TextAlign::Left, None, window, cx)
                    .ok();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitnewton_core::sample;

    #[test]
    fn lines_stay_joined_to_commits_that_move() {
        let tree = sample::mockup();
        let picture = TreePicture::new(&tree);
        let moves = Moves {
            commits: vec![(3, [10.0, -40.0]), (14, [-25.0, 60.0])],
            ball: None,
        };
        let shape = picture.moved(&moves);
        let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) < 0.01;
        for link in &tree.links {
            let lines = &shape.lines[link.first_piece..link.end_piece];
            if let Some(parent) = link.parent {
                assert!(near(lines[0].from, shape.discs[parent].center));
            }
            let last = lines[lines.len() - 1];
            assert!(near(last.to, shape.discs[link.child].center));
            assert!(lines.windows(2).all(|pair| near(pair[0].to, pair[1].from)));
        }
        assert_eq!(shape.discs[5].center, tree.position(5), "others stay put");
        assert_eq!(picture.shape.discs[3].center, tree.position(3));
    }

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
