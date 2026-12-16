use crate::appwindow::RnAppWindow;
use adw::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, ColorDialog, ColorDialogButton, DrawingArea, Entry,
    EventControllerLegacy, FileDialog, FileFilter, FlowBox, Frame, Grid, Label, Orientation,
    PolicyType, Revealer, RevealerTransitionType, ScrolledWindow, SelectionMode, Separator,
    SpinButton, ToggleButton, Window, gdk, gio, glib, glib::clone, subclass::prelude::*,
};
use rnote_engine::handwriting::{CustomGlyph, CustomHandwritingFont};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

struct BuiltinTemplate {
    id: &'static str,
    title: &'static str,
    subtitle: &'static str,
}

const BUILTIN_TEMPLATES: &[BuiltinTemplate] = &[
    BuiltinTemplate {
        id: "coord",
        title: "Koordinatensystem",
        subtitle: "x/y-Achsen mit Pfeilen und Gitter",
    },
    BuiltinTemplate {
        id: "grid",
        title: "Rechen- / Karokästchen-Block",
        subtitle: "Kästchenraster in Wunschgröße",
    },
    BuiltinTemplate {
        id: "table",
        title: "Tabelle",
        subtitle: "Spalten, Zeilen & Kopfzeile anpassbar",
    },
    BuiltinTemplate {
        id: "card",
        title: "Merke- / Karteikarten-Box",
        subtitle: "Kasten mit Titel & Farbe",
    },
    BuiltinTemplate {
        id: "venn",
        title: "Venn-Diagramm",
        subtitle: "2 oder 3 Mengen-Kreise",
    },
    BuiltinTemplate {
        id: "timeline",
        title: "Zeitstrahl / Prozesspfeil",
        subtitle: "Länge & Stationen anpassbar",
    },
];

const PRESET_COLORS: &[(&str, &str)] = &[
    ("Dunkelgrau", "#1e293b"),
    ("Blau", "#3584e4"),
    ("Rot", "#e01b24"),
    ("Grün", "#2ec27e"),
    ("Gold", "#e5a50a"),
    ("Lila", "#9141ac"),
];

#[derive(Debug, Clone)]
struct TemplateParams {
    color_hex: String,
    width: u32,
    height: u32,
    cell_size: u32,
    cols: u32,
    rows: u32,
    stroke_width: f64,
    title: String,
}

impl Default for TemplateParams {
    fn default() -> Self {
        Self {
            color_hex: "#1e293b".to_string(),
            width: 480,
            height: 320,
            cell_size: 24,
            cols: 3,
            rows: 4,
            stroke_width: 2.0,
            title: "MERKE".to_string(),
        }
    }
}

