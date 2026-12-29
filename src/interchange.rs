//! NLE Timeline Interchange: CMX 3600 EDL import/export, Final Cut Pro FCPXML 1.9 import/export,
//! and YouTube / FFmpeg chapter marker list generation.

use crate::model::{
    AudioProperties, Clip, ClipContent, ClipTransition, Easing, MediaAsset, MediaKind, Project,
    TextProperties, TimelineMarker, TrackKind, TransitionKind,
};
use anyhow::{anyhow, Result};
use std::collections::HashMap;
use std::path::PathBuf;

/// Formats seconds into non-drop-frame SMPTE timecode `HH:MM:SS:FF`.
pub fn format_smpte(sec: f64, fps: f64) -> String {
    let fps_i = fps.round().max(1.0) as u64;
    let total_frames = (sec.max(0.0) * fps_i as f64).round() as u64;
    let ff = total_frames % fps_i;
    let total_sec = total_frames / fps_i;
    let ss = total_sec % 60;
    let mm = (total_sec / 60) % 60;
    let hh = total_sec / 3600;
    format!("{hh:02}:{mm:02}:{ss:02}:{ff:02}")
}

/// Parses SMPTE timecode `HH:MM:SS:FF` (or `HH:MM:SS;FF`) into seconds.
pub fn parse_smpte(tc: &str, fps: f64) -> Option<f64> {
    let parts: Vec<&str> = tc.trim().split([':', ';']).collect();
    if parts.len() != 4 {
        return None;
    }
    let hh: f64 = parts[0].parse().ok()?;
    let mm: f64 = parts[1].parse().ok()?;
    let ss: f64 = parts[2].parse().ok()?;
    let ff: f64 = parts[3].parse().ok()?;
    let fps_f = fps.max(1.0);
    Some(hh * 3600.0 + mm * 60.0 + ss + ff / fps_f)
}

/// Exports the project timeline to a CMX 3600 `.edl` string.
pub fn export_edl(project: &Project) -> String {
    let fps = project.fps.max(1.0);
    let mut out = String::new();
    out.push_str(&format!("TITLE: {}\n", project.name.replace('\n', " ")));
    out.push_str("FCM: NON-DROP FRAME\n\n");

    let mut event_num = 1usize;
    for track in &project.tracks {
        let mut clips: Vec<&Clip> = track.clips.iter().collect();
        clips.sort_by(|a, b| a.start_time.total_cmp(&b.start_time));
        let channel = match track.kind {
            TrackKind::Video => "V    ",
            TrackKind::Audio => "A    ",
        };
        for clip in clips {
            let (asset_name, source_file) = match &clip.content {
                ClipContent::Video { asset_id, .. }
                | ClipContent::Image { asset_id }
                | ClipContent::Audio { asset_id, .. } => {
                    if let Some(a) = project.get_asset(*asset_id) {
                        (a.name.clone(), a.path.display().to_string())
                    } else {
                        (clip.name.clone(), String::new())
                    }
                }
                _ => (clip.name.clone(), String::new()),
            };
            let reel = format!("R{:03}", (clip.id % 999).max(1));
            let src_in = clip.source_in.max(0.0);
            let src_out = src_in + clip.duration * clip.playback_rate.clamp(0.1, 8.0);
            let rec_in = clip.start_time.max(0.0);
            let rec_out = clip.end_time().max(rec_in);

            let trans_str = if clip.transition_in.is_active() {
                let frames = (clip.transition_in.duration * fps).round().clamp(1.0, 999.0) as u32;
                format!("D    {frames:03}")
            } else {
                "C       ".to_string()
            };

            out.push_str(&format!(
                "{event_num:03}  {reel:<8} {channel} {trans_str} {} {} {} {}\n",
                format_smpte(src_in, fps),
                format_smpte(src_out, fps),
                format_smpte(rec_in, fps),
                format_smpte(rec_out, fps),
            ));
            out.push_str(&format!("* FROM CLIP NAME: {}\n", clip.name.replace('\n', " ")));
            if !source_file.is_empty() {
                out.push_str(&format!("* SOURCE FILE: {}\n", source_file.replace('\n', " ")));
            } else if asset_name != clip.name {
                out.push_str(&format!("* ASSET NAME: {}\n", asset_name.replace('\n', " ")));
            }
            out.push('\n');
            event_num += 1;
        }
    }

    // Export markers as EDL comments
    let mut markers = project.markers.clone();
    markers.sort_by(|a, b| a.time.total_cmp(&b.time));
    for m in markers {
        out.push_str(&format!(
            "* MARKER: {} {}\n",
            format_smpte(m.time, fps),
            m.label.replace('\n', " ")
        ));
    }

    out
}

