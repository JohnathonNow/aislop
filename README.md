# Rust Video Editor

A cross-platform graphical non-linear video editor written in Rust for **Linux**, **Windows**, and **WebAssembly (Browser)** using `eframe`/`egui`.

## Features

- **Multi-Track Timeline & Collapsible Scene Groups (Video, Audio, Images, Text, Drawings)**
  - Organize tracks into color-coded **Collapsible Scene Groups** (`+ Scene Group`), fold/unfold scenes individually or all at once, drag scene summary bars to shift entire scenes in time, and mute/hide/lock scenes as a unit.
  - Add, remove, mute, hide, and lock Video and Audio tracks, and assign tracks into or out of scene groups.
  - Drag clips horizontally to reposition, vertically across tracks, and drag left/right edges to trim.
  - Snap-to-playhead & clip edges, split clips at the playhead (`S`), delete (`Delete`), Undo/Redo (`Ctrl+Z` / `Ctrl+Y`).
  - Live rendered audio waveforms on audio clips, keyframe diamond markers on animated clips, and visual transition wedges/badges.
- **Visual Transitions (In / Out & Clip-to-Clip)**
  - 22 built-in transitions across 6 categories: **Fade & Dip** (Cross Dissolve, Dip to Black, Dip to White), **Directional Wipes** (Left, Right, Up, Down), **Slides & Pushes** (Slide Left/Right/Up/Down, Push Left/Right), **Zoom & Spin** (Zoom In, Zoom Out, Spin & Zoom), **Geometric Reveals** (Iris Circle, Clock Wipe, Barn Doors, Venetian Blinds), and **Stylized** (Pixelate, Digital Glitch).
  - Works seamlessly on standalone clip intros/outros and adjacent/overlapping same-track clips, with configurable duration, easing, quick presets, timeline right-click menu, and a categorized Transitions Library.
- **Video Filters & Effects Stack (28 Effects & 8 Look Presets)**
  - Stackable, reorderable per-clip video effects with live preview, per-effect wet/dry **Mix** sliders, bypass toggles, reset controls, timeline **`FX` / `FX×N`** badges, right-click quick menus, batch scene look presets, and a searchable **Filters & Effects Library** across 5 categories:
    - **Color & Tone**: Brightness & Contrast, Exposure & Gamma, Hue/Saturation/Lightness, Color Temp/Tint/Vibrance, RGB Channel Mixer, Grayscale (B&W), Sepia, Invert, Color Tint, Duotone Gradient Map.
    - **Blur & Sharpen**: Soft Blur (premultiplied-alpha Gaussian approximation), Sharpen (Unsharp Mask), Bloom / Highlight Glow.
    - **Stylize & Artistic**: Vignette, Pixelate / Mosaic, Posterize, Solarize, Edge Detect / Comic Ink, Emboss Relief.
    - **Retro & Glitch**: Film Grain (animated or static, mono or color), CRT Scanlines (with optional curvature), Chromatic Aberration (RGB Split), VHS / Digital Glitch.
    - **Distort & Transform**: Flip Horizontal/Vertical, Mirror / Quad Kaleidoscope, Wave / Ripple Distort, Swirl / Twirl, Fisheye / Pincushion Lens.
  - One-click multi-effect **Look Presets**: **Cinematic**, **Vintage Film**, **Noir B&W**, **Cyberpunk**, **VHS Tape**, **Dreamy Glow**, **Retro 8-Bit**, and **Comic Ink**.
- **Chroma Key (Green Screen) Filter**
  - Real-time YCbCr chromakey filtering for video and image clips with configurable **Key Color** (plus live **Preview Eyedropper** color picker), **Similarity**, **Smoothness**, **Spill Suppression** (hue-projected despill), **Luma Sensitivity**, **Edge Feathering**, and **Invert Mask**.
  - One-click presets (**Green**, **Studio Green**, **Blue**, **Magenta**, **Black/White Luma**), timeline `KEY` badge & context-menu toggle, and a built-in **`+ Sample Green-Screen Video`** generator for instant testing.
- **Moving Images & Real-Time Mouse-Tracking Recording**
  - Keyframe animation for position, scale, rotation, and opacity with selectable easing (`Linear`, `Ease In`, `Ease Out`, `Ease In-Out`, `Hold`).
  - **Record Mouse Tracking (`R` or "Record Mouse Track" button)**: plays the timeline (at `1.0x`, `0.5x`, or `0.25x` slow-motion, with optional 3-second countdown) while the selected image/layer follows your mouse cursor live and records its motion trajectory as keyframes.
  - Includes post-recording path smoothing, Ramer-Douglas-Peucker keyframe simplification, and live motion-path visualization on the preview canvas.
