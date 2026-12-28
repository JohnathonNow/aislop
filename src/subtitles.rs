use crate::model::{Clip, ClipContent, ClipId, Project, TextAlign, TextProperties, TrackId, TrackKind, Transform};

#[derive(Debug, Clone, PartialEq)]
pub struct SubtitleCue {
    pub start_time: f64,
    pub end_time: f64,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleStylePreset {
    ClassicBottomThird,
    YellowCinema,
    HighContrastBox,
}

impl SubtitleStylePreset {
    pub const ALL: &'static [SubtitleStylePreset] = &[
        SubtitleStylePreset::ClassicBottomThird,
        SubtitleStylePreset::YellowCinema,
        SubtitleStylePreset::HighContrastBox,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Self::ClassicBottomThird => "Classic Bottom-Third",
            Self::YellowCinema => "Yellow Cinema",
            Self::HighContrastBox => "High-Contrast Box",
        }
    }

    pub fn text_properties(&self) -> TextProperties {
        let default_font = if cfg!(target_arch = "wasm32") {
            "Default Sans".to_string()
        } else {
            "Sans Bold".to_string()
        };
        match self {
            Self::ClassicBottomThird => TextProperties {
                text: String::new(),
                font_name: default_font,
                font_size_rel: 0.048,
                color: [255, 255, 255, 255],
                outline_enabled: true,
                outline_color: [0, 0, 0, 240],
                outline_width_rel: 0.0035,
                bg_enabled: true,
                bg_color: [10, 12, 16, 175],
                bg_padding_rel: 0.014,
                alignment: TextAlign::Center,
                ..TextProperties::default()
            },
            Self::YellowCinema => TextProperties {
                text: String::new(),
                font_name: default_font,
                font_size_rel: 0.052,
                color: [255, 234, 96, 255],
                outline_enabled: true,
                outline_color: [0, 0, 0, 255],
                outline_width_rel: 0.0045,
                bg_enabled: false,
                bg_color: [0, 0, 0, 0],
                bg_padding_rel: 0.012,
                alignment: TextAlign::Center,
                ..TextProperties::default()
            },
            Self::HighContrastBox => TextProperties {
                text: String::new(),
                font_name: default_font,
                font_size_rel: 0.046,
                color: [255, 255, 255, 255],
                outline_enabled: true,
                outline_color: [0, 0, 0, 200],
                outline_width_rel: 0.0025,
                bg_enabled: true,
                bg_color: [0, 0, 0, 235],
                bg_padding_rel: 0.018,
                alignment: TextAlign::Center,
                ..TextProperties::default()
            },
        }
    }
}

/// Parses either SRT or WebVTT subtitle text automatically.
pub fn parse_subtitles(input: &str) -> Vec<SubtitleCue> {
    let trimmed = input.trim_start_matches('\u{feff}').trim_start();
    if trimmed.starts_with("WEBVTT") {
        parse_vtt(trimmed)
    } else {
        parse_srt(trimmed)
    }
}

/// Parses SubRip (`.srt`) subtitle content into timed cues.
pub fn parse_srt(input: &str) -> Vec<SubtitleCue> {
    parse_cue_blocks(input, false)
}

/// Parses WebVTT (`.vtt`) subtitle content into timed cues.
pub fn parse_vtt(input: &str) -> Vec<SubtitleCue> {
    parse_cue_blocks(input, true)
}

fn parse_cue_blocks(input: &str, is_vtt: bool) -> Vec<SubtitleCue> {
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    let mut cues = Vec::new();

    for block in normalized.split("\n\n") {
        let lines: Vec<&str> = block
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect();
        if lines.is_empty() {
            continue;
        }
        if is_vtt
            && (lines[0].starts_with("WEBVTT")
                || lines[0].starts_with("NOTE")
                || lines[0].starts_with("STYLE")
                || lines[0].starts_with("REGION"))
        {
            continue;
        }

        // Find the timing line containing `-->`
        let Some(time_idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let Some((start, end)) = parse_timing_line(lines[time_idx]) else {
            continue;
        };
        if end <= start {
            continue;
        }
        let text_lines = &lines[time_idx + 1..];
        if text_lines.is_empty() {
            continue;
        }
        let raw_text = text_lines.join("\n");
        let clean_text = strip_simple_markup(&raw_text);
        if clean_text.trim().is_empty() {
            continue;
        }
        cues.push(SubtitleCue {
            start_time: start,
            end_time: end,
            text: clean_text,
        });
    }

    cues.sort_by(|a, b| {
        a.start_time
            .partial_cmp(&b.start_time)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    cues
}

fn parse_timing_line(line: &str) -> Option<(f64, f64)> {
    let (left, right) = line.split_once("-->")?;
    let start_tok = left.split_whitespace().next()?;
    let end_tok = right.split_whitespace().next()?;
    let start = parse_timestamp(start_tok)?;
    let end = parse_timestamp(end_tok)?;
    Some((start, end))
}

fn parse_timestamp(tok: &str) -> Option<f64> {
    let norm = tok.trim().replace(',', ".");
    let parts: Vec<&str> = norm.split(':').collect();
    match parts.len() {
        3 => {
            let h: f64 = parts[0].parse().ok()?;
            let m: f64 = parts[1].parse().ok()?;
            let s: f64 = parts[2].parse().ok()?;
            Some((h * 3600.0 + m * 60.0 + s).max(0.0))
        }
        2 => {
            let m: f64 = parts[0].parse().ok()?;
            let s: f64 = parts[1].parse().ok()?;
            Some((m * 60.0 + s).max(0.0))
        }
        _ => None,
    }
}

fn strip_simple_markup(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn format_timestamp(sec: f64, decimal_sep: char) -> String {
    let total_ms = (sec.max(0.0) * 1000.0).round() as u64;
    let ms = total_ms % 1000;
    let total_s = total_ms / 1000;
    let s = total_s % 60;
    let total_m = total_s / 60;
    let m = total_m % 60;
    let h = total_m / 60;
    format!("{h:02}:{m:02}:{s:02}{decimal_sep}{ms:03}")
}

/// Formats subtitle cues into standard SubRip (`.srt`) text.
pub fn format_srt(cues: &[SubtitleCue]) -> String {
    let mut out = String::new();
    for (i, cue) in cues.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n",
            i + 1,
            format_timestamp(cue.start_time, ','),
            format_timestamp(cue.end_time.max(cue.start_time + 0.05), ','),
            cue.text.trim()
        ));
    }
    out
}

/// Formats subtitle cues into standard WebVTT (`.vtt`) text.
pub fn format_vtt(cues: &[SubtitleCue]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for (i, cue) in cues.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&format!(
            "{} --> {}\n{}\n",
            format_timestamp(cue.start_time, '.'),
            format_timestamp(cue.end_time.max(cue.start_time + 0.05), '.'),
            cue.text.trim()
        ));
    }
    out
}

