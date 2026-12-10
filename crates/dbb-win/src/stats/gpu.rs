//! GPU load and temperature through the kernel-mode thunks of `gdi32` (`docs/status-items-extra.md` 6.1): vendor
//! neutral, no admin rights, no vendor library.
//!
//! Load: `D3DKMTQueryStatistics` gives, per engine ("node") of the adapter, the time it ran in 100 ns units. A node's
//! load is the growth of that counter over the wall time; the GPU load is the busiest node (Task Manager's overall
//! figure). Temperature: `D3DKMTQueryAdapterInfo` with `KMTQAITYPE_ADAPTERPERFDATA`, in deci-Celsius, filled by the
//! driver (WDDM 2.4 and later).

use std::time::{Duration, Instant};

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

/// A node's running time at one read.
pub(super) type NodeRun = (u32, i64);

/// A node that ran less than this share of the time since the last full scan (percent) and was not the busiest is not
/// read at every tick: it can only matter as the busiest node, and the scan finds it when it gets there. Measured on
/// an RTX 5080 at idle: the 3D engine 5 %, two video engines 3 %, thirteen more under 0.4 %.
const ACTIVE_MIN_PERCENT: f32 = 5.0;
/// The time between two full scans once the active set is known. A node that starts working meanwhile (a video
/// encoder, say) shows up in the load at the latest after this long.
const RESCAN: Duration = Duration::from_secs(20);
/// The time after the first read at which the active set is first decided.
const FIRST_SCAN: Duration = Duration::from_millis(400);

/// The load over time. Reading one node costs about 90 us of kernel time whatever the node, and most of an adapter's
/// engines (16 on an RTX 5080) never run, so only the **active** nodes are read at each tick. All nodes are read again
/// at the first read and then every [`RESCAN`]; the busiest node and the ones that ran at least
/// [`ACTIVE_MIN_PERCENT`] of the time since the previous full scan are the next active set. The value is still the
/// busiest node's load.
#[derive(Debug, Default)]
pub(super) struct Gpu {
    /// The nodes read at the previous tick, with the time of that read.
    prev: Option<(Vec<NodeRun>, Instant)>,
    /// The nodes read at the previous full scan, with the time of it.
    scan: Option<(Vec<NodeRun>, Instant)>,
    /// The nodes to read between full scans; empty until the first decision.
    active: Vec<u32>,
    last: Option<f32>,
}

impl Gpu {
    /// `true` when the next read must cover every node (the first reads, and every [`RESCAN`]).
    pub fn full_scan_due(&self, at: Instant) -> bool {
        let Some((_, scan_at)) = &self.scan else {
            return true;
        };
        let wait = if self.active.is_empty() {
            FIRST_SCAN
        } else {
            RESCAN
        };
        at.saturating_duration_since(*scan_at) >= wait
    }

    /// The nodes to read when no full scan is due.
    pub fn active(&self) -> &[u32] {
        &self.active
    }

    /// The busiest node's load since the previous call. `None` for the first call (it only sets the baseline). When a
    /// counter went backwards the baseline restarts and the call returns the last value. `runs` holds every node when
    /// `full` is set, else the [`Gpu::active`] ones.
    pub fn step(&mut self, runs: &[NodeRun], full: bool, at: Instant) -> Option<f32> {
        if full {
            self.rescan(runs, at);
        }
        let (before, before_at) = self.prev.replace((runs.to_vec(), at))?;
        let wall = at.saturating_duration_since(before_at).as_secs_f64() * TICKS_PER_SECOND;
        // A node that was not read at the previous tick has no baseline of that age: it does not count.
        let loads: Option<Vec<f32>> = runs
            .iter()
            .filter_map(|&(node, now)| {
                let (_, was) = before.iter().find(|(n, _)| *n == node)?;
                Some(node_load(*was, now, wall))
            })
            .collect();
        if let Some(max) = loads.and_then(|l| l.into_iter().reduce(f32::max)) {
            self.last = Some(max);
        }
        self.last
    }

    /// Decides the active set from a full scan: the nodes that ran at least [`ACTIVE_MIN_PERCENT`] of the time since
    /// the previous one, and the busiest node whatever its load (so the set is never empty). A counter that went
    /// backwards counts as 100 %.
    fn rescan(&mut self, runs: &[NodeRun], at: Instant) {
        if let Some((before, before_at)) = self.scan.replace((runs.to_vec(), at)) {
            let wall = at.saturating_duration_since(before_at).as_secs_f64() * TICKS_PER_SECOND;
            let loads: Vec<(u32, f32)> = runs
                .iter()
                .filter_map(|&(node, now)| {
                    let (_, was) = before.iter().find(|(n, _)| *n == node)?;
                    Some((node, node_load(*was, now, wall).unwrap_or(100.0)))
                })
                .collect();
            let busiest = loads.iter().max_by(|a, b| a.1.total_cmp(&b.1));
            let busiest = busiest.map(|(n, _)| *n);
            self.active = loads
                .iter()
                .filter(|(n, l)| *l >= ACTIVE_MIN_PERCENT || Some(*n) == busiest)
                .map(|(n, _)| *n)
                .collect();
        }
    }

    /// Forgets the baselines, the active set and the last value (sampling paused, or the adapter changed).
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

    /// The running time (100 ns units) of the given nodes, or of every node for `None`; `None` when a query fails.
    pub fn node_runs(&self, nodes: Option<&[u32]>) -> Option<Vec<NodeRun>> {
        let mut query = Box::new(D3DKMT_QUERYSTATISTICS {
            Type: D3DKMT_QUERYSTATISTICS_NODE,
            AdapterLuid: self.luid,
            ..Default::default()
        });
        let all: Vec<u32>;
        let nodes = match nodes {
            Some(nodes) => nodes,
            None => {
                all = (0..self.nodes).collect();
                &all
            }
        };
        let mut runs = Vec::with_capacity(nodes.len());
        for &node in nodes {
            if node >= self.nodes {
                return None;
            }
            query.Anonymous.QueryNode.NodeId = node;
            // SAFETY: `query` is a valid structure; the result union is read as the type that was asked for.
            unsafe {
                if D3DKMTQueryStatistics(&*query).0 < 0 {
                    return None;
                }
                runs.push((
                    node,
                    query
                        .QueryResult
                        .NodeInformation
                        .GlobalInformation
                        .RunningTime,
                ));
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
