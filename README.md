# Rust Video Editor

A cross-platform graphical non-linear video editor written in Rust for **Linux** and **Windows** using `eframe`/`egui`.

## Features

- **Multi-Track Timeline (Video, Audio, Images, Text, Drawings)**
  - Add, remove, mute, hide, and lock Video and Audio tracks.
  - Drag clips horizontally to reposition, vertically across tracks, and drag left/right edges to trim.
  - Snap-to-playhead & clip edges, split clips at the playhead (`S`), delete (`Delete`), Undo/Redo (`Ctrl+Z` / `Ctrl+Y`).
  - Live rendered audio waveforms on audio clips and keyframe diamond markers on animated clips.
- **Moving Images & Real-Time Mouse-Tracking Recording**
  - Keyframe animation for position, scale, rotation, and opacity with selectable easing (`Linear`, `Ease In`, `Ease Out`, `Ease In-Out`, `Hold`).
  - **Record Mouse Tracking (`R` or "Record Mouse Track" button)**: plays the timeline (at `1.0x`, `0.5x`, or `0.25x` slow-motion, with optional 3-second countdown) while the selected image/layer follows your mouse cursor live and records its motion trajectory as keyframes.
  - Includes post-recording path smoothing, Ramer-Douglas-Peucker keyframe simplification, and live motion-path visualization on the preview canvas.
- **Text Layers**
  - Multiline text overlays rendered with TrueType fonts (`ab_glyph`), using cross-platform bundled fonts plus detected Linux/Windows system fonts.
  - Configurable size, alignment (Left/Center/Right), color, outline/stroke, background box, opacity, and full keyframe animation.
- **Simple Drawing Overlays**
  - Draw directly onto the live video preview canvas with **Brush (Freehand)**, **Highlighter**, **Line**, **Arrow**, **Rectangle**, **Filled Rect**, **Circle / Ellipse**, and **Filled Ellipse**.
  - Custom colors, quick swatches, brush width, undo/clear strokes, layer opacity, and optional progressive stroke reveal animation.
- **Multi-Resolution Export**
  - Presets: **4K UHD (3840x2160)**, **1440p QHD**, **1080p Full HD**, **720p HD**, **480p SD**, **360p Web**, **Vertical 1080x1920 (9:16)**, **Vertical 720x1280**, **Square 1080x1080**, **Cinema 2K DCI**, and **Custom W x H**, with 24/25/30/50/60 FPS.
  - **Built-in pure-Rust exporters** (no external tools required): **AVI (MJPEG + 16-bit stereo PCM audio)**, **Animated GIF**, and **PNG Sequence + WAV**.
  - **FFmpeg-accelerated exporters** (automatically enabled when `ffmpeg` is in `PATH`): **MP4 (H.264 + AAC)**, **WebM (VP9 + Opus)**, and **MOV (H.264 + AAC)**.
- **Cross-Platform Linux & Windows Support**
  - Uses `eframe` (`glow` OpenGL), pure-Rust `rfd` (`xdg-portal` on Linux, native Win32 on Windows), and dynamic runtime audio playback (`PulseAudio`/`ALSA` on Linux, `WinMM` on Windows) with zero C `-dev` headers required to compile.

## Building & Running

```bash
# Run with the built-in interactive demo project (video, moving sticker, text, drawing, audio)
cargo run --release

# Start with a blank project
cargo run --release -- --blank

# Headless CLI demo export (e.g., 720p AVI)
cargo run --release -- --export-demo demo_720p.avi 1280 720 30
```

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Space` | Play / Pause (or Stop Mouse Recording) |
| `R` | Start / Stop Mouse-Tracking Recording on selected visual clip |
| `Left` / `Right` | Step 1 frame backward / forward |
| `Home` / `End` | Jump to start / end |
| `S` | Split selected clip at playhead |
| `Delete` / `Backspace` | Delete selected clip |
| `Ctrl+Z` / `Ctrl+Y` | Undo / Redo |
| `Ctrl+E` | Open Export dialog |
