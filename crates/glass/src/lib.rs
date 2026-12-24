//! Liquid glass for GPUI, drawn on the graphics chip.
//!
//! Call [`install`] before opening a window. Then, while painting:
//! - [`paint_panel`] draws a glass panel that blurs and bends what is behind it
//! - [`paint_tree`] draws the branch tree: flat lines and points on a dotted ground
//!
//! A panel shows what was painted before it, and is covered by what is painted after it.

mod drawer;
mod gpu;

use std::sync::Arc;

use gpui::{Bounds, Pixels, Window, point, px, size};

pub use drawer::{Stats, stats};

/// Makes glass available to every window opened after this.
pub fn install() {
    gpui_renderer_d3d11::install_glass_drawer(drawer::create);
}

/// How a panel looks. Lengths are in logical pixels.
#[derive(Clone, Copy, Debug)]
pub struct PanelStyle {
    pub corner_radius: f32,
    pub blur: f32,
    /// 0 to 1.
    pub opacity: f32,
    /// Shrinks the rounded corners, the bevel and the shadow along with a panel that is
    /// still growing. 1 is full size.
    pub scale: f32,
}

impl PanelStyle {
    pub fn new(corner_radius: f32, blur: f32) -> Self {
        Self {
            corner_radius,
            blur,
            opacity: 1.0,
            scale: 1.0,
        }
    }
}

/// Paints a glass panel over what has been painted so far.
pub fn paint_panel(window: &mut Window, bounds: Bounds<Pixels>, style: PanelStyle) {
    if style.opacity <= 0.0 || style.scale <= 0.0 {
        return;
    }
    let unit = window.scale_factor();
    let panel = drawer::PanelItem {
        rect: [
            bounds.origin.x.into(),
            bounds.origin.y.into(),
            bounds.size.width.into(),
            bounds.size.height.into(),
        ]
        .map(|value: f32| value * unit),
        style,
        unit,
    };
    // Room for the shadow.
    let reach = Bounds {
        origin: bounds.origin - point(px(60.0), px(46.0)),
        size: bounds.size + size(px(120.0), px(120.0)),
    };
    window.paint_glass(reach, Arc::new(drawer::Item::Panel(panel)));
}

/// A straight piece of a branch, in tree units.
#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub branch: u32,
}

/// A commit, in tree units.
#[derive(Clone, Copy, Debug)]
pub struct Disc {
    pub center: [f32; 2],
    pub branch: u32,
}

/// The parts of the tree that don't change from frame to frame.
#[derive(Clone, Debug, Default)]
pub struct TreeShape {
    pub lines: Vec<Line>,
    /// Sorted from left to right.
    pub discs: Vec<Disc>,
    /// Per branch: red, green and blue from 0 to 1.
    pub colors: Vec<[f32; 3]>,
}

/// Where the tree is, relative to the window. Kept in `f64`, so that long histories
/// don't shake.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TreeView {
    /// The window position of the tree's origin, in logical pixels.
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
}

/// A branch that is pointed at, or was a moment ago.
#[derive(Clone, Copy, Debug, Default)]
pub struct BranchLight {
    pub branch: Option<u32>,
    /// 0 to 1: how much it shows its colour and stands out from dimmed ones.
    pub lit: f32,
}

/// A commit that is pointed at, or was a moment ago.
#[derive(Clone, Copy, Debug, Default)]
pub struct DiscLight {
    pub disc: usize,
    /// 0 to 1: how much it has grown.
    pub up: f32,
}

/// The parts of the tree that move.
#[derive(Clone, Debug, Default)]
pub struct TreeLight {
    /// 0 to 1: how much unlit branches are dimmed.
    pub dim: f32,
    pub branches: [BranchLight; 2],
    pub discs: Vec<DiscLight>,
}

/// Paints the part of the tree that is within `bounds`, including the dotted ground.
///
/// The bounds must not be clipped by a parent.
pub fn paint_tree(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    shape: &TreeShape,
    view: TreeView,
    light: &TreeLight,
) {
    let item = drawer::TreeItem::new(bounds, window.scale_factor(), shape, view, light);
    window.paint_glass(bounds, Arc::new(drawer::Item::Tree(item)));
}
