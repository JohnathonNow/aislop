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

21. [x] **2D Point Motion Tracker & Pinning Overlays**
    - Added pure-Rust coarse-to-fine SAD block-matching 2D point tracker (`track_point_in_video` + `MotionTrackConfig`) with on-canvas green target picking/preview box and one-click trajectory baking (`apply_tracked_path_to_clip`) to pin text, sticker, image, or drawing overlays (`src/compositor.rs`, `src/ui/preview.rs`, `src/ui/inspector.rs`).

22. [x] **Keyframeable Polygon / Bezier Masks & Interactive Rotoscoping**
    - Extended `ClipMask` with `MaskShape::Polygon`, exact signed-distance `polygon_sdf`, keyframeable `MaskKeyframe` snapshots (`evaluate_at`, `upsert_keyframe`, `remove_keyframe_near`), interactive on-canvas draggable vertex handles, and Inspector vertex/keyframe controls (`src/model.rs`, `src/compositor.rs`, `src/ui/preview.rs`, `src/ui/inspector.rs`).

23. [x] **Keyframe Curve Editor (Cubic Bezier Easing & Value/Speed Graphs)**
    - Added `Easing::CubicBezier` with exact Newton/bisection evaluation (`eval_cubic_bezier`), midpoint quadrature for speed-ramp integration, and an interactive 2D Value & Speed Curve Editor in the Inspector with draggable `P1`/`P2` tangent handles and presets (`src/model.rs`, `src/ui/inspector.rs`, `src/ui/timeline.rs`).

24. [x] **Multi-Track Audio Mixer Console, Track Solo & Master Bus FX**
    - Added per-track `solo`, `gain`, and `pan` (with timeline header `S` buttons), `MasterAudioBus` (3-band EQ, mid/side stereo width, soft-knee ceiling limiter), live per-track stereo VU meters (`compute_per_track_levels`), and a dockable Audio Mixer Console window (`src/model.rs`, `src/audio.rs`, `src/ui/mod.rs`, `src/ui/timeline.rs`).

25. [x] **Creative Audio FX (Reverb, Delay, High/Low-Pass) & Pitch-Preserving Time Stretch**
    - Expanded `AudioEffects` with biquad High-Pass/Low-Pass filters, ping-pong Stereo Delay, 4-comb Schroeder Reverb, granular WSOLA `apply_pitch_shift_inplace`, and optional `AudioProperties::preserve_pitch` time-stretch compensation (`src/model.rs`, `src/audio.rs`, `src/ui/inspector.rs`).

26. [x] **Procedural Video Generators (Gradients, Shapes, Timers & Audio Visualizers)**
    - Added `ClipContent::Generator(GeneratorKind)` supporting `SolidColor`, animated `LinearGradient`, vector `Shape`s, live `CountdownTimer`, and Goertzel-driven reactive `AudioVisualizer` (`Bars`, `MirrorBars`, `Waveform`) with Media Bin insertion and full Inspector controls (`src/model.rs`, `src/compositor.rs`, `src/ui/media_bin.rs`, `src/ui/inspector.rs`, `src/ui/timeline.rs`).

27. [x] **Automatic Scene-Cut Detection & Smart Clip Splitting**
    - Added 16-bin RGB histogram L1 scene-cut detector (`detect_scene_cuts`) and batch clip splitting (`Project::split_clip_at_times`) with one-click "Detect Scene Cuts -> Markers" and "Auto-Split Shots" actions in the Video Inspector (`src/media.rs`, `src/model.rs`, `src/ui/inspector.rs`).

28. [x] **Preview Zoom/Pan & A/B Split-Screen Grade Comparison**
    - Added zoomable/pannable preview canvas (`Fit`, `50%`–`300%`, `Ctrl`+scroll zoom, middle-drag pan), global `FX Bypass` toggle (`RenderOptions::bypass_effects`), and draggable A/B split-screen comparison wipe (`composite_ab_split`) (`src/compositor.rs`, `src/ui/preview.rs`, `src/ui/mod.rs`).

29. [x] **Multi-Camera (Multicam) Audio Sync & Live Angle Switching**
    - Added `ClipContent::Multicam(MulticamClipData)`, 20ms RMS-envelope cross-correlation audio sync (`estimate_audio_sync_offset`), 2x2 angle grid preview with active-angle highlight borders (`render_multicam_frame`), and live `1`–`4` key angle switching during playback (`src/model.rs`, `src/audio.rs`, `src/compositor.rs`, `src/ui/mod.rs`, `src/ui/inspector.rs`, `src/ui/timeline.rs`).

30. [x] **Command Palette, Custom Keyboard Shortcuts & Workspace Layouts**
    - Added searchable `Ctrl+K` Command Palette (`show_command_palette_window`), persistent remappable `ShortcutConfig` modal (`Keys`, supporting `A`–`Z`, `0`–`9`, `F1`–`F12`), and 4 switchable `WorkspaceLayout` presets (*Editing*, *Color*, *Audio*, *Compact*) (`src/ui/mod.rs`).

