//! GPU load and temperature through the kernel-mode thunks of `gdi32` (`docs/status-items-extra.md` 6.1): vendor
//! neutral, no admin rights, no vendor library.
//!
//! Load: `D3DKMTQueryStatistics` gives, per engine ("node") of the adapter, the time it ran in 100 ns units. A node's
//! load is the growth of that counter over the wall time; the GPU load is the busiest node (Task Manager's overall
//! figure). Temperature: `D3DKMTQueryAdapterInfo` with `KMTQAITYPE_ADAPTERPERFDATA`, in deci-Celsius, filled by the
//! driver (WDDM 2.4 and later).

use std::time::Instant;

use windows::Wdk::Graphics::Direct3D::{
    D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo, D3DKMTQueryStatistics,
    D3DKMT_ADAPTER_PERFDATA, D3DKMT_ADAPTER_PERFDATACAPS, D3DKMT_CLOSEADAPTER,
    D3DKMT_OPENADAPTERFROMLUID, D3DKMT_QUERYADAPTERINFO, D3DKMT_QUERYSTATISTICS,
    D3DKMT_QUERYSTATISTICS_ADAPTER, D3DKMT_QUERYSTATISTICS_NODE, KMTQAITYPE_ADAPTERPERFDATA,
    KMTQAITYPE_ADAPTERPERFDATA_CAPS,
};
use windows::Win32::{
    Foundation::LUID,
    Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIFactory6,
        DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    },
};

/// Wall time as the unit of the nodes' running time (100 ns).
const TICKS_PER_SECOND: f64 = 10_000_000.0;
/// The highest temperature taken as real, in deci-Celsius (a driver that fills garbage is not believed).
const MAX_DECI_C: u32 = 2000;
/// The graph's top when the driver reports no maximum.
pub(super) const DEFAULT_MAX_C: f32 = 100.0;

/// Deci-Celsius as degrees; `None` for 0 ("not reported") and for a value no GPU has.
pub(super) fn celsius(deci: u32) -> Option<f32> {
    (deci != 0 && deci <= MAX_DECI_C).then(|| deci as f32 / 10.0)
}

/// One node's load in percent: its running time grew by `run_now - run_before` over `wall_ticks` of wall time.
/// `None` when the counter went backwards (a driver reset) or no time passed.
fn node_load(run_before: i64, run_now: i64, wall_ticks: f64) -> Option<f32> {
    if run_now < run_before || wall_ticks <= 0.0 {
        return None;
    }
    Some((100.0 * (run_now - run_before) as f64 / wall_ticks).clamp(0.0, 100.0) as f32)
}

/// The load over time: the nodes' running times at the previous read, and the last value.
#[derive(Debug, Default)]
pub(super) struct Gpu {
    prev: Option<(Vec<i64>, Instant)>,
    last: Option<f32>,
}

impl Gpu {
    /// The busiest node's load since the previous call. `None` for the first call (it only sets the baseline). When a
    /// counter went backwards, or the node count changed, the baseline restarts and the call returns the last value.
    pub fn step(&mut self, runs: &[i64], at: Instant) -> Option<f32> {
        let (before, before_at) = self.prev.replace((runs.to_vec(), at))?;
        let wall = at.saturating_duration_since(before_at).as_secs_f64() * TICKS_PER_SECOND;
        let loads: Option<Vec<f32>> = if before.len() == runs.len() {
            before
                .iter()
                .zip(runs)
                .map(|(&b, &n)| node_load(b, n, wall))
                .collect()
        } else {
            None
        };
        if let Some(max) = loads.and_then(|l| l.into_iter().reduce(f32::max)) {
            self.last = Some(max);
        }
        self.last
    }

