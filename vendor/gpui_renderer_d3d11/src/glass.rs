//! Added for gitnewton: the place where a glass drawer plugs into the renderer.
//!
//! The renderer knows only when to draw glass. Textures, shaders and looks belong
//! to the drawer, which lives outside this crate.

use std::sync::OnceLock;

use anyhow::Result;
use gpui::PaintGlass;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_VIEWPORT, ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext,
    ID3D11RenderTargetView, ID3D11Texture2D,
};

/// What a drawer needs to draw into the frame.
pub struct GlassFrame<'a> {
    pub device: &'a ID3D11Device,
    pub context: &'a ID3D11DeviceContext,
    /// The frame so far. It can be copied from, but not sampled.
    pub target: &'a ID3D11Texture2D,
    pub target_view: &'a ID3D11RenderTargetView,
    pub depth_view: &'a ID3D11DepthStencilView,
    /// Covers the window, with the depth this batch is drawn at.
    pub viewport: D3D11_VIEWPORT,
}

/// Draws the glass items of a scene.
///
/// A drawer may change any pipeline state except shader resources 2 and 3,
/// constant buffers 0 and 1, and the rasterizer state. The renderer restores the
/// render target and viewport itself.
pub trait GlassDrawer {
    /// Called once before the first batch of a frame that has glass.
    fn begin_frame(&mut self, frame: &GlassFrame<'_>) -> Result<()>;

    /// Draws items that don't overlap each other over what is in the frame.
    fn draw(&mut self, frame: &GlassFrame<'_>, items: &[PaintGlass]) -> Result<()>;

    /// Called after the last batch of a frame that has glass.
    fn end_frame(&mut self, frame: &GlassFrame<'_>) -> Result<()>;
}

/// Creates a drawer for a device. Called again after the device is lost.
pub type GlassDrawerFactory = fn(&ID3D11Device) -> Result<Box<dyn GlassDrawer>>;

static FACTORY: OnceLock<GlassDrawerFactory> = OnceLock::new();

/// Installs the drawer used by every window. Later calls have no effect.
pub fn install_glass_drawer(factory: GlassDrawerFactory) {
    FACTORY.set(factory).ok();
}

pub(crate) fn create_drawer(device: &ID3D11Device) -> Result<Box<dyn GlassDrawer>> {
    let factory = FACTORY
        .get()
        .ok_or_else(|| anyhow::anyhow!("no glass drawer was installed"))?;
    factory(device)
}
