# Windows glass material review (Issue #1)

## Reproduction and scope

For a saved user preset with baseStyle J, model serpantinum and a small grain override, desktop-shell WebGL and the editor select the Serpantinum algorithm, inheriting J's numeric values. At handoff 49b7159 the native constant buffer carried **both** Glasswork and Serpantinum. The HLSL configurable path therefore used J's inward-edge ray and cross-shaped blur while applying only part of the intended pearl treatment. A custom preset with no model must still inherit J's Glasswork algorithm; a stock J must not change.

Run `cargo test --locked -p prismglass-desktop --test material_model_parity` with Node.js on PATH. This runs the actual Rust encoder and the shared JS catalog, comparing 24 fields and three model flags on stock A–J, edited built-ins, rounded / J-based inherited and Serpantinum custom materials, plus legacy and invalid selections (63 inputs, including unchanged numeric sliders). It verifies semantics only. To compare displayed pixels use the same version, theme, wallpaper, monitor coordinates, DPI, pointer position and material. Compare native D3D11 and WebView2 at rest and during interaction; retain their separate images/logs from a clean test desktop. No Windows visual, hardware or acceptable-error claim is made by this matrix.

### Synthetic WebGL readback, independent of native display validation

An I-derived preset can explicitly select Serpantinum while leaving all numeric values unchanged. Both native and WebGL previously routed it through the classic shader, bypassing the explicit model. Run `python rust/desktop/tests/test_material_pixels.py [chromium-path]` with Playwright installed. It uses only a generated 144×96 texture, draws the actual checked-in WebGL shader and reads its test canvas, not the screen. In Chromium 143 with ANGLE/Vulkan SwiftShader, changing just that model originally changed **0** pixels in Sky and **0** in Astro. With the fix it changed **7,542** and **7,537** pixels respectively. Across that change each of the ten stock materials retained its previous readback hash in both themes, and aliases of stock I/J with no model or numeric edit remain byte-identical to their originals. Pixel counts are fixture results, not portable golden thresholds. This does not compare a D3D frame or establish native Windows visual equivalence.

### High-DPI workbench optics

The workbench now explicitly supplies its pixels-per-DIP alongside its physical canvas dimensions. Keep wallpaper origin/UVs, native hit tests, noise registration, and the antialiasing band in physical pixels; evaluate bevel, diffusion, displacement and pointer reach in DIPs. Layouts without this opt-in retain the legacy physical-pixel Dock/desktop path. The native D3D11 implementation already distinguishes ordinary DIP-scaled regions from physical-pixel Dock regions. This change only addresses the WebGL side.

`test_material_pixels.py` compares the same generated texture and DIP-sized Sky card rendered at 100%, 150% and 200%, sampling matching positions with bilinear interpolation. Mean absolute RGB-channel error against the 100% fixture (from 0 to 255; lower is closer):

| Preset | 150% prior → corrected | 200% prior → corrected |
| --- | ---: | ---: |
| B (frost) | 9.99 → 2.70 | 10.16 → 2.49 |
| E (dispersion) | 33.11 → 7.42 | 30.44 → 6.66 |
| F (milky) | 13.84 → 2.92 | 11.94 → 2.82 |
| I (classic) | 5.93 → 5.07 | 10.42 → 4.42 |
| J (Glasswork) | 11.66 → 4.85 | 15.60 → 4.75 |

These are synthetic Linux/Chromium 143 SwiftShader measurements, not DWM results or a promise of zero error: resampling, physical grain and antialiasing differ across resolutions. The test checks the explicit DIP treatment against an equal-resolution unscaled control. A real internal 150% and external 100% display are still required for end-to-end registration, native compositor, drag and occlusion evidence.

### Embedded editor when the workbench pauses

`python rust/desktop/tests/test_editor_pause.py [chromium-path]` opens the actual workspace and embedded editor against an in-memory wallpaper. Before the fix, in-app reduced motion stopped CSS transitions but the editor still submitted 23 WebGL frames and uploaded the scene texture 23 times in one 500 ms observation. The host forwards in-app reduced-motion, manual-pause and runtime pause separately from page visibility, and the editor itself observes the OS media query even while the parent RAF is held: a visible editor can still draw a changed preset once. After settling, each tested pause mode produced **zero editor frames and zero scene uploads** during the 500 ms observation. The test confirms a last static repaint before checking each 500 ms quiet window, with timer-based observation even when the parent RAF is held. Clearing host or OS pause restores animation only if the effective policy permits it; an OS change is never persisted in the editor's local toggle. Counters are renderer work submitted in a headless browser, not whole-process CPU/GPU power, compositor or physical presentation timings.

