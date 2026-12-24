//! Small wrappers around the Direct3D 11 objects the drawer uses.

use std::{marker::PhantomData, mem::size_of};

use anyhow::{Context as _, Result};
use bytemuck::Pod;
use windows::Win32::Graphics::{
    Direct3D11::*,
    Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC},
};

/// A texture that can be drawn into and read from.
pub struct Texture {
    pub texture: ID3D11Texture2D,
    pub target: Option<ID3D11RenderTargetView>,
    pub resource: Option<ID3D11ShaderResourceView>,
    pub width: u32,
    pub height: u32,
}

impl Texture {
    pub fn new(
        device: &ID3D11Device,
        format: DXGI_FORMAT,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width.max(1),
            Height: height.max(1),
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut texture = None;
        let mut target = None;
        let mut resource = None;
        unsafe {
            device.CreateTexture2D(&desc, None, Some(&mut texture))?;
            let texture = texture.as_ref().context("no texture")?;
            device.CreateRenderTargetView(texture, None, Some(&mut target))?;
            device.CreateShaderResourceView(texture, None, Some(&mut resource))?;
        }
        Ok(Self {
            texture: texture.context("no texture")?,
            target,
            resource,
            width: desc.Width,
            height: desc.Height,
        })
    }
}

/// A list of `T` that shaders can read. Grows when needed, never shrinks.
pub struct List<T> {
    buffer: ID3D11Buffer,
    pub view: Option<ID3D11ShaderResourceView>,
    capacity: usize,
    item: PhantomData<T>,
}

impl<T: Pod> List<T> {
    pub fn new(device: &ID3D11Device, capacity: usize) -> Result<Self> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: (size_of::<T>() * capacity) as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
            StructureByteStride: size_of::<T>() as u32,
        };
        let mut buffer = None;
        let mut view = None;
        unsafe {
            device.CreateBuffer(&desc, None, Some(&mut buffer))?;
            let buffer = buffer.as_ref().context("no buffer")?;
            device.CreateShaderResourceView(buffer, None, Some(&mut view))?;
        }
        Ok(Self {
            buffer: buffer.context("no buffer")?,
            view,
            capacity,
            item: PhantomData,
        })
    }

    pub fn write(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        items: &[T],
    ) -> Result<()> {
        if items.len() > self.capacity {
            *self = Self::new(device, items.len().next_power_of_two())?;
        }
        write(context, &self.buffer, items)
    }
}

pub fn constants<T: Pod>(device: &ID3D11Device) -> Result<ID3D11Buffer> {
    const { assert!(size_of::<T>().is_multiple_of(16)) };
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: size_of::<T>() as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut buffer = None;
    unsafe { device.CreateBuffer(&desc, None, Some(&mut buffer))? };
    buffer.context("no buffer")
}

/// Replaces the contents of a buffer, which must have room for `items`.
pub fn write<T: Pod>(
    context: &ID3D11DeviceContext,
    buffer: &ID3D11Buffer,
    items: &[T],
) -> Result<()> {
    let bytes: &[u8] = bytemuck::cast_slice(items);
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: a successful Map gives the buffer's full size, and callers check the room.
    unsafe {
        context.Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.pData.cast(), bytes.len());
        context.Unmap(buffer, 0);
    }
    Ok(())
}

/// A pair of shaders and how their output is mixed with what is there.
pub struct Pipeline {
    vertex: Option<ID3D11VertexShader>,
    fragment: Option<ID3D11PixelShader>,
    blend: Option<ID3D11BlendState>,
}

#[derive(Clone, Copy)]
pub enum Blend {
    Replace,
    /// The colour is already multiplied by its alpha.
    Over,
    Smallest,
}

impl Pipeline {
    pub fn new(
        device: &ID3D11Device,
        vertex_code: &[u8],
        fragment_code: &[u8],
        blend: Blend,
    ) -> Result<Self> {
        let mut desc = D3D11_BLEND_DESC::default();
        for target in &mut desc.RenderTarget {
            let (enabled, operation, destination) = match blend {
                Blend::Replace => (false, D3D11_BLEND_OP_ADD, D3D11_BLEND_ZERO),
                Blend::Over => (true, D3D11_BLEND_OP_ADD, D3D11_BLEND_INV_SRC_ALPHA),
                Blend::Smallest => (true, D3D11_BLEND_OP_MIN, D3D11_BLEND_ONE),
            };
            *target = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: enabled.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: destination,
                BlendOp: operation,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: destination,
                BlendOpAlpha: operation,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
        }
        let mut pipeline = Self {
            vertex: None,
            fragment: None,
            blend: None,
        };
        unsafe {
            device.CreateVertexShader(vertex_code, None, Some(&mut pipeline.vertex))?;
            device.CreatePixelShader(fragment_code, None, Some(&mut pipeline.fragment))?;
            device.CreateBlendState(&desc, Some(&mut pipeline.blend))?;
        }
        Ok(pipeline)
    }

