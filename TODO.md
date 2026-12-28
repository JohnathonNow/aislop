# TODO — Feature & Improvement Suggestions

1. [x] **Clip Speed, Reverse Playback & Freeze Frames**
   - Added per-clip playback rate (`0.1x`–`8.0x`), reverse playback, and "Insert Freeze Frame at Playhead" for video and audio clips (`src/model.rs`, `src/compositor.rs`, `src/audio.rs`, `src/ui/inspector.rs`, `src/ui/timeline.rs`).

2. [x] **Multi-Clip Selection, Copy/Paste/Duplicate & Ripple Editing**
   - Added multi-clip selection (`Shift+Click`, marquee drag, `Ctrl+A`, synchronized multi-clip move), `Ctrl+C` / `Ctrl+V` / `Ctrl+D` copy/paste/duplicate, and Ripple Delete (`Shift+Delete`) + Ripple Trim mode (`src/ui/mod.rs`, `src/ui/timeline.rs`, `src/model.rs`).

3. [x] **Crop, Feathered Shape Masks & Layer Blend Modes**
   - Added per-clip normalized edge cropping, feathered rectangle/ellipse/inverted masks, and 6 compositing blend modes (`Normal`, `Multiply`, `Screen`, `Overlay`, `Add`, `Difference`) (`src/model.rs`, `src/compositor.rs`, `src/ui/inspector.rs`).

4. [x] **Timeline Markers, In/Out Work Area & Range Export**
   - Added named, color-coded timeline markers (`M`), draggable In/Out work-area bounds (`I` / `O` / `Alt+X`) with scoped playback looping, and "Export Work Area Only" across all native and WebAssembly exporters (`src/model.rs`, `src/ui/timeline.rs`, `src/ui/mod.rs`, `src/export.rs`).

5. [x] **Streaming Audio Engine, Volume Envelopes & Live VU Meter**
   - Upgraded native playback to chunked streaming audio (`play_streaming`), added keyframeable volume/pan envelopes and per-clip 3-band EQ / noise gate / compressor, and added a live stereo L/R VU peak meter in the transport bar (`src/audio.rs`, `src/model.rs`, `src/ui/preview.rs`, `src/ui/inspector.rs`).

6. [x] **Subtitles & Captions (SRT / WebVTT Import & Export)**
   - Added `src/subtitles.rs` with `.srt` and `.vtt` parsing/formatting, caption style presets (`Classic Bottom-Third`, `Yellow Cinema`, `High-Contrast Box`), bulk time-shift controls, drag-and-drop import, and desktop/WASM export (`src/subtitles.rs`, `src/ui/media_bin.rs`, `src/ui/mod.rs`).

7. [x] **On-Canvas Transform Gizmos & Alignment Guides**
   - Added interactive bounding-box corner scale handles, a rotation handle knob, magnetic snap-to-center/thirds guide lines, and toggleable Rule-of-Thirds & Action/Title Safe Zone overlays on the preview canvas (`src/ui/preview.rs`, `src/ui/mod.rs`).

8. [x] **Keyframed Video Effects & Timeline Keyframe Editor**
   - Added animated wet/dry `EffectMixKeyframe` support on `VideoEffect` and an expandable interactive Keyframe Lane (`KF Lane`) in the timeline to seek, drag-retime, change easing, or delete Motion, Effect Mix, and Audio Volume keyframes (`src/model.rs`, `src/effects.rs`, `src/ui/timeline.rs`, `src/ui/inspector.rs`).

9. [x] **Multi-Threaded Compositing, Export Parallelization & Preview Frame Cache**
   - Added zero-dependency native row-level multi-threading (`std::thread::scope`) in `src/compositor.rs`, parallel multi-frame batch rendering across all native exporters (`src/export.rs`), and a revision-keyed LRU `PreviewFrameCache` (`src/ui/mod.rs`).

10. [x] **Auto-Save Recovery, Missing-Media Relinking & Bundled Project Archives**
    - Added periodic desktop crash-recovery auto-save with startup restore banner, a "Relink Missing Media" modal with per-file and batch folder relinking, and self-contained `.rve.zip` project bundle export/import for desktop and WebAssembly (`src/media.rs`, `src/export.rs`, `src/ui/mod.rs`).

11. [x] **Adjustment Layers & Track-Level Effect Stacks**
    - Added `ClipContent::Adjustment` clips and per-`Track` video effect stacks (`Track::effects`) with mask/crop/blend-mode/transition compositing, `+ Adjustment Layer` creation in the Media Bin, and a dedicated Track Inspector opened via track-header `FX` buttons (`src/model.rs`, `src/compositor.rs`, `src/ui/media_bin.rs`, `src/ui/inspector.rs`, `src/ui/timeline.rs`).