## Reference decisions

The release comparator is the [2.0.1 material catalog](https://github.com/liburce0412-alt/prismglass-desktop/blob/a299711/src/LiquidDesktop/glass-materials.js) and [renderer](https://github.com/liburce0412-alt/prismglass-desktop/blob/a299711/src/LiquidDesktop/glass-renderer.js). The Rust handoff adds a desktop-specific text treatment; this is not a feature of the release comparator. This change preserves existing numbers and fixes model choice, not the appearance of stock presets.

| Reference inspected | Applicable idea and disposition |
| --- | --- |
| WacOS [GPU](https://github.com/renzyxreal/WacOS/blob/938a8dd050742915da6a25122fb63ea64e3ed103/rust-teste/comum/src/liquido_gpu.rs) | Compare silhouette normals, per-channel refraction, smooth field unions and six-level texture filtering with PrismGlass `optical.hlsl`. They are not identical pipelines. No field-union or half-resolution pass was enabled: adjacent surfaces can use distinct HWNDs/occlusion and a lower-resolution target may soften 1-pixel edges. Test seams and frame timing on mixed-DPI hardware before adopting either. |
| WacOS [motion/tint](https://github.com/renzyxreal/WacOS/blob/938a8dd050742915da6a25122fb63ea64e3ed103/rust-teste/comum/src/liquido.rs) and [settings controls](https://github.com/renzyxreal/WacOS/blob/938a8dd050742915da6a25122fb63ea64e3ed103/rust-teste/apps/ajustes/src/liq.rs) | Thumb springs and local pressed optics are a comparison for sliders and switches. PrismGlass uses its own motion, CSS controls, user-configured reduced motion and shader constants. Per-control lens rendering still needs cost, clipping and contrast comparisons; no upstream source copied. |
| Serpantinum [LiquidGlass.qml](https://github.com/ilyamiro/serpantinum/blob/1d66ea8a6c1ad083c06436241842225063590608/src/quickshell/reusables/display/LiquidGlass.qml) and [fragment shader](https://github.com/ilyamiro/serpantinum/blob/1d66ea8a6c1ad083c06436241842225063590608/src/assets/shaders/effects/liquid_glass.frag) | Compare adjustable frost, rim, saturation, dispersion and constrained background mapping. The local `workspace/extension.js` preset uses PrismGlass parameters, not upstream preset-file compatibility. Keep the local selector consistent across editor, workbench and native surfaces. |

When checked, `git ls-remote --symref https://github.com/renzyxreal/WacOS.git HEAD refs/heads/main` resolved both HEAD and main to the pinned 938a8dd050742915da6a25122fb63ea64e3ed103: no later main delta to import. Serpantinum master resolved to 1d66ea8a6c1ad083c06436241842225063590608. Reference only; WacOS carries its [source-available license](https://github.com/renzyxreal/WacOS/blob/938a8dd050742915da6a25122fb63ea64e3ed103/LICENSE); Serpantinum carries [AGPL v3](https://github.com/ilyamiro/serpantinum/blob/1d66ea8a6c1ad083c06436241842225063590608/LICENSE.md). No code, assets or shaders from those projects were added. Existing PrismGlass notices remain in place.

An unchanged host save echo previously caused an extra static draw and scene upload after the editor became idle. A controlled test at `74abe6e` holds only the parent RAF until a real preset edit commits one frame, then delivers the identical optimistic echo and acknowledgement during the monitored window. The baseline submitted two duplicate frames and uploads; idempotent visual-state updates leave the existing frame untouched, and the fixed status text updates without repainting the glass. A real preset change from either the editor or the host still submits one interactive frame, then a full 500 ms with zero additional frames and uploads. These are synthetic Chromium renderer counters, not physical Windows GPU measurements.