/// Extracts timed subtitle cues from all text clips in the project (preferring a "Subtitles" track if present).
pub fn extract_subtitle_cues_from_project(project: &Project) -> Vec<SubtitleCue> {
    let has_subtitle_track = project
        .tracks
        .iter()
        .any(|t| t.name.to_ascii_lowercase().contains("subtitle") || t.name.to_ascii_lowercase().contains("caption"));

    let mut cues = Vec::new();
    for track in &project.tracks {
        if has_subtitle_track {
            let lower = track.name.to_ascii_lowercase();
            if !lower.contains("subtitle") && !lower.contains("caption") {
                continue;
            }
        }
        for clip in &track.clips {
            if let ClipContent::Text(props) = &clip.content {
                if !props.text.trim().is_empty() {
                    cues.push(SubtitleCue {
                        start_time: clip.start_time,
                        end_time: clip.end_time(),
                        text: props.text.clone(),
                    });
                }
            }
        }
    }
    cues.sort_by(|a, b| {
        a.start_time
            .partial_cmp(&b.start_time)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    cues
}

/// Imports parsed subtitle cues into a dedicated video track as styled bottom-third text clips.
pub fn import_subtitles_into_project(
    project: &mut Project,
    cues: &[SubtitleCue],
    track_name: &str,
    style: &TextProperties,
    time_offset: f64,
) -> (TrackId, Vec<ClipId>) {
    let track_id = project
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Video && t.name == track_name)
        .map(|t| t.id)
        .unwrap_or_else(|| project.add_track(track_name, TrackKind::Video));

    let mut created = Vec::with_capacity(cues.len());
    for (idx, cue) in cues.iter().enumerate() {
        let start = (cue.start_time + time_offset).max(0.0);
        let dur = (cue.end_time - cue.start_time).max(0.1);
        let mut props = style.clone();
        props.text = cue.text.clone();
        let id = project.alloc_id();
        let first_line = cue.text.lines().next().unwrap_or("Subtitle");
        let short: String = first_line.chars().take(24).collect();
        let mut clip = Clip::new(
            id,
            format!("Sub #{}: {}", idx + 1, short),
            start,
            dur,
            ClipContent::Text(props),
        );
        clip.transform = Transform {
            x: 0.5,
            y: 0.87,
            ..Transform::default()
        };
        if project.add_clip_to_track(track_id, clip).is_some() {
            created.push(id);
        }
    }
    (track_id, created)
}

/// Shifts all clips on `track_id` by `delta_secs` (clamped at 0.0).
pub fn shift_track_clips(project: &mut Project, track_id: TrackId, delta_secs: f64) -> usize {
    let mut count = 0;
    if let Some(track) = project.tracks.iter_mut().find(|t| t.id == track_id) {
        for clip in &mut track.clips {
            clip.start_time = (clip.start_time + delta_secs).max(0.0);
            count += 1;
        }
    }
    count
}

/// Applies a shared text style template to every text clip on `track_id` without overwriting each clip's text string.
pub fn apply_text_style_to_track(
    project: &mut Project,
    track_id: TrackId,
    style: &TextProperties,
) -> usize {
    let mut count = 0;
    if let Some(track) = project.tracks.iter_mut().find(|t| t.id == track_id) {
        for clip in &mut track.clips {
            if let ClipContent::Text(props) = &mut clip.content {
                let text = std::mem::take(&mut props.text);
                *props = style.clone();
                props.text = text;
                count += 1;
            }
        }
    }
    count
}