/// Imports a CMX 3600 `.edl` string into a new `Project`.
pub fn import_edl(edl: &str, fps: f64) -> Result<Project> {
    let fps = fps.clamp(1.0, 120.0);
    let mut project = Project::default();
    project.fps = fps;
    let v_track_id = project
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Video)
        .map(|t| t.id)
        .ok_or_else(|| anyhow!("Missing default video track"))?;
    let a_track_id = project
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Audio)
        .map(|t| t.id)
        .ok_or_else(|| anyhow!("Missing default audio track"))?;

    let mut last_clip_id: Option<u64> = None;
    let mut asset_by_key: HashMap<String, u64> = HashMap::new();
    let mut parsed_events = 0usize;

    for raw_line in edl.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("TITLE:") {
            let t = rest.trim();
            if !t.is_empty() {
                project.name = t.to_string();
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("* MARKER:") {
            let mut parts = rest.trim().splitn(2, char::is_whitespace);
            if let Some(tc) = parts.next() {
                if let Some(t) = parse_smpte(tc, fps) {
                    let label = parts.next().unwrap_or("Marker").trim();
                    let mid = project.alloc_id();
                    project.markers.push(TimelineMarker {
                        id: mid,
                        time: t,
                        label: if label.is_empty() {
                            "Marker".to_string()
                        } else {
                            label.to_string()
                        },
                        color: [90, 200, 255],
                    });
                }
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("* FROM CLIP NAME:") {
            let name = rest.trim();
            if let Some(cid) = last_clip_id {
                if !name.is_empty() {
                    if let Some((_, clip)) = project.find_clip_mut(cid) {
                        clip.name = name.to_string();
                    }
                }
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("* SOURCE FILE:") {
            let src = rest.trim();
            if let Some(cid) = last_clip_id {
                if !src.is_empty() {
                    let aid_opt = project.find_clip(cid).and_then(|(_, c)| match &c.content {
                        ClipContent::Video { asset_id, .. }
                        | ClipContent::Audio { asset_id, .. }
                        | ClipContent::Image { asset_id } => Some(*asset_id),
                        _ => None,
                    });
                    if let Some(aid) = aid_opt {
                        if let Some(asset) = project.assets.iter_mut().find(|a| a.id == aid) {
                            asset.path = PathBuf::from(src);
                        }
                    }
                }
            }
            continue;
        }

        // Standard CMX 3600 event line starts with digits (e.g. "001")
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 8 || !tokens[0].chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        // Locate the 4 trailing SMPTE timecodes: src_in, src_out, rec_in, rec_out
        let n = tokens.len();
        let (Some(src_in), Some(src_out), Some(rec_in), Some(rec_out)) = (
            parse_smpte(tokens[n - 4], fps),
            parse_smpte(tokens[n - 3], fps),
            parse_smpte(tokens[n - 2], fps),
            parse_smpte(tokens[n - 1], fps),
        ) else {
            continue;
        };

        let reel = tokens[1];
        let track_code = tokens[2].to_ascii_uppercase();
        let trans_code = tokens[3].to_ascii_uppercase();
        let dissolve_frames: Option<f64> = if trans_code.starts_with('D') && n >= 9 {
            tokens[4].parse::<f64>().ok()
        } else {
            None
        };

        let is_audio = track_code.starts_with('A') && !track_code.contains('V');
        let dur = (rec_out - rec_in).max(0.05);
        let src_dur = (src_out - src_in).max(dur);
        let asset_key = format!("{reel}:{}", if is_audio { "A" } else { "V" });
        let asset_id = if let Some(&aid) = asset_by_key.get(&asset_key) {
            if let Some(a) = project.assets.iter_mut().find(|a| a.id == aid) {
                a.duration = a.duration.max(src_out);
            }
            aid
        } else {
            let aid = project.alloc_id();
            project.assets.push(MediaAsset {
                id: aid,
                name: format!("{reel}.{}", if is_audio { "wav" } else { "mp4" }),
                path: PathBuf::from(format!("{reel}.{}", if is_audio { "wav" } else { "mp4" })),
                kind: if is_audio {
                    MediaKind::Audio
                } else {
                    MediaKind::Video
                },
                duration: src_out.max(dur),
                width: if is_audio { 0 } else { project.width },
                height: if is_audio { 0 } else { project.height },
                fps,
                has_audio: is_audio,
                procedural_tag: None,
            });
            asset_by_key.insert(asset_key, aid);
            aid
        };

        let cid = project.alloc_id();
        let content = if is_audio {
            ClipContent::Audio {
                asset_id,
                audio: AudioProperties::default(),
            }
        } else {
            ClipContent::Video {
                asset_id,
                audio: AudioProperties::default(),
            }
        };
        let mut clip = Clip::new(cid, format!("{reel} #{:03}", parsed_events + 1), rec_in, dur, content);
        clip.source_in = src_in;
        if src_dur > 0.05 && (src_dur - dur).abs() > 0.05 {
            clip.playback_rate = (src_dur / dur).clamp(0.1, 8.0);
        }
        if let Some(df) = dissolve_frames {
            clip.transition_in = ClipTransition {
                kind: TransitionKind::CrossDissolve,
                duration: (df / fps).clamp(0.05, dur * 0.5),
                easing: Easing::EaseInOut,
            };
        }
        project.add_clip_to_track(if is_audio { a_track_id } else { v_track_id }, clip);
        last_clip_id = Some(cid);
        parsed_events += 1;
    }

    if parsed_events == 0 && project.markers.is_empty() {
        return Err(anyhow!("No valid CMX 3600 EDL events found"));
    }
    Ok(project)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn xml_unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn format_fcpxml_time(sec: f64) -> String {
    let millis = (sec.max(0.0) * 1000.0).round() as i64;
    format!("{millis}/1000s")
}

fn parse_fcpxml_time(raw: &str) -> Option<f64> {
    let s = raw.trim().trim_end_matches('s');
    if let Some((num, den)) = s.split_once('/') {
        let n: f64 = num.trim().parse().ok()?;
        let d: f64 = den.trim().parse().ok()?;
        if d.abs() < 1e-9 {
            return None;
        }
        Some(n / d)
    } else {
        s.parse::<f64>().ok()
    }
}

/// Exports the project timeline to Final Cut Pro FCPXML 1.9 format.
pub fn export_fcpxml(project: &Project) -> String {
    let fps = project.fps.round().max(1.0) as u32;
    let total_dur = project.total_duration().max(1.0);
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<!DOCTYPE fcpxml>\n");
    out.push_str("<fcpxml version=\"1.9\">\n");
    out.push_str("  <resources>\n");
    out.push_str(&format!(
        "    <format id=\"r1\" name=\"FFVideoFormat{}p{}\" frameDuration=\"1/{}s\" width=\"{}\" height=\"{}\"/>\n",
        project.height, fps, fps, project.width, project.height
    ));

    let mut asset_ref_map: HashMap<u64, String> = HashMap::new();
    for (idx, asset) in project.assets.iter().enumerate() {
        let rid = format!("r{}", idx + 2);
        asset_ref_map.insert(asset.id, rid.clone());
        let src = format!("file://{}", asset.path.display());
        out.push_str(&format!(
            "    <asset id=\"{}\" name=\"{}\" src=\"{}\" start=\"0/1000s\" duration=\"{}\" hasVideo=\"{}\" hasAudio=\"{}\"/>\n",
            rid,
            xml_escape(&asset.name),
            xml_escape(&src),
            format_fcpxml_time(asset.duration),
            i32::from(asset.kind != MediaKind::Audio),
            i32::from(asset.has_audio || asset.kind == MediaKind::Audio),
        ));
    }
    out.push_str("  </resources>\n");
    out.push_str("  <library>\n");
    out.push_str("    <event name=\"Rust Video Editor Export\">\n");
    out.push_str(&format!(
        "      <project name=\"{}\">\n",
        xml_escape(&project.name)
    ));
    out.push_str(&format!(
        "        <sequence format=\"r1\" duration=\"{}\" tcStart=\"0/1000s\" tcFormat=\"NDF\">\n",
        format_fcpxml_time(total_dur)
    ));
    out.push_str("          <spine>\n");

    for (ti, track) in project.tracks.iter().enumerate() {
        let lane = match track.kind {
            TrackKind::Video => ti as i32,
            TrackKind::Audio => -(ti as i32 + 1),
        };
        let mut clips: Vec<&Clip> = track.clips.iter().collect();
        clips.sort_by(|a, b| a.start_time.total_cmp(&b.start_time));
        for clip in clips {
            let offset_s = format_fcpxml_time(clip.start_time);
            let start_s = format_fcpxml_time(clip.source_in);
            let dur_s = format_fcpxml_time(clip.duration);
            if clip.transition_in.is_active() {
                out.push_str(&format!(
                    "            <transition name=\"{}\" offset=\"{}\" duration=\"{}\"/>\n",
                    xml_escape(clip.transition_in.kind.label()),
                    offset_s,
                    format_fcpxml_time(clip.transition_in.duration),
                ));
            }
            match &clip.content {
                ClipContent::Video { asset_id, .. }
                | ClipContent::Image { asset_id }
                | ClipContent::Audio { asset_id, .. } => {
                    let rref = asset_ref_map
                        .get(asset_id)
                        .map(|s| s.as_str())
                        .unwrap_or("r1");
                    out.push_str(&format!(
                        "            <asset-clip ref=\"{}\" name=\"{}\" lane=\"{}\" offset=\"{}\" start=\"{}\" duration=\"{}\"/>\n",
                        rref,
                        xml_escape(&clip.name),
                        lane,
                        offset_s,
                        start_s,
                        dur_s,
                    ));
                }
                ClipContent::Text(tp) => {
                    out.push_str(&format!(
                        "            <title name=\"{}\" lane=\"{}\" offset=\"{}\" duration=\"{}\"><text>{}</text></title>\n",
                        xml_escape(&clip.name),
                        lane,
                        offset_s,
                        dur_s,
                        xml_escape(&tp.text),
                    ));
                }
                _ => {
                    out.push_str(&format!(
                        "            <gap name=\"{}\" lane=\"{}\" offset=\"{}\" duration=\"{}\"/>\n",
                        xml_escape(&clip.name),
                        lane,
                        offset_s,
                        dur_s,
                    ));
                }
            }
        }
    }

    let mut markers = project.markers.clone();
    markers.sort_by(|a, b| a.time.total_cmp(&b.time));
    for m in markers {
        out.push_str(&format!(
            "            <marker start=\"{}\" duration=\"1/1000s\" value=\"{}\"/>\n",
            format_fcpxml_time(m.time),
            xml_escape(&m.label),
        ));
    }

    out.push_str("          </spine>\n");
    out.push_str("        </sequence>\n");
    out.push_str("      </project>\n");
    out.push_str("    </event>\n");
    out.push_str("  </library>\n");
    out.push_str("</fcpxml>\n");
    out
}

fn extract_xml_attr(tag: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')? + start;
    Some(xml_unescape(&tag[start..end]))
}

/// Imports a Final Cut Pro FCPXML 1.x document into a `Project`.
pub fn import_fcpxml(xml: &str) -> Result<Project> {
    if !xml.contains("<fcpxml") {
        return Err(anyhow!("Input is not a valid FCPXML document"));
    }
    let mut project = Project::default();
    let v_track_id = project
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Video)
        .map(|t| t.id)
        .ok_or_else(|| anyhow!("Missing video track"))?;
    let a_track_id = project
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Audio)
        .map(|t| t.id)
        .ok_or_else(|| anyhow!("Missing audio track"))?;

    let mut ref_to_asset: HashMap<String, (u64, MediaKind)> = HashMap::new();
    let mut pending_transition_dur: Option<f64> = None;

    // Lightweight linear tag scan
    let bytes = xml.as_bytes();
    let mut pos = 0usize;
    while let Some(lt) = xml[pos..].find('<') {
        let tag_start = pos + lt;
        let Some(gt_rel) = xml[tag_start..].find('>') else {
            break;
        };
        let tag_end = tag_start + gt_rel;
        let tag = &xml[tag_start + 1..tag_end];
        pos = tag_end + 1;

        if tag.starts_with('/') || tag.starts_with('!') || tag.starts_with('?') {
            continue;
        }
        let tag_name = tag
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("");

        match tag_name {
            "format" => {
                if let Some(w) = extract_xml_attr(tag, "width").and_then(|s| s.parse().ok()) {
                    project.width = w;
                }
                if let Some(h) = extract_xml_attr(tag, "height").and_then(|s| s.parse().ok()) {
                    project.height = h;
                }
                if let Some(fd) =
                    extract_xml_attr(tag, "frameDuration").and_then(|s| parse_fcpxml_time(&s))
                {
                    if fd > 1e-4 {
                        project.fps = (1.0 / fd).clamp(1.0, 120.0);
                    }
                }
            }
            "project" => {
                if let Some(name) = extract_xml_attr(tag, "name") {
                    if !name.is_empty() {
                        project.name = name;
                    }
                }
            }
            "asset" => {
                let rid = extract_xml_attr(tag, "id").unwrap_or_default();
                let name = extract_xml_attr(tag, "name").unwrap_or_else(|| "Media".to_string());
                let src = extract_xml_attr(tag, "src").unwrap_or_default();
                let path_str = src.strip_prefix("file://").unwrap_or(&src);
                let dur = extract_xml_attr(tag, "duration")
                    .and_then(|s| parse_fcpxml_time(&s))
                    .unwrap_or(5.0)
                    .max(0.1);
                let has_video = extract_xml_attr(tag, "hasVideo").as_deref() != Some("0");
                let has_audio = extract_xml_attr(tag, "hasAudio").as_deref() == Some("1");
                let kind = if has_video {
                    MediaKind::Video
                } else {
                    MediaKind::Audio
                };
                let aid = project.alloc_id();
                project.assets.push(MediaAsset {
                    id: aid,
                    name,
                    path: PathBuf::from(path_str),
                    kind,
                    duration: dur,
                    width: if has_video { project.width } else { 0 },
                    height: if has_video { project.height } else { 0 },
                    fps: project.fps,
                    has_audio,
                    procedural_tag: None,
                });
                if !rid.is_empty() {
                    ref_to_asset.insert(rid, (aid, kind));
                }
            }
            "transition" => {
                pending_transition_dur =
                    extract_xml_attr(tag, "duration").and_then(|s| parse_fcpxml_time(&s));
            }
            "asset-clip" => {
                let rref = extract_xml_attr(tag, "ref").unwrap_or_default();
                let name = extract_xml_attr(tag, "name").unwrap_or_else(|| "Clip".to_string());
                let offset = extract_xml_attr(tag, "offset")
                    .and_then(|s| parse_fcpxml_time(&s))
                    .unwrap_or(0.0)
                    .max(0.0);
                let start = extract_xml_attr(tag, "start")
                    .and_then(|s| parse_fcpxml_time(&s))
                    .unwrap_or(0.0)
                    .max(0.0);
                let dur = extract_xml_attr(tag, "duration")
                    .and_then(|s| parse_fcpxml_time(&s))
                    .unwrap_or(3.0)
                    .max(0.05);
                let lane: i32 = extract_xml_attr(tag, "lane")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);

                if let Some(&(aid, kind)) = ref_to_asset.get(&rref) {
                    let is_audio = kind == MediaKind::Audio || lane < 0;
                    let cid = project.alloc_id();
                    let content = if is_audio {
                        ClipContent::Audio {
                            asset_id: aid,
                            audio: AudioProperties::default(),
                        }
                    } else {
                        ClipContent::Video {
                            asset_id: aid,
                            audio: AudioProperties::default(),
                        }
                    };
                    let mut clip = Clip::new(cid, name, offset, dur, content);
                    clip.source_in = start;
                    if let Some(td) = pending_transition_dur.take() {
                        clip.transition_in = ClipTransition {
                            kind: TransitionKind::CrossDissolve,
                            duration: td.clamp(0.05, dur * 0.5),
                            easing: Easing::EaseInOut,
                        };
                    }
                    project.add_clip_to_track(if is_audio { a_track_id } else { v_track_id }, clip);
                }
            }
            "title" => {
                let name = extract_xml_attr(tag, "name").unwrap_or_else(|| "Title".to_string());
                let offset = extract_xml_attr(tag, "offset")
                    .and_then(|s| parse_fcpxml_time(&s))
                    .unwrap_or(0.0)
                    .max(0.0);
                let dur = extract_xml_attr(tag, "duration")
                    .and_then(|s| parse_fcpxml_time(&s))
                    .unwrap_or(3.0)
                    .max(0.05);
                let mut body = name.clone();
                if let Some(end_title) = xml[pos..].find("</title>") {
                    let inner = &xml[pos..pos + end_title];
                    if let (Some(ts), Some(te)) = (inner.find("<text>"), inner.find("</text>")) {
                        if te > ts + 6 {
                            body = xml_unescape(&inner[ts + 6..te]);
                        }
                    }
                }
                let mut tp = TextProperties::default();
                tp.text = body;
                let cid = project.alloc_id();
                let clip = Clip::new(cid, name, offset, dur, ClipContent::Text(tp));
                project.add_clip_to_track(v_track_id, clip);
            }
            "marker" => {
                if let Some(t) =
                    extract_xml_attr(tag, "start").and_then(|s| parse_fcpxml_time(&s))
                {
                    let label =
                        extract_xml_attr(tag, "value").unwrap_or_else(|| "Marker".to_string());
                    let mid = project.alloc_id();
                    project.markers.push(TimelineMarker {
                        id: mid,
                        time: t.max(0.0),
                        label,
                        color: [255, 200, 80],
                    });
                }
            }
            _ => {}
        }
        let _ = bytes;
    }

    Ok(project)
}

/// Formats a timestamp in seconds as YouTube chapter format (`MM:SS` or `H:MM:SS`).
fn format_chapter_timestamp(sec: f64) -> String {
    let total = sec.max(0.0).floor() as u64;
    let h = total / 3600;
    let m = (total / 60) % 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Generates a YouTube-ready chapter list (`00:00 Intro`) sorted by timestamp from `project.markers`.
pub fn export_chapters_youtube(project: &Project) -> String {
    let mut markers = project.markers.clone();
    markers.sort_by(|a, b| a.time.total_cmp(&b.time));
    let mut out = String::new();
    if markers.is_empty() {
        out.push_str("00:00 Start\n");
        return out;
    }
    if markers[0].time >= 1.0 {
        out.push_str("00:00 Intro\n");
    }
    for m in &markers {
        let label = m.label.trim();
        let clean = if label.is_empty() { "Chapter" } else { label };
        out.push_str(&format!(
            "{} {}\n",
            format_chapter_timestamp(m.time),
            clean.replace('\n', " ")
        ));
    }
    out
}

/// Generates an FFmpeg `;FFMETADATA1` chapter metadata file from `project.markers` for MP4/MKV muxing.
pub fn export_ffmpeg_chapters_metadata(project: &Project) -> String {
    let mut markers = project.markers.clone();
    markers.sort_by(|a, b| a.time.total_cmp(&b.time));
    let total_ms = (project.total_duration().max(0.1) * 1000.0).round() as u64;
    let mut out = String::from(";FFMETADATA1\n");
    if !project.name.trim().is_empty() {
        out.push_str(&format!("title={}\n", project.name.replace('\n', " ")));
    }
    if markers.is_empty() {
        return out;
    }
    for (idx, m) in markers.iter().enumerate() {
        let start_ms = (m.time.max(0.0) * 1000.0).round() as u64;
        let end_ms = markers
            .get(idx + 1)
            .map(|n| (n.time.max(0.0) * 1000.0).round() as u64)
            .unwrap_or(total_ms)
            .max(start_ms + 1);
        out.push_str("\n[CHAPTER]\n");
        out.push_str("TIMEBASE=1/1000\n");
        out.push_str(&format!("START={start_ms}\n"));
        out.push_str(&format!("END={end_ms}\n"));
        out.push_str(&format!("title={}\n", m.label.replace('\n', " ")));
    }
    out
}