    /// Forgets the baseline and the last value (sampling paused, or the adapter changed).
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

// --- the adapter ----------------------------------------------------------------------------------------------------

/// The adapter the values come from: the high-performance one (the one games use), open for the kernel thunks.
pub(super) struct Adapter {
    pub name: String,
    luid: LUID,
    handle: u32,
    /// Engines the adapter has (0: no load can be read).
    pub nodes: u32,
    /// The top of the temperature graph in degrees, from the driver's caps (`None`: not reported).
    pub temp_max_c: Option<f32>,
}

impl Drop for Adapter {
    fn drop(&mut self) {
        let close = D3DKMT_CLOSEADAPTER {
            hAdapter: self.handle,
        };
        // SAFETY: closes the handle `D3DKMTOpenAdapterFromLuid` gave this adapter.
        let _ = unsafe { D3DKMTCloseAdapter(&close) };
    }
}

/// The DXGI adapter games run on: the high-performance one, else the first hardware adapter. Enumerating adapters can
/// wake a discrete card: call it off the UI thread.
fn pick_dxgi() -> Option<IDXGIAdapter1> {
    // SAFETY: plain factory calls; every interface is a COM reference released on drop.
    unsafe {
        let factory = CreateDXGIFactory1::<IDXGIFactory1>().ok()?;
        let hardware = |a: &IDXGIAdapter1| {
            a.GetDesc1()
                .is_ok_and(|d| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
        };
        if let Ok(f6) = windows::core::Interface::cast::<IDXGIFactory6>(&factory) {
            let best = f6
                .EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                    0,
                    DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                )
                .ok();
            if let Some(a) = best.filter(hardware) {
                return Some(a);
            }
        }
        (0..)
            .map_while(|i| factory.EnumAdapters1(i).ok())
            .find(hardware)
    }
}

impl Adapter {
    /// Picks the adapter and opens it. `None` (with the reason logged) when there is none, it cannot be opened, or it
    /// reports no node.
    pub fn open() -> Option<Self> {
        let dxgi = pick_dxgi()?;
        // SAFETY: a plain call on a live adapter.
        let desc = unsafe { dxgi.GetDesc1() }.ok()?;
        let len = desc.Description.iter().position(|&c| c == 0);
        let name =
            String::from_utf16_lossy(&desc.Description[..len.unwrap_or(desc.Description.len())])
                .trim()
                .to_owned();
        let mut open = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: desc.AdapterLuid,
            ..Default::default()
        };
        // SAFETY: `open` is a valid in/out structure.
        let status = unsafe { D3DKMTOpenAdapterFromLuid(&mut open) };
        if status.0 < 0 {
            log::warn!(
                "stats: D3DKMTOpenAdapterFromLuid({name}) failed: {:#x}",
                status.0
            );
            return None;
        }
        let mut adapter = Self {
            name,
            luid: desc.AdapterLuid,
            handle: open.hAdapter,
            nodes: 0,
            temp_max_c: None,
        };
        adapter.nodes = adapter.query_node_count();
        if adapter.nodes == 0 {
            log::warn!(
                "stats: {} reports no GPU engine: GPU load left out",
                adapter.name
            );
        }
        adapter.temp_max_c = adapter.query_temp_max();
        Some(adapter)
    }

    /// Engines the adapter has; 0 when the query fails.
    fn query_node_count(&self) -> u32 {
        let query = Box::new(D3DKMT_QUERYSTATISTICS {
            Type: D3DKMT_QUERYSTATISTICS_ADAPTER,
            AdapterLuid: self.luid,
            ..Default::default()
        });
        // SAFETY: `query` is a valid structure; the result union is read as the type that was asked for.
        unsafe {
            if D3DKMTQueryStatistics(&*query).0 < 0 {
                return 0;
            }
            query.QueryResult.AdapterInformation.NodeCount
        }
    }

    pub fn has_load(&self) -> bool {
        self.nodes > 0
    }

    /// The running time of every node (100 ns units); `None` when a query fails.
    pub fn node_runs(&self) -> Option<Vec<i64>> {
        let mut query = Box::new(D3DKMT_QUERYSTATISTICS {
            Type: D3DKMT_QUERYSTATISTICS_NODE,
            AdapterLuid: self.luid,
            ..Default::default()
        });
        let mut runs = Vec::with_capacity(self.nodes as usize);
        for node in 0..self.nodes {
            query.Anonymous.QueryNode.NodeId = node;
            // SAFETY: `query` is a valid structure; the result union is read as the type that was asked for.
            unsafe {
                if D3DKMTQueryStatistics(&*query).0 < 0 {
                    return None;
                }
                runs.push(
                    query
                        .QueryResult
                        .NodeInformation
                        .GlobalInformation
                        .RunningTime,
                );
            }
        }
        Some(runs)
    }

    /// The temperature in deci-Celsius as the driver reports it (0: not reported); `None` when the query is refused.
    pub fn temperature_deci(&self) -> Option<u32> {
        let mut data = D3DKMT_ADAPTER_PERFDATA::default();
        self.query_info(KMTQAITYPE_ADAPTERPERFDATA, &mut data)
            .then_some(data.Temperature)
    }

    fn query_temp_max(&self) -> Option<f32> {
        let mut caps = D3DKMT_ADAPTER_PERFDATACAPS::default();
        if self.query_info(KMTQAITYPE_ADAPTERPERFDATA_CAPS, &mut caps) {
            celsius(caps.TemperatureMax)
        } else {
            None
        }
    }

    fn query_info<T>(
        &self,
        kind: windows::Wdk::Graphics::Direct3D::KMTQUERYADAPTERINFOTYPE,
        data: &mut T,
    ) -> bool {
        let mut query = D3DKMT_QUERYADAPTERINFO {
            hAdapter: self.handle,
            Type: kind,
            pPrivateDriverData: (data as *mut T).cast(),
            PrivateDriverDataSize: std::mem::size_of::<T>() as u32,
        };
        // SAFETY: `data` is a valid, writable structure of the size given.
        unsafe { D3DKMTQueryAdapterInfo(&mut query) }.0 >= 0
    }
}
