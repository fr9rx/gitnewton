//! Draws glass items into the frame of GPUI's Direct3D 11 renderer.

use std::sync::Mutex;

use anyhow::Result;
use bytemuck::{Pod, Zeroable};
use gpui::{Bounds, PaintGlass, Pixels};
use gpui_renderer_d3d11::{GlassDrawer, GlassFrame};
use windows::Win32::Graphics::{
    Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
    Direct3D11::*,
    Dxgi::Common::{
        DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16_FLOAT,
        DXGI_FORMAT_R16G16B16A16_FLOAT,
    },
};

use crate::gpu::{self, Blend, List, Pipeline, Texture, Timer};
use crate::{PanelStyle, TreeLight, TreeShape, TreeView};

/// Radius of a branch's tube and of a commit's disc, in tree units.
const TUBE_RADIUS: f32 = 8.5;
const DISC_RADIUS: f32 = 28.0;
/// The dotted ground repeats after this many tree units.
const GROUND_REPEAT: f64 = 26.0;
/// The distance texture has one pixel for this many window pixels in each direction.
const DISTANCE_SHRINK: u32 = 2;
/// Unused pixels between two copies in the backdrop texture.
const CELL_GAP: u32 = 4;

/// What the drawer knows about its own work.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    /// Frames with glass that were drawn.
    pub frames: u64,
    /// Time the graphics chip took for a recent whole frame, in milliseconds.
    pub gpu_ms: f32,
    /// The blur's resolution is halved this many times more than normal.
    pub lowered_quality: u32,
    /// Bytes in the textures the drawer keeps.
    pub texture_bytes: u64,
}

static STATS: Mutex<Stats> = Mutex::new(Stats {
    frames: 0,
    gpu_ms: 0.0,
    lowered_quality: 0,
    texture_bytes: 0,
});

/// The latest numbers from the most recently drawn window.
pub fn stats() -> Stats {
    *STATS.lock().unwrap()
}

pub(crate) enum Item {
    Panel(PanelItem),
    Tree(TreeItem),
}