fn rgba_to_hex(rgba: &gdk::RGBA) -> String {
    let r = (rgba.red().clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (rgba.green().clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (rgba.blue().clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn builtin_svg_for_id(id: &str, params: &TemplateParams) -> String {
    let w = params.width.clamp(120, 2000);
    let h = params.height.clamp(80, 2000);
    let sw = params.stroke_width.clamp(0.5, 10.0);
    let color = &params.color_hex;

    match id {
        "coord" => {
            let step = params.cell_size.max(12);
            let cx = w / 2;
            let cy = h / 2;
            let pad = 20u32.min(w / 10).min(h / 10).max(8);
            let grid_sw = (sw * 0.45).max(0.5);
            let mut grid = String::new();

            let mut x = cx % step;
            while x < w - pad {
                if x > pad && x != cx {
                    grid.push_str(&format!(
                        r##"<line x1="{x}" y1="{pad}" x2="{x}" y2="{y1}" stroke="{color}" stroke-width="{grid_sw:.2}" stroke-opacity="0.30"/>"##,
                        y1 = h - pad
                    ));
                }
                x += step;
            }
            let mut y = cy % step;
            while y < h - pad {
                if y > pad && y != cy {
                    grid.push_str(&format!(
                        r##"<line x1="{pad}" y1="{y}" x2="{x1}" y2="{y}" stroke="{color}" stroke-width="{grid_sw:.2}" stroke-opacity="0.30"/>"##,
                        x1 = w - pad
                    ));
                }
                y += step;
            }

            let arrow = (sw * 3.0 + 4.0).clamp(7.0, 16.0);
            let x_end = w - pad;
            let y_top = pad;
            let y_bot = h - pad;
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">
{grid}
<line x1="{pad}" y1="{cy}" x2="{x_end}" y2="{cy}" stroke="{color}" stroke-width="{sw:.2}"/>
<line x1="{cx}" y1="{y_bot}" x2="{cx}" y2="{y_top}" stroke="{color}" stroke-width="{sw:.2}"/>
<polygon points="{tip_x:.1},{cy} {base_x:.1},{ay0:.1} {base_x:.1},{ay1:.1}" fill="{color}"/>
<polygon points="{cx},{tip_y:.1} {ax0:.1},{base_y:.1} {ax1:.1},{base_y:.1}" fill="{color}"/>
<text x="{lx}" y="{ly}" font-family="sans-serif" font-size="16" font-weight="600" fill="{color}">x</text>
<text x="{yx}" y="{yy}" font-family="sans-serif" font-size="16" font-weight="600" fill="{color}">y</text>
</svg>"##,
                tip_x = x_end as f64 + 4.0,
                base_x = x_end as f64 - arrow,
                ay0 = cy as f64 - arrow * 0.55,
                ay1 = cy as f64 + arrow * 0.55,
                tip_y = y_top as f64 - 4.0,
                base_y = y_top as f64 + arrow,
                ax0 = cx as f64 - arrow * 0.55,
                ax1 = cx as f64 + arrow * 0.55,
                lx = x_end.saturating_sub(8),
                ly = cy.saturating_sub(12),
                yx = cx + 12,
                yy = y_top + 14,
            )
        }
        "grid" => {
            let cell = params.cell_size.max(8);
            let grid_sw = (sw * 0.5).max(0.5);
            let mut lines = String::new();
            for x in (0..=w).step_by(cell as usize) {
                lines.push_str(&format!(
                    r##"<line x1="{x}" y1="0" x2="{x}" y2="{h}" stroke="{color}" stroke-width="{grid_sw:.2}" stroke-opacity="0.45"/>"##
                ));
            }
            for y in (0..=h).step_by(cell as usize) {
                lines.push_str(&format!(
                    r##"<line x1="0" y1="{y}" x2="{w}" y2="{y}" stroke="{color}" stroke-width="{grid_sw:.2}" stroke-opacity="0.45"/>"##
                ));
            }
            let border_sw = (sw * 0.85).max(1.0);
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">
<rect x="0.5" y="0.5" width="{bw}" height="{bh}" fill="none" stroke="{color}" stroke-width="{border_sw:.2}" stroke-opacity="0.8"/>
{lines}
</svg>"##,
                bw = w.saturating_sub(1),
                bh = h.saturating_sub(1),
            )
        }
        "table" => {
            let cols = params.cols.clamp(2, 12);
            let rows = params.rows.clamp(2, 15);
            let header_h = ((h as f64 / rows as f64).clamp(32.0, 56.0)).round();
            let body_rows = rows.saturating_sub(1).max(1);
            let row_h = (h as f64 - 2.0 - header_h) / body_rows as f64;
            let col_w = (w as f64 - 2.0) / cols as f64;
            let inner_sw = (sw * 0.65).max(0.8);
            let mut grid = String::new();
            for r in 1..body_rows {
                let y = 1.0 + header_h + r as f64 * row_h;
                grid.push_str(&format!(
                    r##"<line x1="1" y1="{y:.1}" x2="{x_end}" y2="{y:.1}" stroke="{color}" stroke-width="{inner_sw:.2}" stroke-opacity="0.65"/>"##,
                    x_end = w.saturating_sub(1),
                ));
            }
            for c in 1..cols {
                let x = 1.0 + c as f64 * col_w;
                grid.push_str(&format!(
                    r##"<line x1="{x:.1}" y1="1" x2="{x:.1}" y2="{y_end}" stroke="{color}" stroke-width="{inner_sw:.2}" stroke-opacity="0.7"/>"##,
                    y_end = h.saturating_sub(1),
                ));
            }
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">
<rect x="1" y="1" width="{bw}" height="{hh:.1}" fill="{color}" fill-opacity="0.14"/>
<rect x="1" y="1" width="{bw}" height="{bh}" rx="6" fill="none" stroke="{color}" stroke-width="{sw:.2}"/>
<line x1="1" y1="{hy:.1}" x2="{bw1}" y2="{hy:.1}" stroke="{color}" stroke-width="{sw:.2}"/>
{grid}
</svg>"##,
                bw = w.saturating_sub(2),
                bw1 = w.saturating_sub(1),
                bh = h.saturating_sub(2),
                hh = header_h,
                hy = 1.0 + header_h,
            )
        }
        "card" => {
            let title_text = if params.title.trim().is_empty() {
                "MERKE"
            } else {
                params.title.trim()
            };
            let title_escaped = xml_escape(title_text);
            let inner_sw = (sw * 0.8).max(1.0);
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">
<rect x="2" y="2" width="{bw}" height="{bh}" rx="12" fill="{color}" fill-opacity="0.09" stroke="{color}" stroke-width="{sw:.2}"/>
<path d="M 2 44 L {x1} 44" stroke="{color}" stroke-width="{inner_sw:.2}"/>
<text x="18" y="29" font-family="sans-serif" font-size="17" font-weight="700" fill="{color}">{title_escaped}</text>
</svg>"##,
                bw = w.saturating_sub(4),
                bh = h.saturating_sub(4),
                x1 = w.saturating_sub(2),
            )
        }
        "venn" => {
            let two_color = "#e01b24";
            let third_color = "#2ec27e";
            if params.cols >= 3 {
                let r = (w.min(h) as f64 * 0.27).max(36.0);
                let cx = w as f64 * 0.5;
                let cy1 = h as f64 * 0.36;
                let cy2 = h as f64 * 0.63;
                let dx = r * 0.62;
                format!(
                    r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">
<circle cx="{cx:.1}" cy="{cy1:.1}" r="{r:.1}" fill="{color}" fill-opacity="0.12" stroke="{color}" stroke-width="{sw:.2}"/>
<circle cx="{lx:.1}" cy="{cy2:.1}" r="{r:.1}" fill="{two_color}" fill-opacity="0.12" stroke="{two_color}" stroke-width="{sw:.2}"/>
<circle cx="{rx:.1}" cy="{cy2:.1}" r="{r:.1}" fill="{third_color}" fill-opacity="0.12" stroke="{third_color}" stroke-width="{sw:.2}"/>
</svg>"##,
                    lx = cx - dx,
                    rx = cx + dx,
                )
            } else {
                let r = (h as f64 * 0.38).min(w as f64 * 0.28).max(36.0);
                let cy = h as f64 * 0.5;
                let c1 = w as f64 * 0.5 - r * 0.54;
                let c2 = w as f64 * 0.5 + r * 0.54;
                format!(
                    r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">
<circle cx="{c1:.1}" cy="{cy:.1}" r="{r:.1}" fill="{color}" fill-opacity="0.12" stroke="{color}" stroke-width="{sw:.2}"/>
<circle cx="{c2:.1}" cy="{cy:.1}" r="{r:.1}" fill="{two_color}" fill-opacity="0.12" stroke="{two_color}" stroke-width="{sw:.2}"/>
</svg>"##
                )
            }
        }
        "timeline" => {
            let stations = params.cols.clamp(2, 12);
            let cy = h / 2;
            let start_x = 24.0_f64;
            let end_x = (w as f64 - 28.0).max(start_x + 80.0);
            let first_tick = start_x + 42.0;
            let last_tick = (end_x - 36.0).max(first_tick + 20.0);
            let tick_h = (h as f64 * 0.20).clamp(14.0, 32.0);
            let dot_r = (sw * 2.2 + 2.0).clamp(4.5, 9.0);
            let tick_sw = (sw * 0.7).max(1.0);
            let mut ticks = String::new();
            for i in 0..stations {
                let frac = i as f64 / (stations - 1) as f64;
                let x = first_tick + frac * (last_tick - first_tick);
                ticks.push_str(&format!(
                    r##"<line x1="{x:.1}" y1="{y0:.1}" x2="{x:.1}" y2="{y1:.1}" stroke="{color}" stroke-width="{tick_sw:.2}" stroke-opacity="0.65"/>
<circle cx="{x:.1}" cy="{cy}" r="{dot_r:.1}" fill="{color}" stroke="{color}" stroke-width="{tick_sw:.2}"/>"##,
                    y0 = cy as f64 - tick_h,
                    y1 = cy as f64 + tick_h,
                ));
            }
            let line_sw = (sw * 1.25).max(1.8);
            let tip_x = end_x + 12.0;
            let base_x = end_x - 8.0;
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">
<line x1="{start_x:.1}" y1="{cy}" x2="{end_x:.1}" y2="{cy}" stroke="{color}" stroke-width="{line_sw:.2}"/>
<polygon points="{tip_x:.1},{cy} {base_x:.1},{ay0:.1} {base_x:.1},{ay1:.1}" fill="{color}"/>
{ticks}
</svg>"##,
                ay0 = cy as f64 - 9.0,
                ay1 = cy as f64 + 9.0,
            )
        }
        _ => String::new(),
    }
}

fn templates_dir() -> PathBuf {
    glib::user_data_dir().join("rnote").join("templates")
}

fn handwriting_fonts_dir() -> PathBuf {
    glib::user_data_dir().join("rnote").join("handwriting_fonts")
}

fn sanitize_font_filename(name: &str) -> String {
    let mut cleaned = String::with_capacity(name.len());
    for c in name.trim().chars() {
        match c {
            'ä' => cleaned.push_str("ae"),
            'ö' => cleaned.push_str("oe"),
            'ü' => cleaned.push_str("ue"),
            'Ä' => cleaned.push_str("Ae"),
            'Ö' => cleaned.push_str("Oe"),
            'Ü' => cleaned.push_str("Ue"),
            'ß' => cleaned.push_str("ss"),
            c if c.is_ascii_alphanumeric() || c == '-' || c == '_' => cleaned.push(c),
            _ => cleaned.push('_'),
        }
    }
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "meine_schrift".to_string()
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn load_custom_fonts() -> Vec<(PathBuf, CustomHandwritingFont)> {
    let dir = handwriting_fonts_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            && let Ok(raw) = std::fs::read_to_string(&path)
            && let Ok(font) = serde_json::from_str::<CustomHandwritingFont>(&raw)
        {
            out.push((path, font));
        }
    }
    out.sort_by(|a, b| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()));
    out
}

