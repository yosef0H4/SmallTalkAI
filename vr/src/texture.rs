//! Brings pixels to SteamVR. On Windows only the rows that changed go to the graphics card.
use crate::openvr::{OpenVr, Overlay};
use anyhow::Result;

/// A picture as SteamVR wants it: from 0xAARRGGBB to red, green, blue and alpha.
fn swapped(pixels: &[u32]) -> impl Iterator<Item = u32> + '_ {
    pixels
        .iter()
        .map(|p| (p & 0xff00_ff00) | ((p >> 16) & 0xff) | ((p & 0xff) << 16))
}

/// The same, as bytes.
pub fn bytes(pixels: &[u32]) -> Vec<u8> {
    swapped(pixels).flat_map(u32::to_le_bytes).collect()
}

#[cfg(windows)]
pub use direct3d::{Card, Texture};

#[cfg(windows)]
mod direct3d {
    use super::*;
    use anyhow::Context;
    use windows::core::Interface;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1};

    /// The headset's graphics card.
    pub struct Card {
        device: ID3D11Device,
        context: ID3D11DeviceContext,
    }
    impl Card {
        pub fn new(vr: &OpenVr) -> Result<Self> {
            // SAFETY: plain calls whose results are checked.
            unsafe {
                let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
                let adapter: IDXGIAdapter = factory.EnumAdapters(vr.adapter())?;
                let (mut device, mut context) = (None, None);
                D3D11CreateDevice(
                    &adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    // One thread uses it, so it needs no locks and no thread of its own.
                    D3D11_CREATE_DEVICE_SINGLETHREADED
                        | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )?;
                Ok(Self {
                    device: device.context("no Direct3D device")?,
                    context: context.context("no Direct3D context")?,
                })
            }
        }
    }

    pub struct Texture {
        texture: ID3D11Texture2D,
        size: (u32, u32),
        rows: Vec<u32>,
    }
    impl Texture {
        pub fn new(card: &Card, wide: u32, high: u32) -> Result<Self> {
            let look = D3D11_TEXTURE2D_DESC {
                Width: wide,
                Height: high,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..Default::default()
            };
            let mut texture = None;
            // SAFETY: the description is complete, and there are no first pixels.
            unsafe {
                card.device
                    .CreateTexture2D(&look, None, Some(&mut texture))?;
            }
            Ok(Self {
                texture: texture.context("no texture")?,
                size: (wide, high),
                rows: Vec::new(),
            })
        }
        /// `pixels` is the whole picture; only `rows` changed since the last time.
        pub fn show(
            &mut self,
            vr: &OpenVr,
            card: &Card,
            overlay: Overlay,
            pixels: &[u32],
            rows: (u32, u32),
        ) -> Result<()> {
            let (wide, high) = self.size;
            let (top, bottom) = (rows.0.min(high), rows.1.min(high));
            if top >= bottom {
                return Ok(());
            }
            self.rows.clear();
            self.rows.extend(swapped(
                &pixels[(top * wide) as usize..(bottom * wide) as usize],
            ));
            let area = D3D11_BOX {
                left: 0,
                top,
                front: 0,
                right: wide,
                bottom,
                back: 1,
            };
            // SAFETY: the box is inside the texture, and `rows` holds exactly its pixels.
            unsafe {
                card.context.UpdateSubresource(
                    &self.texture,
                    0,
                    Some(&area),
                    self.rows.as_ptr().cast(),
                    wide * 4,
                    0,
                );
                card.context.Flush();
            }
            vr.set_texture(overlay, self.texture.as_raw())
        }
    }
}

#[cfg(not(windows))]
pub use plain::{Card, Texture};

#[cfg(not(windows))]
mod plain {
    use super::*;

    pub struct Card;
    impl Card {
        pub fn new(_: &OpenVr) -> Result<Self> {
            Ok(Self)
        }
    }
    pub struct Texture {
        size: (u32, u32),
    }
    impl Texture {
        pub fn new(_: &Card, wide: u32, high: u32) -> Result<Self> {
            Ok(Self { size: (wide, high) })
        }
        pub fn show(
            &mut self,
            vr: &OpenVr,
            _: &Card,
            overlay: Overlay,
            pixels: &[u32],
            _: (u32, u32),
        ) -> Result<()> {
            vr.set_pixels(overlay, &bytes(pixels), self.size.0, self.size.1)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn red_stays_red() {
        let pixel = super::swapped(&[0x80_11_22_33]).next().unwrap();
        assert_eq!(pixel.to_le_bytes(), [0x11, 0x22, 0x33, 0x80]);
    }
}
