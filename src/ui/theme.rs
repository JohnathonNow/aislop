//! Unified dark-studio theme, color palette, and clean button / tab / pill helpers.

use eframe::egui;

pub const BG_APP: egui::Color32 = egui::Color32::from_rgb(16, 18, 24);
pub const BG_PANEL: egui::Color32 = egui::Color32::from_rgb(21, 24, 32);
pub const BG_SURFACE: egui::Color32 = egui::Color32::from_rgb(28, 32, 43);
pub const BG_CARD: egui::Color32 = egui::Color32::from_rgb(26, 30, 40);
pub const BG_HOVER: egui::Color32 = egui::Color32::from_rgb(38, 44, 58);
pub const BG_PRESSED: egui::Color32 = egui::Color32::from_rgb(46, 54, 72);
pub const BORDER_SUBTLE: egui::Color32 = egui::Color32::from_rgb(44, 50, 66);
pub const BORDER_FOCUS: egui::Color32 = egui::Color32::from_rgb(78, 148, 255);

pub const ACCENT_BLUE: egui::Color32 = egui::Color32::from_rgb(52, 128, 245);
pub const ACCENT_BLUE_SOFT: egui::Color32 = egui::Color32::from_rgb(34, 62, 108);
pub const ACCENT_GREEN: egui::Color32 = egui::Color32::from_rgb(46, 168, 112);
pub const ACCENT_RED: egui::Color32 = egui::Color32::from_rgb(212, 58, 68);
pub const ACCENT_RED_SOFT: egui::Color32 = egui::Color32::from_rgb(82, 30, 36);
pub const ACCENT_AMBER: egui::Color32 = egui::Color32::from_rgb(235, 178, 66);
pub const ACCENT_PURPLE: egui::Color32 = egui::Color32::from_rgb(156, 86, 224);

pub const TEXT_PRIMARY: egui::Color32 = egui::Color32::from_rgb(232, 236, 244);
pub const TEXT_SECONDARY: egui::Color32 = egui::Color32::from_rgb(162, 170, 188);
pub const TEXT_MUTED: egui::Color32 = egui::Color32::from_rgb(116, 124, 142);

/// Applies a clean, modern dark-studio NLE theme to `ctx`.
pub fn apply_studio_theme(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();

    style.spacing.item_spacing = egui::vec2(6.0, 5.0);
    style.spacing.button_padding = egui::vec2(8.0, 4.0);
    style.spacing.menu_margin = egui::Margin::same(6);
    style.spacing.window_margin = egui::Margin::same(10);
    style.spacing.interact_size.y = 22.0;
    style.spacing.combo_height = 240.0;

    let mut v = egui::Visuals::dark();
    v.dark_mode = true;
    v.override_text_color = Some(TEXT_PRIMARY);
    v.panel_fill = BG_PANEL;
    v.window_fill = egui::Color32::from_rgb(24, 27, 36);
    v.extreme_bg_color = BG_APP;
    v.faint_bg_color = egui::Color32::from_rgb(25, 29, 39);
    v.code_bg_color = egui::Color32::from_rgb(18, 21, 28);
    v.window_corner_radius = egui::CornerRadius::same(8);
    v.menu_corner_radius = egui::CornerRadius::same(7);
    v.window_stroke = egui::Stroke::new(1.0_f32, BORDER_SUBTLE);
    v.popup_shadow = egui::epaint::Shadow {
        offset: [0, 4],
        blur: 14,
        spread: 0,
        color: egui::Color32::from_black_alpha(110),
    };

    v.selection.bg_fill = ACCENT_BLUE_SOFT;
    v.selection.stroke = egui::Stroke::new(1.0_f32, BORDER_FOCUS);

    let r5 = egui::CornerRadius::same(5);

    v.widgets.noninteractive.bg_fill = BG_PANEL;
    v.widgets.noninteractive.weak_bg_fill = BG_PANEL;
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, BORDER_SUBTLE);
    v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, TEXT_SECONDARY);
    v.widgets.noninteractive.corner_radius = r5;

    v.widgets.inactive.bg_fill = BG_SURFACE;
    v.widgets.inactive.weak_bg_fill = egui::Color32::from_rgb(26, 30, 40);
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(42, 48, 64));
    v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, TEXT_PRIMARY);
    v.widgets.inactive.corner_radius = r5;

    v.widgets.hovered.bg_fill = BG_HOVER;
    v.widgets.hovered.weak_bg_fill = BG_HOVER;
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(68, 78, 102));
    v.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::WHITE);
    v.widgets.hovered.corner_radius = r5;
    v.widgets.hovered.expansion = 0.0;

    v.widgets.active.bg_fill = BG_PRESSED;
    v.widgets.active.weak_bg_fill = BG_PRESSED;
    v.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, BORDER_FOCUS);
    v.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::WHITE);
    v.widgets.active.corner_radius = r5;
    v.widgets.active.expansion = 0.0;

    v.widgets.open.bg_fill = BG_HOVER;
    v.widgets.open.weak_bg_fill = BG_HOVER;
    v.widgets.open.bg_stroke = egui::Stroke::new(1.0_f32, BORDER_FOCUS);
    v.widgets.open.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::WHITE);
    v.widgets.open.corner_radius = r5;

    style.visuals = v;
    ctx.set_style(style);
}