fn save_custom_font_to_disk(
    font: &CustomHandwritingFont,
    current_path: Option<&Path>,
) -> anyhow::Result<PathBuf> {
    let dir = handwriting_fonts_dir();
    std::fs::create_dir_all(&dir)?;
    let desired_name = format!("{}.json", sanitize_font_filename(&font.name));
    let target_path = match current_path {
        Some(old_path) if old_path.file_name() == Some(std::ffi::OsStr::new(&desired_name)) => {
            old_path.to_path_buf()
        }
        _ => unique_dest_path(&dir, std::ffi::OsStr::new(&desired_name)),
    };
    let json = serde_json::to_string_pretty(font)?;
    std::fs::write(&target_path, json)?;
    if let Some(old_path) = current_path
        && old_path != target_path
        && old_path.exists()
    {
        let _ = std::fs::remove_file(old_path);
    }
    Ok(target_path)
}

const RECORDER_CHARS: &[char] = &[
    'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm',
    'n', 'o', 'p', 'q', 'r', 's', 't', 'u', 'v', 'w', 'x', 'y', 'z',
    'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L', 'M',
    'N', 'O', 'P', 'Q', 'R', 'S', 'T', 'U', 'V', 'W', 'X', 'Y', 'Z',
    'ä', 'ö', 'ü', 'Ä', 'Ö', 'Ü', 'ß',
    '0', '1', '2', '3', '4', '5', '6', '7', '8', '9',
    '.', ',', '!', '?', ':', ';', '-', '+', '=', '(', ')',
];

fn is_supported_template_ext(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "svg" | "png" | "jpg" | "jpeg" | "pdf"
    )
}

fn unique_dest_path(dir: &Path, filename: &std::ffi::OsStr) -> PathBuf {
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let src_path = Path::new(filename);
    let stem = src_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "vorlage".to_string());
    let ext = src_path
        .extension()
        .map(|s| s.to_string_lossy().into_owned());
    for i in 2..=999 {
        let next_name = match &ext {
            Some(e) if !e.is_empty() => format!("{stem}_{i}.{e}"),
            _ => format!("{stem}_{i}"),
        };
        let next_path = dir.join(next_name);
        if !next_path.exists() {
            return next_path;
        }
    }
    dir.join(format!("{stem}_{}", uuid::Uuid::new_v4()))
}

fn make_spin(min: f64, max: f64, step: f64, value: f64, digits: u32) -> SpinButton {
    let spin = SpinButton::with_range(min, max, step);
    spin.set_value(value);
    spin.set_digits(digits);
    spin.set_hexpand(true);
    spin
}

mod imp {
    use super::*;

    #[derive(Debug)]
    pub(crate) struct RnTemplatesPanel {
        pub(crate) appwindow: glib::WeakRef<RnAppWindow>,
        pub(crate) import_btn: Button,
        pub(crate) color_btn: ColorDialogButton,
        pub(crate) width_spin: SpinButton,
        pub(crate) height_spin: SpinButton,
        pub(crate) cell_spin: SpinButton,
        pub(crate) cols_spin: SpinButton,
        pub(crate) rows_spin: SpinButton,
        pub(crate) stroke_spin: SpinButton,
        pub(crate) title_entry: Entry,
        pub(crate) custom_box: GtkBox,
    }

    impl Default for RnTemplatesPanel {
        fn default() -> Self {
            let color_dialog = ColorDialog::builder().title("Vorlagenfarbe").build();
            let color_btn = ColorDialogButton::new(Some(color_dialog));
            if let Ok(rgba) = gdk::RGBA::parse("#1e293b") {
                color_btn.set_rgba(&rgba);
            }
            Self {
                appwindow: glib::WeakRef::new(),
                import_btn: Button::new(),
                color_btn,
                width_spin: make_spin(120.0, 2000.0, 20.0, 480.0, 0),
                height_spin: make_spin(80.0, 2000.0, 20.0, 320.0, 0),
                cell_spin: make_spin(8.0, 120.0, 2.0, 24.0, 0),
                cols_spin: make_spin(2.0, 12.0, 1.0, 3.0, 0),
                rows_spin: make_spin(2.0, 15.0, 1.0, 4.0, 0),
                stroke_spin: make_spin(0.5, 8.0, 0.5, 2.0, 1),
                title_entry: Entry::new(),
                custom_box: GtkBox::new(Orientation::Vertical, 4),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnTemplatesPanel {
        const NAME: &'static str = "RnTemplatesPanel";
        type Type = super::RnTemplatesPanel;
        type ParentType = GtkBox;
    }

    impl ObjectImpl for RnTemplatesPanel {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_orientation(Orientation::Vertical);
            obj.set_hexpand(true);
            obj.set_vexpand(true);
            obj.add_css_class("background");
            obj.build_ui();
        }
    }

    impl WidgetImpl for RnTemplatesPanel {}
    impl BoxImpl for RnTemplatesPanel {}
}

glib::wrapper! {
    pub(crate) struct RnTemplatesPanel(ObjectSubclass<imp::RnTemplatesPanel>)
        @extends gtk4::Box, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget, gtk4::Orientable;
}

impl Default for RnTemplatesPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl RnTemplatesPanel {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn build_ui(&self) {
        let imp = self.imp();

        let toolbar = GtkBox::new(Orientation::Horizontal, 6);
        toolbar.set_margin_top(8);
        toolbar.set_margin_bottom(6);
        toolbar.set_margin_start(10);
        toolbar.set_margin_end(10);

        let title = Label::new(Some("Vorlagen & Bausteine"));
        title.set_xalign(0.0);
        title.set_hexpand(true);
        title.add_css_class("heading");

        imp.import_btn.set_icon_name("document-open-symbolic");
        imp.import_btn
            .set_tooltip_text(Some("Eigene Vorlage importieren (SVG, PNG, JPG, PDF)"));
        imp.import_btn.add_css_class("flat");

        toolbar.append(&title);
        toolbar.append(&imp.import_btn);
        self.append(&toolbar);
        self.append(&Separator::new(Orientation::Horizontal));

        let content = GtkBox::new(Orientation::Vertical, 10);
        content.set_margin_top(8);
        content.set_margin_bottom(12);
        content.set_margin_start(8);
        content.set_margin_end(8);

        // Collapsible customization section
        let customize_toggle = ToggleButton::with_label("Anpassen ▾");
        customize_toggle.add_css_class("flat");
        customize_toggle.set_active(true);
        customize_toggle.set_halign(Align::Start);