    /// Draws `count` rectangles.
    pub fn draw(&self, context: &ID3D11DeviceContext, count: usize) {
        unsafe {
            context.VSSetShader(self.vertex.as_ref(), None);
            context.PSSetShader(self.fragment.as_ref(), None);
            context.OMSetBlendState(self.blend.as_ref(), None, u32::MAX);
            context.DrawInstanced(4, count as u32, 0, 0);
        }
    }
}

pub fn depth_state(device: &ID3D11Device, test: bool) -> Result<ID3D11DepthStencilState> {
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: test.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        // As in GPUI's renderer, greater is closer.
        DepthFunc: D3D11_COMPARISON_GREATER,
        ..Default::default()
    };
    let mut state = None;
    unsafe { device.CreateDepthStencilState(&desc, Some(&mut state))? };
    state.context("no depth state")
}

pub fn linear_sampler(device: &ID3D11Device) -> Result<ID3D11SamplerState> {
    let desc = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        MaxAnisotropy: 1,
        ComparisonFunc: D3D11_COMPARISON_ALWAYS,
        MaxLOD: D3D11_FLOAT32_MAX,
        ..Default::default()
    };
    let mut sampler = None;
    unsafe { device.CreateSamplerState(&desc, Some(&mut sampler))? };
    sampler.context("no sampler")
}

/// Measures how long the graphics chip works on a frame. Results arrive a few frames
/// late, so that asking never makes the app wait.
pub struct Timer {
    frames: Vec<TimedFrame>,
    current: usize,
}

struct TimedFrame {
    clock: ID3D11Query,
    start: ID3D11Query,
    end: ID3D11Query,
    pending: bool,
}

impl Timer {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let query = |kind| {
            let desc = D3D11_QUERY_DESC {
                Query: kind,
                MiscFlags: 0,
            };
            let mut query = None;
            unsafe { device.CreateQuery(&desc, Some(&mut query))? };
            query.context("no query")
        };
        let frames = (0..5)
            .map(|_| {
                Ok(TimedFrame {
                    clock: query(D3D11_QUERY_TIMESTAMP_DISJOINT)?,
                    start: query(D3D11_QUERY_TIMESTAMP)?,
                    end: query(D3D11_QUERY_TIMESTAMP)?,
                    pending: false,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self { frames, current: 0 })
    }

    /// Starts a frame and returns the milliseconds of an earlier one, if known by now.
    pub fn begin(&mut self, context: &ID3D11DeviceContext) -> Option<f32> {
        self.current = (self.current + 1) % self.frames.len();
        let frame = &mut self.frames[self.current];
        let milliseconds = frame.pending.then(|| frame.read(context)).flatten();
        unsafe {
            context.Begin(&frame.clock);
            context.End(&frame.start);
        }
        milliseconds
    }

    pub fn end(&mut self, context: &ID3D11DeviceContext) {
        let frame = &mut self.frames[self.current];
        unsafe {
            context.End(&frame.end);
            context.End(&frame.clock);
        }
        frame.pending = true;
    }
}

impl TimedFrame {
    fn read(&self, context: &ID3D11DeviceContext) -> Option<f32> {
        // GetData succeeds without filling anything in while the result isn't ready, so
        // the frequency stays 0.
        let mut clock = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default();
        let (mut start, mut end) = (0u64, 0u64);
        let flags = D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32;
        unsafe {
            context
                .GetData(
                    &self.clock,
                    Some((&raw mut clock).cast()),
                    size_of_val(&clock) as u32,
                    flags,
                )
                .ok()?;
            context
                .GetData(&self.start, Some((&raw mut start).cast()), 8, flags)
                .ok()?;
            context
                .GetData(&self.end, Some((&raw mut end).cast()), 8, flags)
                .ok()?;
        }
        if clock.Frequency == 0 || clock.Disjoint.as_bool() || start == 0 || end < start {
            return None;
        }
        Some(((end - start) as f64 * 1000.0 / clock.Frequency as f64) as f32)
    }
}