12. [x] **Color Grading Suite: Lift/Gamma/Gain Wheels, RGB Curves, 3D LUTs & Video Scopes**
    - Added `ColorWheels` (interactive 2D Lift/Gamma/Gain wheels + master luminance & saturation), `RgbCurves` (interactive 5-point Luma/R/G/B Catmull-Rom spline curves), `Lut3D` (trilinear `.cube` 3D LUT parser + built-in cinema LUT presets), and a dockable live `Scopes` monitor (RGB/Luma Histogram, Luma Waveform, and Cb/Cr Vectorscope) (`src/model.rs`, `src/effects.rs`, `src/ui/inspector.rs`, `src/ui/preview.rs`, `src/ui/mod.rs`).

13. [x] **Speed Ramps (Keyframed Time Remapping) & Frame Blending**
    - Added keyframeable `SpeedKeyframe` speed-ramp curves with closed-form analytical source-time integration, clip-split preservation, Inspector presets (`Slow-Mo Dip`, `Fast -> Slow`), a `Speed` keyframe lane in the timeline `KF Lane`, and linear inter-frame `frame_blending` for smooth slow-motion (`src/model.rs`, `src/media.rs`, `src/compositor.rs`, `src/ui/inspector.rs`, `src/ui/timeline.rs`).

14. [x] **Detach Audio from Video, Audio Crossfades & Voiceover Recording**
    - Added `detach_audio_from_video` (Inspector & timeline context menu), automatic equal-power `sin`/`cos` crossfades for overlapping same-track audio clips with timeline `X` overlay indicators, and a live `VoiceoverRecorder` (`Rec VO` button + WAV encoding/import) (`src/model.rs`, `src/audio.rs`, `src/ui/timeline.rs`, `src/ui/inspector.rs`, `src/ui/preview.rs`, `src/ui/mod.rs`).

15. [x] **Animated Text Presets, Drop Shadows & Motion Graphics Templates**
    - Upgraded `TextProperties` and `rasterize_text` with drop shadows, custom letter spacing, line height multiplier, 5 built-in entrance animations (`Typewriter`, `WordByWord`, `FadeIn`, `SlideUp`, `PopScale`), and 5 reusable `MotionGraphicTemplate` presets in the Media Bin (`src/model.rs`, `src/compositor.rs`, `src/ui/inspector.rs`, `src/ui/media_bin.rs`).

16. [x] **Timeline Video Filmstrip Thumbnails & J/K/L Shuttle Scrubbing**
    - Added cached miniature filmstrip strips (`MediaCache::get_thumbnail_strip`) rendered inside timeline video/image clips (with `Thumbs` toggle), industry-standard `J`/`K`/`L` variable-speed reverse/pause/forward shuttle playback (`-4x` to `+4x`), and windowed audio scrub preview while dragging the playhead (`src/media.rs`, `src/ui/timeline.rs`, `src/ui/preview.rs`, `src/ui/mod.rs`).

17. [x] **Compound Clips (Nested Sequences) & Reusable Project Templates**
    - Added `ClipContent::Compound(CompoundClipData)` with recursive video compositing & audio mixing, `Ctrl+G` create / Decompose actions, 4 built-in `ProjectTemplateKind` workflows, and `.rvet.json` template save/load in the top bar `Templates` menu (`src/model.rs`, `src/compositor.rs`, `src/audio.rs`, `src/ui/timeline.rs`, `src/ui/inspector.rs`, `src/ui/mod.rs`).

18. [x] **Audio Loudness Normalization, Auto-Ducking & Beat/Silence Detection**
    - Added `analyze_audio_loudness` & `compute_normalize_gain` (`-14 LUFS` / `-1 dB` peak normalization), `generate_auto_ducking_keyframes` (duck music beneath any dialogue track), `detect_audio_beats` (drop timeline markers on transients), and `detect_silent_regions` / `trim_silence_from_clip` in the Audio Inspector (`src/audio.rs`, `src/ui/inspector.rs`).

19. [x] **Proxy Media Workflow & Background Media Indexing**
    - Added `ProxyStatus` and background low-resolution proxy generation (`generate_proxy_sync` / `start_proxy_generation_async`) with per-asset Media Bin status badges, a `Proxy` preview toggle (`render_frame_with_proxy`), and guaranteed full-resolution source rendering on final export (`src/media.rs`, `src/compositor.rs`, `src/model.rs`, `src/ui/media_bin.rs`, `src/ui/preview.rs`, `src/ui/mod.rs`).

20. [x] **Headless CLI Project Renderer, Batch Export Queue & WebCodecs Export**
    - Added `--render <project.rve.json|project.rve.zip> --out <output>` headless CLI rendering in `src/main.rs` (`render_project_file_headless`), an in-app multi-job `ExportQueue` (with `+ Add to Queue`, `+ 16:9 & 9:16`, and sequential `Run Queue`), and browser `MediaRecorder` / WebCodecs MP4 & WebM export in WebAssembly (`src/main.rs`, `src/export.rs`, `src/web.rs`, `src/model.rs`, `src/ui/mod.rs`).