        let customize_revealer = Revealer::new();
        customize_revealer.set_transition_type(RevealerTransitionType::SlideDown);
        customize_revealer.set_reveal_child(true);
        customize_toggle.connect_toggled(clone!(
            #[weak]
            customize_revealer,
            move |btn| {
                let active = btn.is_active();
                btn.set_label(if active { "Anpassen ▾" } else { "Anpassen ▸" });
                customize_revealer.set_reveal_child(active);
            }
        ));

        let customize_card = GtkBox::new(Orientation::Vertical, 6);
        customize_card.add_css_class("card");
        customize_card.set_margin_bottom(4);

        let customize_inner = GtkBox::new(Orientation::Vertical, 6);
        customize_inner.set_margin_top(8);
        customize_inner.set_margin_bottom(8);
        customize_inner.set_margin_start(8);
        customize_inner.set_margin_end(8);

        // Color row: ColorDialogButton + quick preset dots
        let color_row = GtkBox::new(Orientation::Horizontal, 4);
        let color_lbl = Label::new(Some("Farbe"));
        color_lbl.set_xalign(0.0);
        color_lbl.set_hexpand(true);
        color_lbl.add_css_class("caption");
        color_row.append(&color_lbl);
        for &(name, hex) in PRESET_COLORS {
            let dot_btn = Button::new();
            dot_btn.add_css_class("flat");
            dot_btn.set_tooltip_text(Some(name));
            let dot = Label::new(None);
            dot.set_markup(&format!(
                "<span foreground=\"{}\" size=\"large\">●</span>",
                glib::markup_escape_text(hex)
            ));
            dot_btn.set_child(Some(&dot));
            let hex_owned = hex.to_string();
            dot_btn.connect_clicked(clone!(
                #[weak(rename_to = panel)]
                self,
                move |_| {
                    if let Ok(rgba) = gdk::RGBA::parse(&hex_owned) {
                        panel.imp().color_btn.set_rgba(&rgba);
                    }
                }
            ));
            color_row.append(&dot_btn);
        }
        color_row.append(&imp.color_btn);
        customize_inner.append(&color_row);

        let grid = Grid::new();
        grid.set_row_spacing(6);
        grid.set_column_spacing(6);

        let add_spin_cell = |col: i32, row: i32, text: &str, spin: &SpinButton| {
            let lbl = Label::new(Some(text));
            lbl.set_xalign(0.0);
            lbl.add_css_class("caption");
            lbl.add_css_class("dim-label");
            let cell = GtkBox::new(Orientation::Vertical, 2);
            cell.set_hexpand(true);
            cell.append(&lbl);
            cell.append(spin);
            grid.attach(&cell, col, row, 1, 1);
        };
        add_spin_cell(0, 0, "Breite / Länge", &imp.width_spin);
        add_spin_cell(1, 0, "Höhe", &imp.height_spin);
        add_spin_cell(0, 1, "Kästchen (px)", &imp.cell_spin);
        add_spin_cell(1, 1, "Linie (px)", &imp.stroke_spin);
        add_spin_cell(0, 2, "Spalten / Punkte", &imp.cols_spin);
        add_spin_cell(1, 2, "Zeilen", &imp.rows_spin);
        customize_inner.append(&grid);

        let title_row = GtkBox::new(Orientation::Horizontal, 6);
        let title_lbl = Label::new(Some("Titel (Box)"));
        title_lbl.add_css_class("caption");
        title_lbl.add_css_class("dim-label");
        imp.title_entry.set_placeholder_text(Some("MERKE"));
        imp.title_entry.set_text("MERKE");
        imp.title_entry.set_hexpand(true);
        title_row.append(&title_lbl);
        title_row.append(&imp.title_entry);
        customize_inner.append(&title_row);

        customize_card.append(&customize_inner);
        customize_revealer.set_child(Some(&customize_card));

        content.append(&customize_toggle);
        content.append(&customize_revealer);

        let builtin_header = Label::new(Some("Vorgefertigte Bausteine"));
        builtin_header.set_xalign(0.0);
        builtin_header.add_css_class("caption-heading");
        builtin_header.add_css_class("dim-label");
        content.append(&builtin_header);

        let builtin_box = GtkBox::new(Orientation::Vertical, 4);
        for tpl in BUILTIN_TEMPLATES {
            let btn = Button::new();
            btn.add_css_class("card");
            btn.set_tooltip_text(Some("Klicken zum Einfügen auf das aktuelle Blatt"));

            let row = GtkBox::new(Orientation::Vertical, 2);
            row.set_margin_top(6);
            row.set_margin_bottom(6);
            row.set_margin_start(8);
            row.set_margin_end(8);

            let t_lbl = Label::new(Some(tpl.title));
            t_lbl.set_xalign(0.0);
            t_lbl.add_css_class("heading");

            let s_lbl = Label::new(Some(tpl.subtitle));
            s_lbl.set_xalign(0.0);
            s_lbl.add_css_class("caption");
            s_lbl.add_css_class("dim-label");

            row.append(&t_lbl);
            row.append(&s_lbl);
            btn.set_child(Some(&row));

            let tpl_id = tpl.id;
            let tpl_title = tpl.title;
            btn.connect_clicked(clone!(
                #[weak(rename_to = panel)]
                self,
                move |_| {
                    panel.insert_builtin_template(tpl_id, tpl_title);
                }
            ));
            builtin_box.append(&btn);
        }
        content.append(&builtin_box);

        content.append(&Separator::new(Orientation::Horizontal));

        let custom_header_row = GtkBox::new(Orientation::Horizontal, 6);
        let custom_header = Label::new(Some("Eigene Vorlagen"));
        custom_header.set_xalign(0.0);
        custom_header.set_hexpand(true);
        custom_header.add_css_class("caption-heading");
        custom_header.add_css_class("dim-label");

        let import_inline_btn = Button::with_label("+ Importieren");
        import_inline_btn.add_css_class("flat");
        import_inline_btn
            .set_tooltip_text(Some("SVG, PNG, JPG oder PDF als eigene Vorlage speichern"));
        import_inline_btn.connect_clicked(clone!(
            #[weak(rename_to = panel)]
            self,
            move |_| {
                panel.open_import_template_dialog();
            }
        ));

        custom_header_row.append(&custom_header);
        custom_header_row.append(&import_inline_btn);
        content.append(&custom_header_row);

        content.append(&imp.custom_box);

        let scroller = ScrolledWindow::new();
        scroller.set_vexpand(true);
        scroller.set_policy(PolicyType::Never, PolicyType::Automatic);
        scroller.set_child(Some(&content));
        self.append(&scroller);

        imp.import_btn.connect_clicked(clone!(
            #[weak(rename_to = panel)]
            self,
            move |_| {
                panel.open_import_template_dialog();
            }
        ));
    }

    fn read_params(&self) -> TemplateParams {
        let imp = self.imp();
        TemplateParams {
            color_hex: rgba_to_hex(&imp.color_btn.rgba()),
            width: imp.width_spin.value().round().max(120.0) as u32,
            height: imp.height_spin.value().round().max(80.0) as u32,
            cell_size: imp.cell_spin.value().round().max(8.0) as u32,
            cols: imp.cols_spin.value().round().max(2.0) as u32,
            rows: imp.rows_spin.value().round().max(2.0) as u32,
            stroke_width: imp.stroke_spin.value(),
            title: imp.title_entry.text().to_string(),
        }
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        self.imp().appwindow.set(Some(appwindow));
        self.refresh_custom_templates();
    }