/// Primary accent action button (e.g. Export, Import).
pub fn primary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let btn = egui::Button::new(
        egui::RichText::new(label)
            .strong()
            .color(egui::Color32::WHITE),
    )
    .fill(ACCENT_BLUE)
    .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(82, 152, 255)))
    .corner_radius(egui::CornerRadius::same(5));
    ui.add(btn)
}

/// Compact muted-danger button (e.g. Delete) that stands out cleanly without visual glare.
pub fn danger_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    let btn = egui::Button::new(
        egui::RichText::new(label)
            .small()
            .color(if enabled {
                egui::Color32::from_rgb(255, 145, 150)
            } else {
                TEXT_MUTED
            }),
    )
    .fill(if enabled { ACCENT_RED_SOFT } else { BG_SURFACE })
    .stroke(egui::Stroke::new(
        1.0_f32,
        if enabled {
            egui::Color32::from_rgb(130, 48, 56)
        } else {
            BORDER_SUBTLE
        },
    ))
    .corner_radius(egui::CornerRadius::same(5));
    ui.add_enabled(enabled, btn)
}

/// High-visibility recording stop button.
pub fn record_stop_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let btn = egui::Button::new(
        egui::RichText::new(label)
            .strong()
            .color(egui::Color32::WHITE),
    )
    .fill(ACCENT_RED)
    .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(250, 105, 115)))
    .corner_radius(egui::CornerRadius::same(5));
    ui.add(btn)
}

/// Compact pill toggle button for toolbar switches (replaces noisy flat checkboxes & labels).
pub fn pill_toggle(ui: &mut egui::Ui, active: bool, label: &str) -> egui::Response {
    let (fill, stroke, text_col) = if active {
        (
            ACCENT_BLUE_SOFT,
            egui::Stroke::new(1.0_f32, BORDER_FOCUS),
            egui::Color32::from_rgb(220, 236, 255),
        )
    } else {
        (
            egui::Color32::TRANSPARENT,
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(44, 50, 66)),
            TEXT_SECONDARY,
        )
    };
    let btn = egui::Button::new(egui::RichText::new(label).small().color(text_col))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(egui::CornerRadius::same(5));
    ui.add(btn)
}

/// Compact segmented tool button (for timeline tools V/C/Y/U/N and monitor switches).
pub fn tool_chip(ui: &mut egui::Ui, active: bool, label: &str) -> egui::Response {
    let (fill, stroke, text_col) = if active {
        (
            ACCENT_BLUE,
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(95, 165, 255)),
            egui::Color32::WHITE,
        )
    } else {
        (
            BG_SURFACE,
            egui::Stroke::new(1.0_f32, BORDER_SUBTLE),
            TEXT_SECONDARY,
        )
    };
    let btn = egui::Button::new(egui::RichText::new(label).small().strong().color(text_col))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(egui::CornerRadius::same(4));
    ui.add(btn)
}

/// Full-width clean segmented tab bar for sidebars (Media Bin, Inspector).
pub fn segmented_tabs<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    current: &mut T,
    items: &[(T, &str)],
) -> bool {
    let mut changed = false;
    let count = items.len().max(1);
    egui::Frame::new()
        .fill(BG_APP)
        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::same(2))
        .show(ui, |ui| {
            ui.columns(count, |cols| {
                for (i, &(val, label)) in items.iter().enumerate() {
                    let active = *current == val;
                    let fill = if active {
                        ACCENT_BLUE_SOFT
                    } else {
                        egui::Color32::TRANSPARENT
                    };
                    let stroke = if active {
                        egui::Stroke::new(1.0_f32, BORDER_FOCUS)
                    } else {
                        egui::Stroke::NONE
                    };
                    let text_col = if active {
                        egui::Color32::WHITE
                    } else {
                        TEXT_SECONDARY
                    };
                    let btn = egui::Button::new(
                        egui::RichText::new(label).small().strong().color(text_col),
                    )
                    .fill(fill)
                    .stroke(stroke)
                    .corner_radius(egui::CornerRadius::same(4));
                    if cols[i]
                        .add_sized([cols[i].available_width(), 22.0], btn)
                        .clicked()
                    {
                        *current = val;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// Clean elevated card container for Media Bin items & Inspector groups.
pub fn card_frame(fill: Option<egui::Color32>) -> egui::Frame {
    egui::Frame::new()
        .fill(fill.unwrap_or(BG_CARD))
        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(8, 6))
}