- **Text Layers**
  - Multiline text overlays rendered with TrueType fonts (`ab_glyph`), using cross-platform bundled fonts plus detected Linux/Windows system fonts.
  - Configurable size, alignment (Left/Center/Right), color, outline/stroke, background box, opacity, and full keyframe animation.
- **Simple Drawing Overlays & Timed Drawing Recording**
  - Draw directly onto the live video preview canvas with **Brush (Freehand)**, **Highlighter**, **Line**, **Arrow**, **Rectangle**, **Filled Rect**, **Circle / Ellipse**, and **Filled Ellipse**.
  - **Record Drawing Operations (`D` or "Rec Draw" button)**: plays the timeline in **real time (`1.0x`)**, **slow motion (`0.25x`, `0.5x`)**, or **sped-up time (`1.5x`, `2.0x`, `4.0x`, or custom)** with optional 3-second countdown and auto-extending clips, capturing per-point brush/shape trajectories as well as timed Undo Stroke and Clear Canvas operations.
  - Adjust **Drawing Playback Speed (`0.1x`–`10x`)** after recording to create sped-up timelapses or slowed-down reveals, fit clip duration to the recording, bake speed into timestamps, or switch back to static overlays.
  - Custom colors, quick swatches, brush width, undo/clear strokes, layer opacity, and seamless mid-stroke clip splitting.
- **Broad Media Import Formats (Video, Images, Audio)**
  - **Video & Animated**: **MP4**, **MOV**, **M4V**, **3GP**, **WebM**, **MKV**, **AVI**, **OGV**, **FLV**, **WMV**, **MPEG/MPG**, **TS/M2TS**, **MXF**, **Y4M (YUV4MPEG2)**, **MJPEG (`.mjpg`/`.mjpeg`)**, **Animated GIF**, **Animated PNG (`.apng`)**, and **Animated WebP**. Includes built-in pure-Rust decoders for MP4/MOV (MJPEG/PNG/Raw + audio), AVI (MJPEG + PCM), Y4M, raw MJPEG, GIF, APNG, and animated WebP, FFmpeg streaming on desktop (with `ffprobe` or `ffmpeg -i` probing), and native browser `<video>` + WebAudio decoding in WebAssembly.
  - **Images**: **PNG**, **JPEG/JFIF**, **WebP**, **BMP**, **TIFF**, **ICO**, **TGA**, **PNM/PPM/PGM/PBM/PAM**, **HDR**, **DDS**, and **Farbfeld (`.ff`)**.
  - **Audio**: **WAV (PCM & ADPCM)**, **MP3**, **MP2**, **MP1**, **OGG/Vorbis**, **FLAC**, **AAC**, **M4A/M4B**, **AIFF**, **MKA/WebA (Matroska/WebM audio)**, plus FFmpeg fallback for **Opus/WMA/AC3** on desktop.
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

## WebAssembly (WASM) Build & GitHub Pages

The editor compiles to `wasm32-unknown-unknown` with [Trunk](https://trunkrs.dev/), supporting in-browser WebGL2 preview, Web Audio API playback, drag-and-drop/file-picker media import (MP4/WebM/MOV/M4V/OGV/MKV via browser decoding, built-in MJPEG/PNG MP4/MOV, MJPEG AVI, Y4M, raw MJPEG, animated GIF/APNG/WebP, PNG/JPEG/WebP/BMP/TIFF/ICO/TGA/PNM/HDR, and WAV/MP3/MP2/OGG/FLAC/AAC/M4A/AIFF/MKA), and pure-Rust in-browser export (AVI MJPEG+PCM, Animated GIF, and PNG Sequence + WAV `.zip`).

```bash
# Install WASM target & Trunk
rustup target add wasm32-unknown-unknown
cargo install --locked trunk

# Run locally in browser (http://127.0.0.1:8080)
trunk serve --open

# Build static release bundle into dist/
trunk build --release --public-url ./
```

Pushing to `main`, `master`, or `video-editor` (or triggering the workflow manually) runs [`.github/workflows/deploy-pages.yml`](.github/workflows/deploy-pages.yml), which builds the WASM release bundle and deploys it to the root of the `pages` branch.

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Space` | Play / Pause (or Stop Mouse / Drawing Recording) |
| `R` | Start / Stop Mouse-Tracking Recording on selected visual clip |
| `D` | Start / Stop Timed Drawing Recording on drawing overlay |
| `Left` / `Right` | Step 1 frame backward / forward |
| `Home` / `End` | Jump to start / end |
| `S` | Split selected clip at playhead |
| `Delete` / `Backspace` | Delete selected clip |
| `Ctrl+Z` / `Ctrl+Y` | Undo / Redo |
| `Ctrl+E` | Open Export dialog |