    pub(crate) fn refresh_custom_templates(&self) {
        let imp = self.imp();
        while let Some(child) = imp.custom_box.first_child() {
            imp.custom_box.remove(&child);
        }

        let dir = templates_dir();
        let mut files: Vec<PathBuf> = match std::fs::read_dir(&dir) {
            Ok(entries) => entries
                .filter_map(|e| e.ok().map(|de| de.path()))
                .filter(|p| {
                    p.is_file()
                        && p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| !n.starts_with('.'))
                        && is_supported_template_ext(p)
                })
                .collect(),
            Err(_) => Vec::new(),
        };
        files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));

        if files.is_empty() {
            let empty_lbl = Label::new(Some(
                "Noch keine eigenen Vorlagen. Klicke oben auf „+ Importieren“ (SVG, PNG, JPG, PDF).",
            ));
            empty_lbl.set_wrap(true);
            empty_lbl.set_xalign(0.0);
            empty_lbl.add_css_class("dim-label");
            empty_lbl.add_css_class("caption");
            empty_lbl.set_margin_top(4);
            imp.custom_box.append(&empty_lbl);
            return;
        }

        for path in files {
            let row = GtkBox::new(Orientation::Horizontal, 4);
            row.add_css_class("card");

            let display_name = path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Vorlage".to_string());

            let insert_btn = Button::new();
            insert_btn.add_css_class("flat");
            insert_btn.set_hexpand(true);
            insert_btn.set_tooltip_text(Some("Vorlage auf aktuelle Seite einfügen"));
            let lbl = Label::new(Some(&display_name));
            lbl.set_xalign(0.0);
            lbl.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
            lbl.set_margin_start(4);
            insert_btn.set_child(Some(&lbl));

            let path_for_insert = path.clone();
            insert_btn.connect_clicked(clone!(
                #[weak(rename_to = panel)]
                self,
                move |_| {
                    panel.insert_custom_template(path_for_insert.clone());
                }
            ));

            let del_btn = Button::from_icon_name("window-close-symbolic");
            del_btn.add_css_class("flat");
            del_btn.set_valign(Align::Center);
            del_btn.set_tooltip_text(Some("Eigene Vorlage entfernen"));
            let path_for_del = path.clone();
            del_btn.connect_clicked(clone!(
                #[weak(rename_to = panel)]
                self,
                move |_| {
                    if let Err(e) = std::fs::remove_file(&path_for_del) {
                        tracing::error!(
                            "Removing custom template '{}' failed: {e:?}",
                            path_for_del.display()
                        );
                    }
                    panel.refresh_custom_templates();
                }
            ));

            row.append(&insert_btn);
            row.append(&del_btn);
            imp.custom_box.append(&row);
        }
    }

    fn insert_builtin_template(&self, id: &str, title: &str) {
        let Some(appwindow) = self.imp().appwindow.upgrade() else {
            return;
        };
        let Some(canvas) = appwindow.active_tab_canvas() else {
            return;
        };
        let params = self.read_params();
        let svg = builtin_svg_for_id(id, &params);
        if svg.is_empty() {
            return;
        }
        let respect_borders = appwindow.respect_borders();
        let title_owned = title.to_string();
        glib::spawn_future_local(clone!(
            #[weak]
            appwindow,
            #[weak]
            canvas,
            async move {
                if let Err(e) = canvas
                    .load_in_vectorimage_bytes(svg.into_bytes(), None, respect_borders)
                    .await
                {
                    appwindow.overlays().dispatch_toast_error(&format!(
                        "Vorlage „{title_owned}“ konnte nicht eingefügt werden: {e}"
                    ));
                }
            }
        ));
    }

    fn insert_custom_template(&self, path: PathBuf) {
        let Some(appwindow) = self.imp().appwindow.upgrade() else {
            return;
        };
        let Some(canvas) = appwindow.active_tab_canvas() else {
            return;
        };
        let respect_borders = appwindow.respect_borders();
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        glib::spawn_future_local(clone!(
            #[weak]
            appwindow,
            #[weak]
            canvas,
            async move {
                let read_path = path.clone();
                let bytes = match blocking::unblock(move || std::fs::read(&read_path)).await {
                    Ok(b) => b,
                    Err(e) => {
                        appwindow.overlays().dispatch_toast_error(&format!(
                            "Vorlage konnte nicht gelesen werden: {e}"
                        ));
                        return;
                    }
                };
                let res = match ext.as_str() {
                    "svg" => {
                        canvas
                            .load_in_vectorimage_bytes(bytes, None, respect_borders)
                            .await
                    }
                    "png" | "jpg" | "jpeg" => {
                        canvas
                            .load_in_bitmapimage_bytes(bytes, None, respect_borders)
                            .await
                    }
                    "pdf" => {
                        canvas
                            .load_in_pdf_bytes(&appwindow, bytes, None, None, None)
                            .await
                    }
                    _ => Err(anyhow::anyhow!("Nicht unterstütztes Vorlagenformat: {ext}")),
                };
                if let Err(e) = res {
                    appwindow.overlays().dispatch_toast_error(&format!(
                        "Vorlage konnte nicht eingefügt werden: {e}"
                    ));
                }
            }
        ));
    }

    fn open_import_template_dialog(&self) {
        let Some(appwindow) = self.imp().appwindow.upgrade() else {
            return;
        };
        let filter = FileFilter::new();
        filter.set_name(Some("Vorlagen (SVG, PNG, JPG, PDF)"));
        filter.add_suffix("svg");
        filter.add_suffix("png");
        filter.add_suffix("jpg");
        filter.add_suffix("jpeg");
        filter.add_suffix("pdf");
        let filters = gio::ListStore::new::<FileFilter>();
        filters.append(&filter);

        let dialog = FileDialog::builder()
            .title("Eigene Vorlage importieren")
            .modal(true)
            .filters(&filters)
            .default_filter(&filter)
            .build();

        let panel_weak = self.downgrade();
        let win_weak = appwindow.downgrade();
        dialog.open(Some(&appwindow), gio::Cancellable::NONE, move |res| {
            let Ok(file) = res else {
                return;
            };
            let Some(src_path) = file.path() else {
                if let Some(w) = win_weak.upgrade() {
                    w.overlays().dispatch_toast_error(
                        "Nur lokale Dateien können als Vorlage importiert werden.",
                    );
                }
                return;
            };
            if !is_supported_template_ext(&src_path) {
                if let Some(w) = win_weak.upgrade() {
                    w.overlays().dispatch_toast_error(
                        "Unterstützte Vorlagenformate: SVG, PNG, JPG, PDF.",
                    );
                }
                return;
            }
            glib::spawn_future_local(async move {
                let copy_res = blocking::unblock(move || -> anyhow::Result<PathBuf> {
                    let dir = templates_dir();
                    std::fs::create_dir_all(&dir)?;
                    let file_name = src_path
                        .file_name()
                        .ok_or_else(|| anyhow::anyhow!("Ungültiger Dateiname"))?;
                    let dest = unique_dest_path(&dir, file_name);
                    std::fs::copy(&src_path, &dest)?;
                    Ok(dest)
                })
                .await;
                match copy_res {
                    Ok(_) => {
                        if let Some(panel) = panel_weak.upgrade() {
                            panel.refresh_custom_templates();
                        }
                        if let Some(w) = win_weak.upgrade() {
                            w.overlays().dispatch_toast_text(
                                "Vorlage gespeichert.",
                                crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
                            );
                        }
                    }
                    Err(e) => {
                        if let Some(w) = win_weak.upgrade() {
                            w.overlays().dispatch_toast_error(&format!(
                                "Import fehlgeschlagen: {e}"
                            ));
                        }
                    }
                }
            });
        });
    }
}

