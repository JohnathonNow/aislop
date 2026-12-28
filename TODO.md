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