pub(crate) struct PanelItem {
    /// Origin and size in window pixels.
    pub rect: [f32; 4],
    pub style: PanelStyle,
    pub unit: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PanelPass {
    target_size: [f32; 2],
    source_size: [f32; 2],
    direction: [f32; 2],
    pad: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PanelInstance {
    rect: [f32; 4],
    cell: [f32; 4],
    copied: [f32; 4],
    clip: [f32; 4],
    tint: [f32; 4],
    radius: f32,
    blur: f32,
    bevel: f32,
    bend: f32,
    saturation: f32,
    opacity: f32,
    shadow: f32,
    unit: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct LightConstants {
    entry: [f32; 2],
    front: f32,
    strength: f32,
    lit: f32,
    pulse: f32,
    pad: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TreePass {
    target_size: [f32; 2],
    origin: [f32; 2],
    size: [f32; 2],
    pan: [f32; 2],
    scale: f32,
    dim: f32,
    pad: [f32; 2],
    lights: [LightConstants; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TubeInstance {
    from: [f32; 2],
    to: [f32; 2],
    radius: f32,
    group: u32,
    lights: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DiscInstance {
    center: [f32; 2],
    up: f32,
    lit: f32,
    strength: f32,
    front: f32,
    entry: [f32; 2],
}

/// The visible part of the tree, ready to draw.
pub(crate) struct TreeItem {
    pass: TreePass,
    tubes: Vec<TubeInstance>,
    discs: Vec<DiscInstance>,
}

impl TreeItem {
    pub fn new(
        bounds: Bounds<Pixels>,
        unit: f32,
        shape: &TreeShape,
        view: TreeView,
        light: &TreeLight,
    ) -> Self {
        let origin: [f32; 2] = [bounds.origin.x.into(), bounds.origin.y.into()];
        let size: [f32; 2] = [bounds.size.width.into(), bounds.size.height.into()];
        let zoom = view.zoom as f32;

        // Measure from a point near the view, so that `f32` stays exact in long histories.
        // It moves in whole repeats of the ground, which therefore stays in place.
        let near = |pan: f64, origin: f32| {
            ((origin as f64 - pan) / view.zoom / GROUND_REPEAT).floor() * GROUND_REPEAT
        };
        let base = [near(view.x, origin[0]), near(view.y, origin[1])];
        let local = |at: [f32; 2]| {
            [
                (at[0] as f64 - base[0]) as f32,
                (at[1] as f64 - base[1]) as f32,
            ]
        };

        // Shadows reach furthest: 13 beyond the shape, 10 further down.
        let margin = DISC_RADIUS + 30.0;
        let low = local([
            ((origin[0] as f64 - view.x) / view.zoom) as f32,
            ((origin[1] as f64 - view.y) / view.zoom) as f32,
        ]);
        let high = [low[0] + size[0] / zoom, low[1] + size[1] / zoom];
        let visible = |a: [f32; 2], b: [f32; 2]| {
            (0..2).all(|axis| {
                a[axis].max(b[axis]) > low[axis] - margin
                    && a[axis].min(b[axis]) < high[axis] + margin
            })
        };

        let lit_of = |branch: u32| {
            let lit = |l: &crate::BranchLight| if l.branch == Some(branch) { l.lit } else { 0.0 };
            light.branches.iter().map(lit).fold(0.0, f32::max)
        };

        let mut tubes: Vec<TubeInstance> = shape
            .tubes
            .iter()
            .filter_map(|tube| {
                let (from, to) = (local(tube.from), local(tube.to));
                visible(from, to).then(|| TubeInstance {
                    from,
                    to,
                    radius: TUBE_RADIUS,
                    group: tube.group as u32,
                    lights: light.branches.map(|l| {
                        if l.branch == Some(tube.branch) {
                            1.0
                        } else {
                            0.0
                        }
                    }),
                })
            })
            .collect();

        let mut discs = Vec::new();
        for (index, disc) in shape.discs.iter().enumerate() {
            let center = local(disc.center);
            if !visible(center, center) {
                continue;
            }
            // Discs take part in the distances only for their shadow.
            tubes.push(TubeInstance {
                from: center,
                to: center,
                radius: DISC_RADIUS,
                group: 3,
                lights: [0.0; 2],
            });
            let own = light.discs.iter().find(|l| l.disc == index).copied();
            let own = own.unwrap_or_default();
            discs.push(DiscInstance {
                center,
                up: own.up,
                lit: lit_of(disc.branch),
                strength: own.strength,
                front: own.front,
                entry: own.entry,
            });
        }

        let scale = zoom * unit;
        let pass = TreePass {
            target_size: [0.0; 2],
            origin: origin.map(|value| value * unit),
            size: size.map(|value| value * unit),
            pan: [
                ((view.x + base[0] * view.zoom) * unit as f64) as f32,
                ((view.y + base[1] * view.zoom) * unit as f64) as f32,
            ],
            scale,
            dim: light.dim,
            pad: [0.0; 2],
            lights: light.branches.map(|l| LightConstants {
                entry: local(l.entry),
                front: l.front,
                strength: l.strength,
                lit: l.lit,
                pulse: l.pulse,
                pad: [0.0; 2],
            }),
        };
        Self { pass, tubes, discs }
    }
}

macro_rules! shader {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".cso"))
    };
}

pub(crate) fn create(device: &ID3D11Device) -> Result<Box<dyn GlassDrawer>> {
    Ok(Box::new(Drawer::new(device)?))
}

struct Drawer {
    sampler: Option<ID3D11SamplerState>,
    depth_tested: ID3D11DepthStencilState,
    depth_ignored: ID3D11DepthStencilState,

    blur: Pipeline,
    panel: Pipeline,
    panel_pass: Option<ID3D11Buffer>,
    panels: List<PanelInstance>,
    /// Copies of what is behind the panels, side by side.
    backdrop: Option<Texture>,
    /// The same, blurred: once sideways, then also up and down.
    blurred: [Option<Texture>; 2],

    tube: Pipeline,
    tree: Pipeline,
    disc: Pipeline,
    tree_pass: Option<ID3D11Buffer>,
    tubes: List<TubeInstance>,
    discs: List<DiscInstance>,
    distances: Option<Texture>,
    light_distances: Option<Texture>,

    timer: Timer,
    quality: Quality,
}

impl Drawer {
    fn new(device: &ID3D11Device) -> Result<Self> {
        let pipeline =
            |vertex: &[u8], fragment: &[u8], blend| Pipeline::new(device, vertex, fragment, blend);
        Ok(Self {
            sampler: Some(gpu::linear_sampler(device)?),
            depth_tested: gpu::depth_state(device, true)?,
            depth_ignored: gpu::depth_state(device, false)?,
            blur: pipeline(
                shader!("blur_vertex"),
                shader!("blur_fragment"),
                Blend::Replace,
            )?,
            panel: pipeline(
                shader!("panel_vertex"),
                shader!("panel_fragment"),
                Blend::Over,
            )?,
            panel_pass: Some(gpu::constants::<PanelPass>(device)?),
            panels: List::new(device, 8)?,
            backdrop: None,
            blurred: [None, None],
            tube: pipeline(
                shader!("tube_vertex"),
                shader!("tube_fragment"),
                Blend::Smallest,
            )?,
            tree: pipeline(
                shader!("tree_vertex"),
                shader!("tree_fragment"),
                Blend::Replace,
            )?,
            disc: pipeline(
                shader!("disc_vertex"),
                shader!("disc_fragment"),
                Blend::Over,
            )?,
            tree_pass: Some(gpu::constants::<TreePass>(device)?),
            tubes: List::new(device, 256)?,
            discs: List::new(device, 64)?,
            distances: None,
            light_distances: None,
            timer: Timer::new(device)?,
            quality: Quality::default(),
        })
    }

    fn draw_panels(
        &mut self,
        frame: &GlassFrame<'_>,
        items: &[(&PaintGlass, &PanelItem)],
    ) -> Result<()> {
        let context = frame.context;
        let window = [frame.viewport.Width, frame.viewport.Height];

        // Give each panel a place in the backdrop texture.
        let mut instances = Vec::with_capacity(items.len());
        let mut copies = Vec::with_capacity(items.len());
        let (mut width, mut height) = (0, 0);
        for (item, panel) in items {
            let [x, y, w, h] = panel.rect;
            let left = x.floor().clamp(0.0, window[0]);
            let top = y.floor().clamp(0.0, window[1]);
            let right = (x + w).ceil().clamp(left, window[0]);
            let bottom = (y + h).ceil().clamp(top, window[1]);
            if right - left < 1.0 || bottom - top < 1.0 {
                continue;
            }
            let size = [right - left, bottom - top];
            copies.push((
                width,
                D3D11_BOX {
                    left: left as u32,
                    top: top as u32,
                    front: 0,
                    right: right as u32,
                    bottom: bottom as u32,
                    back: 1,
                },
            ));
            let clip = item.content_mask.bounds;
            let unit = panel.unit * panel.style.scale;
            instances.push(PanelInstance {
                rect: panel.rect,
                cell: [width as f32, 0.0, size[0], size[1]],
                copied: [left, top, size[0], size[1]],
                clip: [
                    clip.origin.x,
                    clip.origin.y,
                    clip.size.width,
                    clip.size.height,
                ]
                .map(|value| value.as_f32()),
                tint: [38.0 / 255.0, 42.0 / 255.0, 50.0 / 255.0, 0.42],
                radius: (panel.style.corner_radius * unit).min(w.min(h) / 2.0),
                blur: panel.style.blur * unit,
                bevel: 26.0 * unit,
                bend: 38.0 * unit,
                saturation: 1.35,
                opacity: panel.style.opacity,
                shadow: 0.38,
                unit,
            });
            width += size[0] as u32 + CELL_GAP;
            height = height.max(size[1] as u32);
        }
        if instances.is_empty() {
            return Ok(());
        }

        let format = DXGI_FORMAT_B8G8R8A8_UNORM;
        let backdrop = at_least(&mut self.backdrop, frame.device, format, width, height)?;
        let (source_width, source_height) = (backdrop.width, backdrop.height);
        for (x, area) in &copies {
            unsafe {
                context.CopySubresourceRegion(
                    &backdrop.texture,
                    0,
                    *x,
                    0,
                    0,
                    frame.target,
                    0,
                    Some(area),
                );
            }
        }
        self.panels.write(frame.device, context, &instances)?;

        let shrink = 2 << self.quality.lowered;
        let source_size = [source_width as f32, source_height as f32];
        let blurred_size = [source_width / shrink, source_height / shrink];
        for texture in &mut self.blurred {
            exactly(
                texture,
                frame.device,
                format,
                blurred_size[0],
                blurred_size[1],
            )?;
        }
        let [Some(sideways), Some(finished)] = &self.blurred else {
            unreachable!("just created")
        };

        unsafe {
            context.OMSetDepthStencilState(&self.depth_ignored, 0);
            context.VSSetConstantBuffers(2, Some(std::slice::from_ref(&self.panel_pass)));
            context.PSSetConstantBuffers(2, Some(std::slice::from_ref(&self.panel_pass)));
            context.VSSetShaderResources(4, Some(std::slice::from_ref(&self.panels.view)));
            context.PSSetShaderResources(4, Some(std::slice::from_ref(&self.panels.view)));
        }
        let constants = self.panel_pass.as_ref().expect("created with the drawer");
        let pass = PanelPass {
            target_size: window,
            source_size,
            direction: [0.0; 2],
            pad: [0.0; 2],
        };
        for (from, to, direction) in [
            (&*backdrop, sideways, [1.0, 0.0]),
            (sideways, finished, [0.0, 1.0]),
        ] {
            gpu::write(context, constants, &[PanelPass { direction, ..pass }])?;
            set_target(context, &[to]);
            unsafe { context.PSSetShaderResources(5, Some(std::slice::from_ref(&from.resource))) };
            self.blur.draw(context, instances.len());
            unsafe { context.PSSetShaderResources(5, Some(&[None])) };
        }

        gpu::write(context, constants, &[pass])?;
        self.set_frame_target(frame);
        unsafe {
            context.PSSetShaderResources(5, Some(std::slice::from_ref(&finished.resource)));
        }
        self.panel.draw(context, instances.len());
        unsafe { context.PSSetShaderResources(5, Some(&[None])) };
        Ok(())
    }

    fn draw_tree(&mut self, frame: &GlassFrame<'_>, item: &TreeItem) -> Result<()> {
        let context = frame.context;
        let pass = TreePass {
            target_size: [frame.viewport.Width, frame.viewport.Height],
            ..item.pass
        };
        let [width, height] = pass
            .size
            .map(|size| (size.ceil() as u32).div_ceil(DISTANCE_SHRINK));
        if width == 0 || height == 0 {
            return Ok(());
        }
        let device = frame.device;
        let distances = &mut self.distances;
        exactly(
            distances,
            device,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
            width,
            height,
        )?;
        let lights = &mut self.light_distances;
        exactly(lights, device, DXGI_FORMAT_R16G16_FLOAT, width, height)?;
        let (Some(distances), Some(lights)) = (distances, lights) else {
            unreachable!("just created")
        };

        let constants = self.tree_pass.as_ref().expect("created with the drawer");
        gpu::write(context, constants, &[pass])?;
        self.tubes.write(device, context, &item.tubes)?;
        self.discs.write(device, context, &item.discs)?;

        set_target(context, &[distances, lights]);
        unsafe {
            for texture in [&*distances, &*lights] {
                if let Some(target) = &texture.target {
                    context.ClearRenderTargetView(target, &[999.0; 4]);
                }
            }
            context.OMSetDepthStencilState(&self.depth_ignored, 0);
            context.VSSetConstantBuffers(3, Some(std::slice::from_ref(&self.tree_pass)));
            context.PSSetConstantBuffers(3, Some(std::slice::from_ref(&self.tree_pass)));
            context.VSSetShaderResources(4, Some(std::slice::from_ref(&self.tubes.view)));
            context.PSSetShaderResources(4, Some(std::slice::from_ref(&self.tubes.view)));
        }
        if !item.tubes.is_empty() {
            self.tube.draw(context, item.tubes.len());
        }

        let textures = [distances.resource.clone(), lights.resource.clone()];
        self.set_frame_target(frame);
        unsafe { context.PSSetShaderResources(5, Some(&textures)) };
        self.tree.draw(context, 1);
        if !item.discs.is_empty() {
            unsafe {
                context.VSSetShaderResources(4, Some(std::slice::from_ref(&self.discs.view)));
                context.PSSetShaderResources(4, Some(std::slice::from_ref(&self.discs.view)));
            }
            self.disc.draw(context, item.discs.len());
        }
        unsafe { context.PSSetShaderResources(5, Some(&[None, None])) };
        Ok(())
    }

    fn set_frame_target(&self, frame: &GlassFrame<'_>) {
        unsafe {
            frame
                .context
                .OMSetRenderTargets(Some(&[Some(frame.target_view.clone())]), frame.depth_view);
            frame.context.RSSetViewports(Some(&[frame.viewport]));
            frame.context.OMSetDepthStencilState(&self.depth_tested, 0);
        }
    }

    fn texture_bytes(&self) -> u64 {
        let bytes = |texture: &Option<Texture>, per_pixel: u64| {
            texture
                .as_ref()
                .map_or(0, |t| t.width as u64 * t.height as u64 * per_pixel)
        };
        bytes(&self.backdrop, 4)
            + bytes(&self.blurred[0], 4)
            + bytes(&self.blurred[1], 4)
            + bytes(&self.distances, 8)
            + bytes(&self.light_distances, 4)
    }
}

impl GlassDrawer for Drawer {
    fn begin_frame(&mut self, frame: &GlassFrame<'_>) -> Result<()> {
        let milliseconds = self.timer.begin(frame.context);
        if let Some(milliseconds) = milliseconds {
            self.quality.update(milliseconds);
        }
        let mut stats = STATS.lock().unwrap();
        stats.frames += 1;
        stats.gpu_ms = milliseconds.unwrap_or(stats.gpu_ms);
        stats.lowered_quality = self.quality.lowered;
        stats.texture_bytes = self.texture_bytes();
        Ok(())
    }

    fn draw(&mut self, frame: &GlassFrame<'_>, items: &[PaintGlass]) -> Result<()> {
        unsafe {
            frame
                .context
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            frame
                .context
                .PSSetSamplers(1, Some(std::slice::from_ref(&self.sampler)));
        }
        let mut panels = Vec::new();
        for glass in items {
            match glass.item.downcast_ref::<Item>() {
                Some(Item::Panel(panel)) => panels.push((glass, panel)),
                Some(Item::Tree(tree)) => self.draw_tree(frame, tree)?,
                None => anyhow::bail!("the scene has glass of an unknown kind"),
            }
        }
        // Panels in one batch don't overlap, so they share one copy of the frame.
        self.draw_panels(frame, &panels)
    }

    fn end_frame(&mut self, frame: &GlassFrame<'_>) -> Result<()> {
        self.timer.end(frame.context);
        Ok(())
    }
}

/// Lowers the blur's resolution when frames take too long, and raises it again later.
#[derive(Default)]
struct Quality {
    lowered: u32,
    slow: u32,
    fast: u32,
}

impl Quality {
    fn update(&mut self, milliseconds: f32) {
        self.slow = if milliseconds > 13.0 {
            self.slow + 1
        } else {
            0
        };
        self.fast = if milliseconds < 7.0 { self.fast + 1 } else { 0 };
        if self.slow >= 4 && self.lowered < 2 {
            self.lowered += 1;
            self.slow = 0;
        } else if self.fast >= 240 && self.lowered > 0 {
            self.lowered -= 1;
            self.fast = 0;
        }
    }
}

fn set_target(context: &ID3D11DeviceContext, textures: &[&Texture]) {
    let targets: Vec<_> = textures.iter().map(|t| t.target.clone()).collect();
    let viewport = D3D11_VIEWPORT {
        Width: textures[0].width as f32,
        Height: textures[0].height as f32,
        MaxDepth: 1.0,
        ..Default::default()
    };
    unsafe {
        context.OMSetRenderTargets(Some(&targets), None);
        context.RSSetViewports(Some(&[viewport]));
    }
}

/// Makes sure the texture has exactly this size.
fn exactly(
    texture: &mut Option<Texture>,
    device: &ID3D11Device,
    format: DXGI_FORMAT,
    width: u32,
    height: u32,
) -> Result<()> {
    let fits = texture
        .as_ref()
        .is_some_and(|t| t.width == width.max(1) && t.height == height.max(1));
    if !fits {
        *texture = None;
        *texture = Some(Texture::new(device, format, width, height)?);
    }
    Ok(())
}

/// Makes sure the texture has room for this size. It only grows, in steps, so panels
/// that change size don't create a texture for every frame.
fn at_least<'a>(
    texture: &'a mut Option<Texture>,
    device: &ID3D11Device,
    format: DXGI_FORMAT,
    width: u32,
    height: u32,
) -> Result<&'a Texture> {
    let old = texture.as_ref().map_or((0, 0), |t| (t.width, t.height));
    if old.0 < width || old.1 < height {
        let width = old.0.max(width.next_multiple_of(128));
        let height = old.1.max(height.next_multiple_of(128));
        *texture = None;
        *texture = Some(Texture::new(device, format, width, height)?);
    }
    Ok(texture.as_ref().expect("just created"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BranchLight, Disc, Tube};
    use gpui::{point, px, size};

    fn long_shape() -> TreeShape {
        TreeShape {
            tubes: (0..5_000)
                .map(|i| Tube {
                    from: [i as f32 * 104.0, 0.0],
                    to: [(i + 1) as f32 * 104.0, 0.0],
                    branch: 0,
                    group: 0,
                })
                .collect(),
            discs: (0..=5_000)
                .map(|i| Disc {
                    center: [i as f32 * 104.0, 0.0],
                    branch: 0,
                })
                .collect(),
        }
    }

    fn item(view: TreeView) -> TreeItem {
        let bounds = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(1000.0), px(600.0)),
        };
        TreeItem::new(bounds, 1.0, &long_shape(), view, &TreeLight::default())
    }

    #[test]
    fn only_what_is_on_screen_is_drawn() {
        let item = item(TreeView {
            x: -300_000.0,
            y: 300.0,
            zoom: 1.0,
        });
        assert!(
            (10..=12).contains(&item.discs.len()),
            "{}",
            item.discs.len()
        );
        assert!(item.tubes.len() < 30);
    }

    #[test]
    fn positions_stay_exact_far_along_the_history() {
        let x = -500_000.25;
        let item = item(TreeView {
            x,
            y: 300.0,
            zoom: 1.0,
        });
        for disc in &item.discs {
            let shown = disc.center[0] * item.pass.scale + item.pass.pan[0];
            let nearest = ((shown as f64 - x) / 104.0).round() * 104.0 + x;
            assert!((shown as f64 - nearest).abs() < 0.001);
        }
    }

    #[test]
    fn a_light_marks_only_its_own_branch() {
        let bounds = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(400.0), px(300.0)),
        };
        let mut shape = long_shape();
        shape.tubes.truncate(2);
        shape.tubes[1].branch = 1;
        let mut light = TreeLight::default();
        light.branches[0] = BranchLight {
            branch: Some(1),
            lit: 1.0,
            ..Default::default()
        };
        let view = TreeView {
            x: 0.0,
            y: 0.0,
            zoom: 1.0,
        };
        let item = TreeItem::new(bounds, 1.0, &shape, view, &light);
        assert_eq!(item.tubes[0].lights, [0.0, 0.0]);
        assert_eq!(item.tubes[1].lights, [1.0, 0.0]);
    }

    #[test]
    fn slow_frames_lower_the_blur_and_fast_ones_raise_it_again() {
        let mut quality = Quality::default();
        (0..4).for_each(|_| quality.update(20.0));
        assert_eq!(quality.lowered, 1);
        (0..240).for_each(|_| quality.update(3.0));
        assert_eq!(quality.lowered, 0);
    }
}