pub(crate) fn open_handwriting_recorder_dialog(
    appwindow: &RnAppWindow,
    existing: Option<(PathBuf, CustomHandwritingFont)>,
    on_saved: Rc<dyn Fn(Option<String>)>,
) {
    let (initial_path, initial_font) = match existing {
        Some((p, f)) => (Some(p), f),
        None => (
            None,
            CustomHandwritingFont {
                name: "Meine Handschrift".to_string(),
                ..Default::default()
            },
        ),
    };

    let win = Window::builder()
        .title("Eigene Handschrift erstellen")
        .transient_for(appwindow)
        .modal(true)
        .default_width(520)
        .default_height(560)
        .build();

    let root = GtkBox::new(Orientation::Vertical, 8);
    root.set_margin_top(12);
    root.set_margin_bottom(12);
    root.set_margin_start(12);
    root.set_margin_end(12);

    // Top row: font name + progress + close
    let top_row = GtkBox::new(Orientation::Horizontal, 8);
    let name_entry = Entry::new();
    name_entry.set_text(if initial_font.name.trim().is_empty() {
        "Meine Handschrift"
    } else {
        &initial_font.name
    });
    name_entry.set_placeholder_text(Some("Name der Handschrift"));
    name_entry.set_hexpand(true);

    let progress_lbl = Label::new(None);
    progress_lbl.add_css_class("caption");
    progress_lbl.add_css_class("dim-label");

    let done_btn = Button::with_label("Fertig");
    done_btn.add_css_class("suggested-action");

    top_row.append(&name_entry);
    top_row.append(&progress_lbl);
    top_row.append(&done_btn);
    root.append(&top_row);

    // Shared recorder state
    let current_path: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(initial_path));
    let font_state = Rc::new(RefCell::new(initial_font));
    let active_idx = Rc::new(Cell::new(0usize));
    let pad_strokes: Rc<RefCell<Vec<Vec<[f64; 3]>>>> = Rc::new(RefCell::new(Vec::new()));
    let active_stroke: Rc<RefCell<Vec<[f64; 3]>>> = Rc::new(RefCell::new(Vec::new()));
    let drawing_active = Rc::new(Cell::new(false));
    let char_buttons: Rc<RefCell<Vec<Button>>> = Rc::new(RefCell::new(Vec::new()));

    let current_char_lbl = Label::new(None);
    current_char_lbl.add_css_class("title-4");
    current_char_lbl.set_xalign(0.0);

    let pad = DrawingArea::new();
    pad.set_content_width(460);
    pad.set_content_height(220);
    pad.set_hexpand(true);
    pad.set_vexpand(true);

    let pad_metrics = |w: f64, h: f64| -> (f64, f64, f64) {
        let scale = (h / 1.35).max(80.0);
        let top_y = h * 0.10;
        let left_x = ((w - scale * 0.90) * 0.5).max(16.0);
        (left_x, top_y, scale)
    };

    // Palette of characters
    let flow = FlowBox::new();
    flow.set_max_children_per_line(13);
    flow.set_min_children_per_line(8);
    flow.set_row_spacing(3);
    flow.set_column_spacing(3);
    flow.set_selection_mode(SelectionMode::None);

    let palette_scroll = ScrolledWindow::new();
    palette_scroll.set_min_content_height(105);
    palette_scroll.set_max_content_height(125);
    palette_scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
    palette_scroll.set_child(Some(&flow));

    let refresh_chrome = Rc::new({
        let font_state = Rc::clone(&font_state);
        let active_idx = Rc::clone(&active_idx);
        let char_buttons = Rc::clone(&char_buttons);
        let progress_lbl = progress_lbl.clone();
        let current_char_lbl = current_char_lbl.clone();
        move || {
            let font = font_state.borrow();
            let recorded = font.glyphs.len();
            progress_lbl.set_text(&format!("{recorded} / {} Zeichen", RECORDER_CHARS.len()));
            let idx = active_idx.get().min(RECORDER_CHARS.len() - 1);
            let ch = RECORDER_CHARS[idx];
            let status = if font.glyphs.contains_key(&ch) {
                "gespeichert"
            } else {
                "noch offen"
            };
            current_char_lbl.set_text(&format!("Zeichen malen:  {ch}   ({status})"));

            for (i, btn) in char_buttons.borrow().iter().enumerate() {
                let c = RECORDER_CHARS[i];
                if font.glyphs.contains_key(&c) {
                    btn.add_css_class("suggested-action");
                } else {
                    btn.remove_css_class("suggested-action");
                }
                if i == idx {
                    btn.add_css_class("accent");
                } else {
                    btn.remove_css_class("accent");
                }
            }
        }
    });

    let load_char_into_pad = Rc::new({
        let font_state = Rc::clone(&font_state);
        let active_idx = Rc::clone(&active_idx);
        let pad_strokes = Rc::clone(&pad_strokes);
        let active_stroke = Rc::clone(&active_stroke);
        let pad = pad.clone();
        let refresh_chrome = Rc::clone(&refresh_chrome);
        move |idx: usize| {
            let clamped = idx.min(RECORDER_CHARS.len() - 1);
            active_idx.set(clamped);
            let ch = RECORDER_CHARS[clamped];
            let existing = font_state
                .borrow()
                .glyphs
                .get(&ch)
                .map(|g| g.strokes.clone())
                .unwrap_or_default();
            *pad_strokes.borrow_mut() = existing;
            active_stroke.borrow_mut().clear();
            refresh_chrome();
            pad.queue_draw();
        }
    });

    let save_pad_for_active_char = Rc::new({
        let current_path = Rc::clone(&current_path);
        let font_state = Rc::clone(&font_state);
        let active_idx = Rc::clone(&active_idx);
        let pad_strokes = Rc::clone(&pad_strokes);
        let name_entry = name_entry.clone();
        let on_saved = Rc::clone(&on_saved);
        move |commit_if_empty: bool| {
            let raw = pad_strokes.borrow().clone();
            let ch = RECORDER_CHARS[active_idx.get().min(RECORDER_CHARS.len() - 1)];
            let mut changed = false;
            {
                let mut font = font_state.borrow_mut();
                let new_name = name_entry.text().trim().to_string();
                if !new_name.is_empty() && new_name != font.name {
                    font.name = new_name;
                    if current_path.borrow().is_some() || !font.glyphs.is_empty() {
                        changed = true;
                    }
                }
                if raw.is_empty() {
                    if commit_if_empty && font.glyphs.remove(&ch).is_some() {
                        changed = true;
                    }
                } else {
                    let mut min_x = f64::INFINITY;
                    let mut max_x = f64::NEG_INFINITY;
                    for st in &raw {
                        for p in st {
                            min_x = min_x.min(p[0]);
                            max_x = max_x.max(p[0]);
                        }
                    }
                    if min_x.is_finite() && max_x.is_finite() {
                        let shift_x = min_x - 0.08;
                        let norm_strokes: Vec<Vec<[f64; 3]>> = raw
                            .into_iter()
                            .map(|st| {
                                st.into_iter()
                                    .map(|p| [p[0] - shift_x, p[1], p[2]])
                                    .collect()
                            })
                            .collect();
                        let span = (max_x - min_x).max(0.06);
                        let advance = (span + 0.18).clamp(0.24, 1.35);
                        font.glyphs.insert(
                            ch,
                            CustomGlyph {
                                advance,
                                strokes: norm_strokes,
                            },
                        );
                        changed = true;
                    }
                }
                if changed {
                    let existing_path = current_path.borrow().clone();
                    match save_custom_font_to_disk(&font, existing_path.as_deref()) {
                        Ok(saved_path) => {
                            *current_path.borrow_mut() = Some(saved_path);
                        }
                        Err(e) => {
                            tracing::error!("Saving custom handwriting font failed: {e:?}");
                        }
                    }
                }
            }
            if changed {
                let name = font_state.borrow().name.clone();
                on_saved(Some(name));
            }
        }
    });

    for (i, &ch) in RECORDER_CHARS.iter().enumerate() {
        let btn = Button::with_label(&ch.to_string());
        btn.add_css_class("flat");
        btn.set_tooltip_text(Some(&format!("Zeichen '{ch}' bearbeiten")));
        let save_fn = Rc::clone(&save_pad_for_active_char);
        let load_fn = Rc::clone(&load_char_into_pad);
        btn.connect_clicked(move |_| {
            save_fn(false);
            load_fn(i);
        });
        flow.insert(&btn, -1);
        char_buttons.borrow_mut().push(btn);
    }

    // Drawing pad render function
    {
        let active_idx = Rc::clone(&active_idx);
        let pad_strokes = Rc::clone(&pad_strokes);
        let active_stroke = Rc::clone(&active_stroke);
        pad.set_draw_func(move |_area, cr, w, h| {
            let wf = f64::from(w.max(1));
            let hf = f64::from(h.max(1));
            let (left_x, top_y, scale) = pad_metrics(wf, hf);

            cr.set_source_rgb(0.99, 0.99, 0.98);
            cr.rectangle(0.0, 0.0, wf, hf);
            let _ = cr.fill();

            // Notebook guide lines
            let guides = [
                (0.05, true, 0.25),  // ascender
                (0.38, true, 0.30),  // x-height
                (0.85, false, 0.55), // baseline
                (1.12, true, 0.25),  // descender
            ];
            for (ny, dashed, alpha) in guides {
                let y = top_y + ny * scale;
                cr.set_source_rgba(0.25, 0.45, 0.78, alpha);
                cr.set_line_width(if dashed { 1.0 } else { 1.6 });
                if dashed {
                    cr.set_dash(&[5.0, 5.0], 0.0);
                } else {
                    cr.set_dash(&[], 0.0);
                }
                cr.move_to(12.0, y);
                cr.line_to(wf - 12.0, y);
                let _ = cr.stroke();
            }
            cr.set_dash(&[], 0.0);

            // Faint reference character ghost in center
            let ch = RECORDER_CHARS[active_idx.get().min(RECORDER_CHARS.len() - 1)];
            cr.set_source_rgba(0.55, 0.58, 0.65, 0.16);
            cr.select_font_face(
                "Sans",
                gtk4::cairo::FontSlant::Normal,
                gtk4::cairo::FontWeight::Normal,
            );
            cr.set_font_size(scale * 0.92);
            cr.move_to(left_x + scale * 0.08, top_y + scale * 0.85);
            let _ = cr.show_text(&ch.to_string());

            // Draw recorded + live strokes
            cr.set_source_rgb(0.10, 0.14, 0.22);
            cr.set_line_cap(gtk4::cairo::LineCap::Round);
            cr.set_line_join(gtk4::cairo::LineJoin::Round);

            let draw_poly = |pts: &[[f64; 3]]| {
                if pts.len() < 2 {
                    return;
                }
                for win in pts.windows(2) {
                    let x0 = left_x + win[0][0] * scale;
                    let y0 = top_y + win[0][1] * scale;
                    let x1 = left_x + win[1][0] * scale;
                    let y1 = top_y + win[1][1] * scale;
                    let p = (win[0][2] + win[1][2]) * 0.5;
                    cr.set_line_width((2.0 + p * 5.0).clamp(1.8, 7.5));
                    cr.move_to(x0, y0);
                    cr.line_to(x1, y1);
                    let _ = cr.stroke();
                }
            };
            for st in pad_strokes.borrow().iter() {
                draw_poly(st);
            }
            draw_poly(&active_stroke.borrow());
        });
    }

    // Pointer & stylus input controller on pad (surface coords -> pad-local coords)
    {
        let ctrl = EventControllerLegacy::new();
        let pad_weak = pad.downgrade();
        let pad_strokes = Rc::clone(&pad_strokes);
        let active_stroke = Rc::clone(&active_stroke);
        let drawing_active = Rc::clone(&drawing_active);
        let to_pad_local = |pad: &DrawingArea, sx: f64, sy: f64| -> Option<(f64, f64)> {
            let native = pad.native()?;
            let (ox, oy) = native.surface_transform();
            let pt = native.compute_point(
                pad,
                &gtk4::graphene::Point::new((sx - ox) as f32, (sy - oy) as f32),
            )?;
            Some((f64::from(pt.x()), f64::from(pt.y())))
        };
        ctrl.connect_event(move |_ctrl, event| {
            let Some(pad) = pad_weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let (wf, hf) = (f64::from(pad.width().max(1)), f64::from(pad.height().max(1)));
            let (left_x, top_y, scale) = pad_metrics(wf, hf);
            let is_stylus = event.device_tool().is_some();
            let pressure = if is_stylus {
                event.axis(gdk::AxisUse::Pressure).unwrap_or(0.55)
            } else {
                0.55
            }
            .clamp(0.18, 0.95);

            let finalize_active_stroke = || {
                if drawing_active.replace(false) {
                    let mut finished = std::mem::take(&mut *active_stroke.borrow_mut());
                    if finished.len() == 1 {
                        let p = finished[0];
                        finished.push([p[0] + 0.015, p[1] + 0.015, p[2]]);
                    }
                    if finished.len() >= 2 {
                        pad_strokes.borrow_mut().push(finished);
                    }
                    pad.queue_draw();
                    true
                } else {
                    false
                }
            };

            match event.event_type() {
                gdk::EventType::ButtonPress => {
                    let is_primary = event
                        .downcast_ref::<gdk::ButtonEvent>()
                        .is_some_and(|b| b.button() == gdk::BUTTON_PRIMARY);
                    if is_primary
                        && let Some((x, y)) = event
                            .position()
                            .and_then(|(sx, sy)| to_pad_local(&pad, sx, sy))
                    {
                        drawing_active.set(true);
                        let mut cur = active_stroke.borrow_mut();
                        cur.clear();
                        cur.push([(x - left_x) / scale, (y - top_y) / scale, pressure]);
                        pad.queue_draw();
                        return glib::Propagation::Stop;
                    }
                }
                gdk::EventType::TouchBegin => {
                    if let Some((x, y)) = event
                        .position()
                        .and_then(|(sx, sy)| to_pad_local(&pad, sx, sy))
                    {
                        drawing_active.set(true);
                        let mut cur = active_stroke.borrow_mut();
                        cur.clear();
                        cur.push([(x - left_x) / scale, (y - top_y) / scale, pressure]);
                        pad.queue_draw();
                        return glib::Propagation::Stop;
                    }
                }
                gdk::EventType::MotionNotify | gdk::EventType::TouchUpdate => {
                    if drawing_active.get() {
                        if event.event_type() == gdk::EventType::MotionNotify
                            && !is_stylus
                            && !event
                                .modifier_state()
                                .contains(gdk::ModifierType::BUTTON1_MASK)
                        {
                            finalize_active_stroke();
                            return glib::Propagation::Proceed;
                        }
                        if let Some((x, y)) = event
                            .position()
                            .and_then(|(sx, sy)| to_pad_local(&pad, sx, sy))
                        {
                            let nx = (x - left_x) / scale;
                            let ny = (y - top_y) / scale;
                            let mut cur = active_stroke.borrow_mut();
                            let push_it = cur.last().is_none_or(|last| {
                                (last[0] - nx).hypot(last[1] - ny) * scale >= 1.5
                            });
                            if push_it {
                                cur.push([nx, ny, pressure]);
                                pad.queue_draw();
                            }
                            return glib::Propagation::Stop;
                        }
                    }
                }
                gdk::EventType::ButtonRelease => {
                    let is_primary = event
                        .downcast_ref::<gdk::ButtonEvent>()
                        .is_some_and(|b| b.button() == gdk::BUTTON_PRIMARY);
                    if is_primary && finalize_active_stroke() {
                        return glib::Propagation::Stop;
                    }
                }
                gdk::EventType::TouchEnd
                | gdk::EventType::TouchCancel
                | gdk::EventType::LeaveNotify
                | gdk::EventType::GrabBroken => {
                    if finalize_active_stroke()
                        && matches!(
                            event.event_type(),
                            gdk::EventType::TouchEnd | gdk::EventType::TouchCancel
                        )
                    {
                        return glib::Propagation::Stop;
                    }
                }
                _ => {}
            }
            glib::Propagation::Proceed
        });
        pad.add_controller(ctrl);
    }

    let pad_frame = Frame::new(None);
    pad_frame.set_child(Some(&pad));

    // Bottom controls
    let bottom_row = GtkBox::new(Orientation::Horizontal, 6);
    let prev_btn = Button::with_label("← Zurück");
    let clear_btn = Button::with_label("Leeren");
    let undo_btn = Button::with_label("Rückgängig");
    let next_btn = Button::with_label("Speichern & Weiter →");
    next_btn.add_css_class("suggested-action");
    next_btn.set_hexpand(true);

    {
        let save_fn = Rc::clone(&save_pad_for_active_char);
        let load_fn = Rc::clone(&load_char_into_pad);
        let active_idx = Rc::clone(&active_idx);
        prev_btn.connect_clicked(move |_| {
            save_fn(false);
            let prev = active_idx.get().saturating_sub(1);
            load_fn(prev);
        });
    }
    {
        let pad_strokes = Rc::clone(&pad_strokes);
        let active_stroke = Rc::clone(&active_stroke);
        let pad = pad.clone();
        let save_fn = Rc::clone(&save_pad_for_active_char);
        let refresh_chrome = Rc::clone(&refresh_chrome);
        clear_btn.connect_clicked(move |_| {
            pad_strokes.borrow_mut().clear();
            active_stroke.borrow_mut().clear();
            save_fn(true);
            refresh_chrome();
            pad.queue_draw();
        });
    }
    {
        let pad_strokes = Rc::clone(&pad_strokes);
        let pad = pad.clone();
        let save_fn = Rc::clone(&save_pad_for_active_char);
        let refresh_chrome = Rc::clone(&refresh_chrome);
        undo_btn.connect_clicked(move |_| {
            pad_strokes.borrow_mut().pop();
            if pad_strokes.borrow().is_empty() {
                save_fn(true);
                refresh_chrome();
            }
            pad.queue_draw();
        });
    }
    {
        let save_fn = Rc::clone(&save_pad_for_active_char);
        let load_fn = Rc::clone(&load_char_into_pad);
        let active_idx = Rc::clone(&active_idx);
        next_btn.connect_clicked(move |_| {
            save_fn(true);
            let next = (active_idx.get() + 1) % RECORDER_CHARS.len();
            load_fn(next);
        });
    }
    {
        let save_fn = Rc::clone(&save_pad_for_active_char);
        let win_weak = win.downgrade();
        done_btn.connect_clicked(move |_| {
            save_fn(false);
            if let Some(w) = win_weak.upgrade() {
                w.close();
            }
        });
    }
    {
        let save_fn = Rc::clone(&save_pad_for_active_char);
        win.connect_close_request(move |_| {
            save_fn(false);
            glib::Propagation::Proceed
        });
    }

    bottom_row.append(&prev_btn);
    bottom_row.append(&clear_btn);
    bottom_row.append(&undo_btn);
    bottom_row.append(&next_btn);

    root.append(&palette_scroll);
    root.append(&current_char_lbl);
    root.append(&pad_frame);
    root.append(&bottom_row);
    win.set_child(Some(&root));

    load_char_into_pad(0);
    win.present();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_svg_applies_custom_dimensions_color_grid_and_title() {
        let params = TemplateParams {
            color_hex: "#3584e4".to_string(),
            width: 640,
            height: 400,
            cell_size: 40,
            cols: 5,
            rows: 6,
            stroke_width: 3.0,
            title: "Formel & Satz".to_string(),
        };

        let coord = builtin_svg_for_id("coord", &params);
        assert!(coord.contains(r##"width="640" height="400""##));
        assert!(coord.contains("#3584e4"));

        let grid = builtin_svg_for_id("grid", &params);
        assert!(grid.contains(r##"x1="40""##));
        assert!(grid.contains("#3584e4"));

        let table = builtin_svg_for_id("table", &params);
        assert!(table.contains(r##"width="640" height="400""##));

        let card = builtin_svg_for_id("card", &params);
        assert!(card.contains("Formel &amp; Satz"));
        assert!(card.contains("#3584e4"));

        let venn = builtin_svg_for_id("venn", &params);
        assert_eq!(venn.matches("<circle").count(), 3);

        let timeline = builtin_svg_for_id("timeline", &params);
        assert_eq!(timeline.matches("<circle").count(), 5);
    }
}