31. [x] **Video Stabilization (Camera Shake Analysis & Auto-Zoom Smoothing)**
    - Added `VideoStabilization` & `StabilizationSample` with pure-Rust 3x3-block SAD motion estimation (`analyze_video_stabilization`), Gaussian trajectory smoothing, automatic border-hiding zoom crop, compositor integration, and Video Inspector controls (`src/model.rs`, `src/compositor.rs`, `src/ui/inspector.rs`).

32. [x] **Professional Timeline Trim Tools (Razor, Slip, Slide, Roll & Close Gaps)**
    - Added `TimelineTool` palette (`Select (V)`, `Razor (C)`, `Slip (Y)`, `Slide (U)`, `Roll (N)`), `slip_clip` / `slide_clip` / `roll_edit` / `close_gaps_on_track` operations, interactive timeline drag & click-to-cut handling, and per-track "Close All Gaps" (`src/model.rs`, `src/ui/timeline.rs`, `src/ui/mod.rs`).

33. [x] **Source Monitor, 3-Point Editing (Insert / Overwrite) & Subclips**
    - Added `SourceMonitorState` (`Program` / `Source` monitor switcher), `Subclip` storage & Media Bin panel, source `In`/`Out` marking, and 3-point `insert_range_at` Insert (ripple) & Overwrite editing (`src/model.rs`, `src/ui/preview.rs`, `src/ui/media_bin.rs`, `src/ui/mod.rs`).

34. [x] **Track Mattes (Alpha / Luma Matte), Clip Linking & Layer Parenting**
    - Added hierarchical parent-child transform inheritance (`Clip::parent_clip_id` & `evaluate_world_transform`), synchronized Video+Audio clip linking (`linked_group_id`, `Ctrl+L`), and `TrackMatte` (`Alpha`, `AlphaInverted`, `Luma`, `LumaInverted` via `apply_track_matte`) (`src/model.rs`, `src/compositor.rs`, `src/ui/timeline.rs`, `src/ui/inspector.rs`, `src/ui/mod.rs`).

35. [x] **3D Corner-Pin Perspective, Custom Anchor Points, Drop Shadow & Motion Blur**
    - Added adjustable `Clip::anchor` pivot points, 4-point projective homography `CornerPin` (`solve_homography_3x3`) & 3D pitch/yaw tilt, `ClipDropShadow` (separable box-blurred shadow layer), and multi-sample shutter-angle motion blur (`motion_blur_shutter_deg`) (`src/model.rs`, `src/compositor.rs`, `src/ui/inspector.rs`).

36. [x] **GPU-Accelerated Compositing & Effects Pipeline (`glow` OpenGL / WebGL2)**
    - Added `src/gpu_compositor.rs` (`GpuCompositor`, `GpuGradeUniforms`, OpenGL 3.3 Core / WebGL2 ES 3.00 shaders) for GPU color grading, chroma key, crop/masks & A/B split with automatic CPU fallback and live `GPU` toggle/status in the preview bar (`src/gpu_compositor.rs`, `src/ui/preview.rs`, `src/ui/mod.rs`).

37. [x] **Media Bin Folders, Tags, Search/Filter & Unused-Media Cleanup**
    - Added `MediaBinFolder` & `MediaAssetMeta` (folder assignment, color labels, custom tags), Media Bin search/type/bin filters, List/Grid toggle, usage counts (`×N` / `unused`), "Select Clips Using Asset", and one-click "Purge Unused" (`src/model.rs`, `src/ui/media_bin.rs`, `src/ui/mod.rs`).

38. [x] **Spectral Audio Noise Reduction, De-Esser & Live FFT Spectrum Analyzer**
    - Added pure-Rust Radix-2 FFT (`fft_radix2`), 32-band STFT noise-profile capture (`capture_noise_profile`) & spectral subtraction denoiser (`apply_spectral_denoise_inplace`), split-band vocal De-Esser in `AudioEffects`, and a live 24-band log-frequency FFT spectrum analyzer (`compute_fft_spectrum`) in the Audio Mixer Console (`src/audio.rs`, `src/model.rs`, `src/ui/inspector.rs`, `src/ui/mod.rs`).

39. [x] **Smart Auto-Reframe for Vertical/Square Social Exports (16:9 -> 9:16 / 1:1)**
    - Added `ReframeTargetAspect` & `ReframeConfig`, edge+motion saliency centroid tracking (`analyze_reframe_path`), per-clip pan/cover-scale keyframe generation (`apply_auto_reframe_to_clip`), and full-sequence `auto_reframe_project_to_aspect` in the Inspector, Interchange menu & Command Palette (`src/model.rs`, `src/compositor.rs`, `src/ui/inspector.rs`, `src/ui/mod.rs`).

40. [x] **NLE Interchange (EDL / FCPXML Import & Export) & Chapter Markers**
    - Added `src/interchange.rs` with CMX 3600 `.edl` import/export, Final Cut Pro `.fcpxml` 1.9 import/export, YouTube chapter list export (`export_chapters_youtube`), and FFmpeg `;FFMETADATA1` chapter metadata export (`export_ffmpeg_chapters_metadata`) wired into the top-bar `Interchange` menu (`src/interchange.rs`, `src/lib.rs`, `src/ui/mod.rs`).
