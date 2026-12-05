# Third-party notices

desktop-but-better is licensed under GPL-3.0-only. It includes material derived from the
projects below. Their notices are kept here as their licenses require.

## liquid-glass-webgpu

- Project: https://github.com/arya3d/liquid-glass-webgpu
- Video: "WebGPU :: Re-Creating Apple's Liquid Glass" by arya 3d, https://www.youtube.com/watch?v=lq-ikfNVx7g
- License: MIT
- Fetched from the `main` branch (`src/glassPassShader.ts`, `src/glassUniforms.ts`, `src/GlassRenderer.ts`, `LICENSE`).

### Files in this repository derived from it

| File | Derived from | How |
|---|---|---|
| `crates/dbb-glass/shaders/reference.wgsl` | `src/glassPassShader.ts` | Line-for-line port of the WGSL. Only the unused second colour output (`mask`) is removed. |
| `crates/dbb-glass/shaders/glass.wgsl` | `src/glassPassShader.ts` | Rewrite in pixel units. Keeps the rounded-box SDF, the `lens_bend` profile, the red/blue split, Schlick Fresnel and the rim term. Edge ring, normal, specular and backdrop sampling are replaced. |
| `crates/dbb-glass/src/reference/params.rs` | `src/glassUniforms.ts` | Default values and the 15-float uniform packing of the reference (`RefParams`). |
| `crates/dbb-glass/src/params/mod.rs` | `src/glassUniforms.ts` | Default shape values of `GlassParams` (listed to be safe). |
| `crates/dbb-glass/src/reference/mod.rs`, `crates/dbb-glass/src/renderer.rs` | `src/GlassRenderer.ts` | Pipeline, sampler and uniform-buffer layout of the glass pass. |

### Credits listed by liquid-glass-webgpu

- Inigo Quilez, for the rounded box signed distance: https://iquilezles.org/articles/distfunctions2d/
- Christophe Schlick, for the Fresnel approximation, from "An Inexpensive BRDF Model for Physically-based Rendering" (1994)

The upstream README also credits html2canvas-pro (yorickshan) and Apple (the Liquid Glass design).
Neither is used or included here.

### License text

```
MIT License

Copyright (c) 2026 arya3d

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## JetBrainsMono Nerd Font Mono

The text of the top bar, the dock labels and the menus is drawn in this font. It is bundled in the binary and loaded for the running process only; nothing is installed on the system.

- Name: JetBrainsMono Nerd Font Mono (files `JetBrainsMonoNerdFontMono-Regular.ttf`, `-SemiBold.ttf`, `-Bold.ttf`)
- Version: Nerd Fonts v3.5.1, font version 2.304
- License: SIL Open Font License 1.1 (full text and copyright line in `crates/dbb-win/fonts/OFL.txt`)
- Source: https://github.com/ryanoasis/nerd-fonts/releases/tag/v3.5.1 (asset `JetBrainsMono.zip`)
- Upstream font: JetBrains Mono, Copyright 2020 The JetBrains Mono Project Authors, https://github.com/JetBrains/JetBrainsMono
- Patch notice: this is the Nerd Fonts patched version of JetBrains Mono (the "Mono" variant, with single-width icons added from several icon sets). The patching is by the Nerd Fonts project (https://github.com/ryanoasis/nerd-fonts). The licenses of the added icon sets are listed in `crates/dbb-win/fonts/NERD-FONTS-README.md`.
- The font files are not modified here. They are shipped as downloaded.