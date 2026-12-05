# Refraction GPU cost, 2026-12-05 (branch `refr-gpu`)

Question (owner): can refraction take less GPU. Short answer: the pixel work is already negligible; what costs is the
number of GPU submissions per frame, and one of them is gone.

## Method

`spikes/live-backdrop` (release, mirror-thumbs, dock glass 790x79, region 822x111, 240 Hz secondary monitor, `--fps-cap 60`),
a topmost `m2h stage` window behind the glass changing colour 60 times a second, `\GPU Engine(*)\Utilization Percentage` of
the spike's pid over 20 s, 1 s samples, 8 s after the start. The owner used the PC all along, so `dwm.exe` (4 to 9 % from
other windows) cannot be resolved to 0.1 points and is not reported. Idle (a static opaque cover behind the glass): the
spike's 3D engine reads 0.000 to 0.006 %, nothing to cut. The product could not be run standalone (the owner's
`dbb-shell` holds the single-instance mutex); the numbers are the spike's, which runs the same `dbb_win::backdrop` code and
the same glass passes.

## Where the GPU time goes (60 Hz animation behind the dock, 3D engine of the process)

| What | 3D engine |
|---|---|
| baseline, 3 runs | 1.108, 1.136, 1.127 % (about 180 us of engine time per presented frame) |
| GPU time of the three glass passes (timestamp queries) | blur H 5.4 us, blur V 2.3 us, glass 2.4 us: **about 10 us per frame** |
| `--passthrough` (no blur, no glass shader) | 1.061 % |
| `--pixel-gate off` | 0.970 % (the gate costs about 0.14 points while every frame changes) |
| no render at all (capture, gate, ring copy, upload copy) | 0.951 % |
| no upload copy (capture and render only) | 1.025 % |
| capture only (gate, ring copy) | 0.572 % |
| top bar region 2580x57 (0.15 Mpx) instead of the dock region (0.09 Mpx) | 1.373 % |

Reading: the blur and the glass shader are 10 us of about 180; decimation, tap count, Kawase or a lower capture
resolution would save a few microseconds per frame at most. Removing a pass or a copy does not remove its share
of the total: the numbers fit a fixed cost of roughly 30 to 80 us of engine time per GPU submission (inferred from the rows
above, not measured per packet).
The region size matters only a little (the top bar is 1.6 times the pixels and 1.2 times the cost).

## Changed

- The copy of a ring frame into the glass's backdrop texture is recorded into the encoder of the frame that draws it
  (`GpuFrame::copy_to`, `glass_window::gpu::Render::upload` / `present`) instead of a submit of its own: three GPU
  packets a frame instead of four. A frame replaced by a newer one before it is drawn is never copied. Anything that reads the
  backdrop texture in between (the scheme's luma read) flushes the pending copy first. Spike glass does the same.

| 60 Hz animation, 3D engine of the spike | before | after |
|---|---|---|
| run 1 / run 2 | 1.133 / 1.155 % | 1.076 / 1.104 % (-4 to -7 %) |

`--test drag --fps-cap 60`: same numbers before and after (lag p50 2, p95 4, max 5 frames at 240 Hz; 98 and 100 steps
matched; both fail the 60 fps-cap gate on this 240 Hz monitor the same way, by design of the cap).

## Tried or measured, not done

- Lower capture resolution, higher blur decimation, Kawase: the passes are 10 us a frame; a lower capture resolution
  would also soften the lens and edge-light zones. No gain worth a look change.
- Skip the blur when only the overlay changed: the blur is 8 us of the frame and, while the dock magnifies, the region
  changes every frame anyway.
- Gate and ring copy in one packet: the gate is 0.14 points, a merged packet would save about half and needs the slot to be
  taken before the gate decides (a dropped frame then wastes a copy and a slot). Not done: risk to the newest-frame-wins and
  drag latency behaviour for about 0.05 points.
- Fewer or smaller ring textures: 4 slots of 0.36 MB; the +17 MB of GPU memory is the two devices, not the textures.
- Releasing the capture device while suspended, the 72 wake-ups a second: CPU and driver, not GPU; not measurable on a
  desktop where another program redraws behind the dock all the time (a maximised Chrome window behind the region cost
  0.52 % in the spike with 2 frames presented in 45 s: capture and gate only; the spike's capture interval is 1 ms, the
  product's is longer, so this is an upper bound).
