use eframe::egui;
use rust_video_editor::compositor::FontRegistry;
use rust_video_editor::export::{export_project_sync, ExportProgress};
use rust_video_editor::media::MediaCache;
use rust_video_editor::model::{ExportFormat, ExportSettings, Project};
use rust_video_editor::ui::{build_demo_project, EditorApp};
use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    env_logger::init();

    // Optional CLI headless export mode (great for scripting & automated verification):
    //   videoeditor --export-demo <output.avi> [width] [height] [fps]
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
            let mut visuals = egui::Visuals::dark();
            visuals.panel_fill = egui::Color32::from_rgb(22, 24, 31);
            visuals.window_fill = egui::Color32::from_rgb(26, 29, 38);
            cc.egui_ctx.set_visuals(visuals);
            Ok(Box::new(EditorApp::new(load_demo)))
        }),
    )
}

fn run_headless_demo_export(out_path: PathBuf, width: u32, height: u32, fps: f64) -> anyhow::Result<()> {
    let mut cache = MediaCache::new();
    let (project, _) = build_demo_project(&mut cache);
    let fonts = FontRegistry::new();
    let ext = out_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("avi")
        .to_ascii_lowercase();
    let format = match ext.as_str() {
        "gif" => ExportFormat::AnimatedGif,
        "mp4" => ExportFormat::Mp4H264,
        "webm" => ExportFormat::WebmVp9,
        "mov" => ExportFormat::MovH264,
        "png" => ExportFormat::PngSequence,
        _ => ExportFormat::AviMjpeg,
    };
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

#[allow(dead_code)]
fn _assert_project_send() {
    fn assert_clone<T: Clone>() {}
    assert_clone::<Project>();
}
