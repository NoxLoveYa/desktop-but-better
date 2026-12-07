//! [`GpuHandles`]: the glass's wgpu device as a source sees it.
//!
//! The `unsafe` here is the hal access, with a SAFETY comment.

use windows::Win32::{Foundation::LUID, Graphics::Direct3D12::ID3D12Device};

use crate::backdrop::{
    error::{BackdropError, Result},
    holders::HolderToken,
};

/// The glass's wgpu device: what a source needs to import textures into it. (The glass orders the
/// reads itself, through its own queue: [`GpuFrame::wait_for_capture`](super::GpuFrame::wait_for_capture).)
#[derive(Clone, Debug)]
pub struct GpuHandles {
    /// The device the glass renders on; it must be a DX12 device.
    pub device: wgpu::Device,
    /// Counts this copy as a holder of the device for the app, which replaces a lost device only when no holder is left
    /// ([`crate::backdrop::holders`]). `None` for tools and tests that never lose their device.
    pub token: Option<HolderToken>,
}

impl GpuHandles {
    /// wgpu's `ID3D12Device`, as a new COM reference.
    pub(super) fn d3d12_device(&self) -> Result<ID3D12Device> {
        // SAFETY: `as_hal` hands out the live hal device behind a guard; we only clone the COM
        // pointer out of it and do not keep the guard.
        let hal = unsafe { self.device.as_hal::<wgpu::hal::api::Dx12>() }.ok_or(
            BackdropError::Unsupported("the glass device is not a DX12 device"),
        )?;
        Ok(hal.raw_device().clone())
    }

    /// The adapter wgpu renders on: the capture device must be created on the same one.
    pub fn adapter_luid(&self) -> Result<LUID> {
        // SAFETY: `GetAdapterLuid` has no preconditions on a live device.
        Ok(unsafe { self.d3d12_device()?.GetAdapterLuid() })
    }
}
