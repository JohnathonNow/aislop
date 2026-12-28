use eframe::egui;
use rust_video_editor::ui::EditorApp;

#[cfg(not(target_arch = "wasm32"))]
use rust_video_editor::compositor::FontRegistry;
#[cfg(not(target_arch = "wasm32"))]
use rust_video_editor::export::{
    export_project_sync, parse_export_format_str, render_project_file_with_settings, ExportProgress,
};
#[cfg(not(target_arch = "wasm32"))]
use rust_video_editor::media::MediaCache;
#[cfg(not(target_arch = "wasm32"))]
use rust_video_editor::model::{
    AudioChannelLayout, EncoderSpeedPreset, ExportFormat, ExportSettings, Project, RateControlMode,
};
#[cfg(not(target_arch = "wasm32"))]
use rust_video_editor::ui::build_demo_project;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

fn configure_visuals(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = egui::Color32::from_rgb(22, 24, 31);
    visuals.window_fill = egui::Color32::from_rgb(26, 29, 38);
    ctx.set_visuals(visuals);
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result<()> {
    env_logger::init();

    // Optional CLI headless export modes (great for scripting, CI & automated batch renders):
    //   videoeditor --export-demo <output.avi> [width] [height] [fps]
    //   videoeditor --render <project.rve.json|project.rve.zip> --out <output> [--width W] [--height H] [--fps F] [--quality Q] [--work-area] [--no-audio]
    //   videoeditor --blank
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3 && args[1] == "--export-demo" {
        let out_path = PathBuf::from(&args[2]);
        let w = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(640);
        let h = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(360);
        let fps = args.get(5).and_then(|s| s.parse().ok()).unwrap_or(24.0);
        if let Err(e) = run_headless_demo_export(out_path, w, h, fps) {
            eprintln!("Headless export failed: {e:#}");
            std::process::exit(1);
        }
        return Ok(());
    }

    if let Some(pos) = args.iter().position(|a| a == "--render") {
        let Some(proj_arg) = args.get(pos + 1) else {
            eprintln!("Usage: videoeditor --render <project.rve.json|project.rve.zip> --out <output> [--format <mp4|hevc|webm|vp8|mov|prores|mkv|avi|y4m|gif|png|jpg|wav|mp3|flac|still-png|still-jpg>] [--width W] [--height H] [--fps F] [--quality Q] [--bitrate KBPS] [--preset <ultrafast|fast|medium|slow|best>] [--audio-bitrate KBPS] [--sample-rate HZ] [--mono] [--normalize LUFS] [--timecode] [--watermark TEXT] [--sidecar-srt] [--at SEC] [--title TEXT] [--author TEXT] [--work-area] [--no-audio]");
            std::process::exit(2);
        };
        let get_arg = |flag: &str| -> Option<String> {
            args.iter()
                .position(|a| a == flag)
                .and_then(|i| args.get(i + 1))
                .cloned()
        };
        let out_path = get_arg("--out")
            .or_else(|| get_arg("-o"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("render_output.avi"));
        let width_override = get_arg("--width").and_then(|s| s.parse::<u32>().ok());
        let height_override = get_arg("--height").and_then(|s| s.parse::<u32>().ok());
        let fps_override = get_arg("--fps").and_then(|s| s.parse::<f64>().ok());
        let quality = get_arg("--quality")
            .and_then(|s| s.parse::<u8>().ok())
            .unwrap_or(85);
        let format = get_arg("--format")
            .and_then(|s| parse_export_format_str(&s))
            .or_else(|| {
                out_path
                    .extension()
                    .and_then(|s| s.to_str())
                    .and_then(parse_export_format_str)
            })
            .unwrap_or(ExportFormat::AviMjpeg);

        let mut settings = ExportSettings {
            format,
            quality: quality.clamp(1, 100),
            include_audio: !args.iter().any(|a| a == "--no-audio"),
            export_work_area_only: args.iter().any(|a| a == "--work-area"),
            burn_timecode: args.iter().any(|a| a == "--timecode"),
            export_subtitles_sidecar: args.iter().any(|a| a == "--sidecar-srt"),
            watermark_text: get_arg("--watermark").unwrap_or_default(),
            metadata_title: get_arg("--title").unwrap_or_default(),
            metadata_author: get_arg("--author").unwrap_or_default(),
            snapshot_time: get_arg("--at").and_then(|s| s.parse::<f64>().ok()),
            audio_channels: if args.iter().any(|a| a == "--mono") {
                AudioChannelLayout::Mono
            } else {
                AudioChannelLayout::Stereo
            },
            audio_normalize_lufs: get_arg("--normalize").and_then(|s| s.parse::<f32>().ok()),
            output_path: out_path.clone(),
            ..ExportSettings::default()
        };
        if let Some(kbps) = get_arg("--bitrate").and_then(|s| s.parse::<u32>().ok()) {
            settings.rate_control = RateControlMode::TargetBitrate;
            settings.video_bitrate_kbps = kbps;
        }
        if let Some(ab) = get_arg("--audio-bitrate").and_then(|s| s.parse::<u32>().ok()) {
            settings.audio_bitrate_kbps = ab;
        }
        if let Some(sr) = get_arg("--sample-rate").and_then(|s| s.parse::<u32>().ok()) {
            settings.audio_sample_rate = sr;
        }
        if let Some(p) = get_arg("--preset") {
            settings.encoder_preset = match p.to_ascii_lowercase().as_str() {
                "ultrafast" | "draft" => EncoderSpeedPreset::Ultrafast,
                "fast" => EncoderSpeedPreset::Fast,
                "slow" => EncoderSpeedPreset::Slow,
                "best" | "veryslow" => EncoderSpeedPreset::Best,
                _ => EncoderSpeedPreset::Medium,
            };
        }

        println!(
            "Rendering project '{}' -> '{}' ({})...",
            proj_arg,
            out_path.display(),
            settings.format.label()
        );
        if let Err(e) = render_project_file_with_settings(
            std::path::Path::new(proj_arg),
            settings,
            width_override,
            height_override,
            fps_override,
        ) {
            eprintln!("Headless project render failed: {e:#}");
            std::process::exit(1);
        }
        println!("Render complete: {}", out_path.display());
        return Ok(());
    }

    let load_demo = !args.iter().any(|a| a == "--blank");

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Rust Video Editor")
            .with_inner_size([1360.0, 840.0])
            .with_min_inner_size([960.0, 620.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Rust Video Editor",
        native_options,
        Box::new(move |cc| {
            configure_visuals(&cc.egui_ctx);
            Ok(Box::new(EditorApp::new(load_demo)))
        }),
    )
}

#[cfg(target_arch = "wasm32")]
fn main() {
    use wasm_bindgen::JsCast;

    eframe::WebLogger::init(log::LevelFilter::Info).ok();

    let web_options = eframe::WebOptions::default();

    wasm_bindgen_futures::spawn_local(async {
        let Some(window) = web_sys::window() else {
            return;
        };
        let Some(document) = window.document() else {
            return;
        };
        let load_demo = !window
            .location()
            .search()
            .map(|q| q.contains("blank"))
            .unwrap_or(false);

        let canvas = document
            .get_element_by_id("the_canvas_id")
            .expect("Failed to find #the_canvas_id")
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .expect("#the_canvas_id is not an HtmlCanvasElement");

        let start_result = eframe::WebRunner::new()
            .start(
                canvas,
                web_options,
                Box::new(move |cc| {
                    configure_visuals(&cc.egui_ctx);
                    Ok(Box::new(EditorApp::new(load_demo)))
                }),
            )
            .await;

        if let Some(loading_el) = document.get_element_by_id("loading_text") {
            match start_result {
                Ok(_) => {
                    loading_el.remove();
                }
                Err(e) => {
                    loading_el.set_inner_html(&format!(
                        "<p>Failed to start Rust Video Editor (WebGL2 required): {e:?}</p>"
                    ));
                    log::error!("Failed to start eframe: {e:?}");
                }
            }
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn run_headless_demo_export(
    out_path: PathBuf,
    width: u32,
    height: u32,
    fps: f64,
) -> anyhow::Result<()> {
    let mut cache = MediaCache::new();
    let (project, _) = build_demo_project(&mut cache);
    let fonts = FontRegistry::new();
    let ext = out_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("avi");
    let format = parse_export_format_str(ext).unwrap_or(ExportFormat::AviMjpeg);
    let settings = ExportSettings {
        width,
        height,
        fps,
        format,
        quality: 85,
        include_audio: true,
        output_path: out_path.clone(),
        ..ExportSettings::default()
    };
    let total = ((project.total_duration() * fps).ceil() as u64).max(1);
    let progress = ExportProgress::new(total, out_path.clone());
    println!(
        "Exporting demo project ({}x{} @ {}fps, {:?}) to {}...",
        width,
        height,
        fps,
        format,
        out_path.display()
    );
    export_project_sync(&project, &cache, &fonts, &settings, &progress)?;
    println!("Done!");
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
fn _assert_project_send() {
    fn assert_clone<T: Clone>() {}
    assert_clone::<Project>();
}
