// Imports
use super::StrokeContent;
use crate::document::Layout;
use crate::engine_view_mut;
use crate::pens::PenStyle;
use crate::store::StrokeKey;
use crate::store::chrono_comp::StrokeLayer;
use crate::strokes::{BitmapImage, Stroke, VectorImage};
use crate::strokes::{Resize, resize::ImageSizeOption, resize::calculate_resize_ratio};
use crate::{Engine, WidgetFlags};
use futures::channel::oneshot;
use p2d::math::Vector2;
use rnote_compose::ext::Vector2Ext;
use rnote_compose::shapes::Shapeable;
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::time::Instant;
use tracing::error;

/// Word-level bounding box extracted from an imported PDF page, normalized to `[0.0, 1.0]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtractedWord {
    pub text: String,
    /// Normalized `[x0, y0, x1, y1]` inside the page bounds.
    pub norm_bounds: [f32; 4],
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ExtractedPdfPage {
    pub(crate) text: String,
    pub(crate) words: Vec<ExtractedWord>,
}

fn run_pdftotext_cmd(pdf_bytes: &[u8], args: &[&str], password: Option<&str>) -> Option<Vec<u8>> {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};

    let mut cmd = Command::new("pdftotext");
    cmd.args(args);
    if let Some(pw) = password.filter(|p| !p.is_empty()) {
        cmd.arg("-upw").arg(pw);
    }
    cmd.args(["-", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let mut child = cmd.spawn().ok()?;
    let mut stdin = child.stdin.take();
    let mut stdout = child.stdout.take();

    let mut out_bytes = Vec::new();
    std::thread::scope(|s| {
        let writer = s.spawn(move || {
            if let Some(mut pipe) = stdin.take() {
                let _ = pipe.write_all(pdf_bytes);
            }
        });
        if let Some(mut out) = stdout.take() {
            let _ = out.read_to_end(&mut out_bytes);
        }
        let _ = writer.join();
    });

    match child.wait() {
        Ok(status) if status.success() => Some(out_bytes),
        _ => None,
    }
}

fn xml_attr_f32(tag: &str, attr: &str) -> Option<f32> {
    let needle = format!("{attr}=\"");
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    rest[..end].parse::<f32>().ok()
}

fn unescape_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut chars = input.as_bytes();
    while let Some(amp) = chars.iter().position(|&b| b == b'&') {
        out.push_str(&String::from_utf8_lossy(&chars[..amp]));
        let after = &chars[amp + 1..];
        if let Some(semi) = after.iter().position(|&b| b == b';') {
            let entity = String::from_utf8_lossy(&after[..semi]);
            match entity.as_ref() {
                "amp" => out.push('&'),
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                s if s.starts_with("#x") || s.starts_with("#X") => {
                    if let Ok(code) = u32::from_str_radix(&s[2..], 16)
                        && let Some(ch) = char::from_u32(code)
                    {
                        out.push(ch);
                    }
                }
                s if s.starts_with('#') => {
                    if let Ok(code) = s[1..].parse::<u32>()
                        && let Some(ch) = char::from_u32(code)
                    {
                        out.push(ch);
                    }
                }
                _ => {
                    out.push('&');
                    out.push_str(&entity);
                    out.push(';');
                }
            }
            chars = &after[semi + 1..];
        } else {
            out.push('&');
            chars = after;
        }
    }
    out.push_str(&String::from_utf8_lossy(chars));
    out
}

fn parse_pdftotext_bbox_html(html: &str) -> Vec<ExtractedPdfPage> {
    let mut pages = Vec::new();
    let mut rest = html;

    while let Some(page_start) = rest.find("<page ") {
        let after_start = &rest[page_start..];
        let Some(tag_end) = after_start.find('>') else {
            break;
        };
        let page_tag = &after_start[..tag_end];
        let page_w = xml_attr_f32(page_tag, "width")
            .filter(|v| v.is_finite())
            .unwrap_or(1.0)
            .max(1.0);
        let page_h = xml_attr_f32(page_tag, "height")
            .filter(|v| v.is_finite())
            .unwrap_or(1.0)
            .max(1.0);

        let body_start = tag_end + 1;
        let page_close = after_start[body_start..]
            .find("</page>")
            .map(|rel| body_start + rel)
            .unwrap_or(after_start.len());
        let mut page_body = &after_start[body_start..page_close];

        let mut words = Vec::new();
        let mut joined = String::new();
        while let Some(word_start) = page_body.find("<word ") {
            let after_word = &page_body[word_start..];
            let Some(wtag_end) = after_word.find('>') else {
                break;
            };
            let wtag = &after_word[..wtag_end];
            let wbody_start = wtag_end + 1;
            let Some(wclose_rel) = after_word[wbody_start..].find("</word>") else {
                break;
            };
            let raw_word = &after_word[wbody_start..wbody_start + wclose_rel];
            let word_text = unescape_xml_entities(raw_word).trim().to_string();

            if !word_text.is_empty() {
                let x0 = (xml_attr_f32(wtag, "xMin")
                    .filter(|v| v.is_finite())
                    .unwrap_or(0.0)
                    / page_w)
                    .clamp(0.0, 1.0);
                let y0 = (xml_attr_f32(wtag, "yMin")
                    .filter(|v| v.is_finite())
                    .unwrap_or(0.0)
                    / page_h)
                    .clamp(0.0, 1.0);
                let x1 = (xml_attr_f32(wtag, "xMax")
                    .filter(|v| v.is_finite())
                    .unwrap_or(0.0)
                    / page_w)
                    .clamp(x0, 1.0);
                let y1 = (xml_attr_f32(wtag, "yMax")
                    .filter(|v| v.is_finite())
                    .unwrap_or(0.0)
                    / page_h)
                    .clamp(y0, 1.0);
                if !joined.is_empty() {
                    joined.push(' ');
                }
                joined.push_str(&word_text);
                words.push(ExtractedWord {
                    text: word_text,
                    norm_bounds: [x0, y0, x1, y1],
                });
            }
            page_body = &after_word[wbody_start + wclose_rel + "</word>".len()..];
        }

        pages.push(ExtractedPdfPage {
            text: joined,
            words,
        });
        rest = &after_start[page_close..];
    }

    pages
}

/// Extracts per-page plain text and word bounding boxes from PDF bytes using `pdftotext -bbox`
/// (with plain `pdftotext - -` fallback). Never fails the import if `pdftotext` is absent.
pub(crate) fn extract_pdf_pages_bbox(
    pdf_bytes: &[u8],
    password: Option<&str>,
) -> Vec<ExtractedPdfPage> {
    if let Some(bbox_bytes) = run_pdftotext_cmd(pdf_bytes, &["-bbox"], password) {
        let bbox_str = String::from_utf8_lossy(&bbox_bytes);
        let parsed = parse_pdftotext_bbox_html(&bbox_str);
        if !parsed.is_empty() {
            return parsed;
        }
    }

    if let Some(plain_bytes) = run_pdftotext_cmd(pdf_bytes, &[], password) {
        return String::from_utf8_lossy(&plain_bytes)
            .split('\x0c')
            .map(|page| ExtractedPdfPage {
                text: page.trim().to_string(),
                words: Vec::new(),
            })
            .collect();
    }

    Vec::new()
}

#[derive(
    Debug, Clone, Copy, Serialize, Deserialize, num_derive::FromPrimitive, num_derive::ToPrimitive,
)]
#[serde(rename = "pdf_import_pages_type")]
pub enum PdfImportPagesType {
    #[serde(rename = "bitmap")]
    Bitmap = 0,
    #[serde(rename = "vector")]
    Vector,
}

impl Default for PdfImportPagesType {
    fn default() -> Self {
        Self::Vector
    }
}

impl TryFrom<u32> for PdfImportPagesType {
    type Error = anyhow::Error;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        num_traits::FromPrimitive::from_u32(value).ok_or_else(|| {
            anyhow::anyhow!(
                "PdfImportPagesType try_from::<u32>() for value {} failed",
                value
            )
        })
    }
}

#[derive(
    Debug, Clone, Copy, Serialize, Deserialize, num_derive::FromPrimitive, num_derive::ToPrimitive,
)]
#[serde(rename = "pdf_import_page_spacing")]
pub enum PdfImportPageSpacing {
    #[serde(rename = "continuous")]
    Continuous = 0,
    #[serde(rename = "one_per_document_page")]
    OnePerDocumentPage,
}

impl Default for PdfImportPageSpacing {
    fn default() -> Self {
        Self::Continuous
    }
}

impl TryFrom<u32> for PdfImportPageSpacing {
    type Error = anyhow::Error;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        num_traits::FromPrimitive::from_u32(value).ok_or_else(|| {
            anyhow::anyhow!(
                "PdfImportPageSpacing try_from::<u32>() for value {} failed",
                value
            )
        })
    }
}

/// Pdf import preferences.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default, rename = "pdf_import_prefs")]
pub struct PdfImportPrefs {
    /// Pdf page width in percentage to the format width.
    #[serde(rename = "page_width_perc")]
    pub page_width_perc: f64,
    /// Pdf page spacing.
    #[serde(rename = "page_spacing")]
    pub page_spacing: PdfImportPageSpacing,
    /// Pdf pages import type.
    #[serde(rename = "pages_type")]
    pub pages_type: PdfImportPagesType,
    /// The scalefactor when importing as bitmap image
    #[serde(rename = "bitmap_scalefactor")]
    pub bitmap_scalefactor: f64,
    /// Whether the document layout should be adjusted to the Pdf
    #[serde(rename = "adjust_document")]
    pub adjust_document: bool,
}

impl Default for PdfImportPrefs {
    fn default() -> Self {
        Self {
            pages_type: PdfImportPagesType::default(),
            page_width_perc: 50.0,
            page_spacing: PdfImportPageSpacing::default(),
            bitmap_scalefactor: 1.8,
            adjust_document: false,
        }
    }
}

/// Xournal++ `.xopp` file import preferences.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename = "xopp_import_prefs")]
pub struct XoppImportPrefs {
    /// Import DPI.
    #[serde(rename = "pages_type")]
    pub dpi: f64,
}

impl Default for XoppImportPrefs {
    fn default() -> Self {
        Self { dpi: 96.0 }
    }
}

/// Import preferences.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default, rename = "import_prefs")]
pub struct ImportPrefs {
    /// Pdf import preferences
    #[serde(rename = "pdf_import_prefs")]
    pub pdf_import_prefs: PdfImportPrefs,
    /// Xournal++ `.xopp` file import preferences
    #[serde(rename = "xopp_import_prefs")]
    pub xopp_import_prefs: XoppImportPrefs,
}

impl Engine {
    /// Generate a vectorimage from the bytes.
    ///
    /// The bytes are expected to be from a valid UTF-8 encoded Svg string.
    pub fn generate_vectorimage_from_bytes(
        &self,
        pos: Vector2,
        bytes: Vec<u8>,
        respect_borders: bool,
    ) -> oneshot::Receiver<anyhow::Result<VectorImage>> {
        let (oneshot_sender, oneshot_receiver) = oneshot::channel::<anyhow::Result<VectorImage>>();

        let resize_struct = Resize {
            width: self.document.config.format.width(),
            height: self.document.config.format.height(),
            layout_fixed_width: self.document.config.layout.is_fixed_width(),
            max_viewpoint: Some(self.camera.viewport().maxs),
            restrain_to_viewport: true,
            respect_borders,
        };
        rayon::spawn(move || {
            let result = || -> anyhow::Result<VectorImage> {
                let svg_str = String::from_utf8(bytes)?;

                VectorImage::from_svg_str(
                    &svg_str,
                    pos,
                    ImageSizeOption::ResizeImage(resize_struct),
                )
            };

            if oneshot_sender.send(result()).is_err() {
                error!(
                    "Sending result to receiver while generating VectorImage from bytes failed. Receiver already dropped."
                );
            }
        });

        oneshot_receiver
    }

    /// Generate a bitmapimage for the bytes.
    ///
    /// The bytes are expected to be from a valid bitmap image (Png/Jpeg).
    pub fn generate_bitmapimage_from_bytes(
        &self,
        pos: Vector2,
        bytes: Vec<u8>,
        respect_borders: bool,
    ) -> oneshot::Receiver<anyhow::Result<BitmapImage>> {
        let (oneshot_sender, oneshot_receiver) = oneshot::channel::<anyhow::Result<BitmapImage>>();

        let resize_struct = Resize {
            width: self.document.config.format.width(),
            height: self.document.config.format.height(),
            layout_fixed_width: self.document.config.layout.is_fixed_width(),
            max_viewpoint: Some(self.camera.viewport().maxs),
            restrain_to_viewport: true,
            respect_borders,
        };
        rayon::spawn(move || {
            let result = || -> anyhow::Result<BitmapImage> {
                BitmapImage::from_image_bytes(
                    &bytes,
                    pos,
                    ImageSizeOption::ResizeImage(resize_struct),
                )
            };

            if oneshot_sender.send(result()).is_err() {
                error!(
                    "Sending result to receiver while generating BitmapImage from bytes failed. Receiver already dropped."
                );
            }
        });

        oneshot_receiver
    }

    /// Generate image strokes for each page for the bytes.
    ///
    /// The bytes are expected to be from a valid Pdf.
    ///
    /// Note: `insert_pos` does not have an effect when the `adjust_document` import pref is set true.
    #[allow(clippy::type_complexity)]
    pub fn generate_pdf_pages_from_bytes(
        &self,
        bytes: Vec<u8>,
        insert_pos: Vector2,
        page_range: Option<Range<usize>>,
        password: Option<String>,
    ) -> oneshot::Receiver<anyhow::Result<Vec<(Stroke, Option<StrokeLayer>)>>> {
        let (oneshot_sender, oneshot_receiver) =
            oneshot::channel::<anyhow::Result<Vec<(Stroke, Option<StrokeLayer>)>>>();
        let pdf_import_prefs = self.config.read().import_prefs.pdf_import_prefs;
        let format = self.document.config.format;
        let insert_pos = if self
            .config
            .read()
            .import_prefs
            .pdf_import_prefs
            .adjust_document
        {
            Vector2::ZERO
        } else {
            insert_pos
        };

        rayon::spawn(move || {
            let result = || -> anyhow::Result<Vec<(Stroke, Option<StrokeLayer>)>> {
                match pdf_import_prefs.pages_type {
                    PdfImportPagesType::Bitmap => {
                        let bitmapimages = BitmapImage::from_pdf_bytes(
                            &bytes,
                            pdf_import_prefs,
                            insert_pos,
                            page_range,
                            &format,
                            password,
                        )?
                        .into_iter()
                        .map(|s| (Stroke::BitmapImage(s), Some(StrokeLayer::Document)))
                        .collect::<Vec<(Stroke, Option<StrokeLayer>)>>();
                        Ok(bitmapimages)
                    }
                    PdfImportPagesType::Vector => {
                        let vectorimages = VectorImage::from_pdf_bytes(
                            &bytes,
                            pdf_import_prefs,
                            insert_pos,
                            page_range,
                            &format,
                            password,
                        )?
                        .into_iter()
                        .map(|s| (Stroke::VectorImage(s), Some(StrokeLayer::Document)))
                        .collect::<Vec<(Stroke, Option<StrokeLayer>)>>();
                        Ok(vectorimages)
                    }
                }
            };

            if oneshot_sender.send(result()).is_err() {
                error!(
                    "Sending result to receiver while importing Pdf bytes failed. Receiver already dropped"
                );
            }
        });

        oneshot_receiver
    }

    /// Import the generated strokes into the store.
    pub fn import_generated_content(
        &mut self,
        strokes: Vec<(Stroke, Option<StrokeLayer>)>,
        adjust_document: bool,
    ) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        if strokes.is_empty() {
            return widget_flags;
        }
        let select = !adjust_document;

        // we need to always deselect all strokes. Even tough changing the pen style deselects too, it does only when
        // the pen is actually different.
        let all_strokes = self.store.stroke_keys_as_rendered();
        self.store.set_selected_keys(&all_strokes, false);

        if select {
            widget_flags |= self.change_pen_style(PenStyle::Selector);
        }

        if adjust_document {
            let max_size = strokes
                .iter()
                .map(|(stroke, _)| stroke.bounds().extents())
                .fold(Vector2::ZERO, |acc, x| acc.maxs(&x));
            self.document.config.format.set_width(max_size[0]);
            self.document.config.format.set_height(max_size[1]);
            widget_flags |= self.set_doc_layout(Layout::FixedSize) | self.doc_resize_autoexpand()
        }

        let inserted = strokes
            .into_iter()
            .map(|(stroke, layer)| self.store.insert_stroke(stroke, layer))
            .collect::<Vec<StrokeKey>>();

        // resize after the strokes are inserted, but before they are set selected
        widget_flags |= self.doc_resize_to_fit_content();
        if select {
            self.store.set_selected_keys(&inserted, true);
        }
        widget_flags |= self.current_pen_update_state();
        widget_flags |= self.store.record(Instant::now());
        widget_flags.resize = true;
        widget_flags.store_modified = true;
        widget_flags.refresh_ui = true;

        widget_flags
    }

    /// Insert text.
    pub fn insert_text(&mut self, text: String, pos: Option<Vector2>) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();

        // we need to always deselect all strokes. Even tough changing the pen style deselects too, but only when the pen is actually changed.
        let all_strokes = self.store.stroke_keys_as_rendered();
        self.store.set_selected_keys(&all_strokes, false);

        widget_flags |= self.change_pen_style(PenStyle::Typewriter);

        widget_flags |= self
            .penholder
            .insert_text(text, pos, &mut engine_view_mut!(self));

        widget_flags |= self.store.record(Instant::now());
        widget_flags.redraw = true;
        widget_flags
    }

    /// Insert the stroke content.
    ///
    /// The data usually comes from the clipboard, drag-and-drop, ..
    pub fn insert_stroke_content(
        &mut self,
        content: StrokeContent,
        pos: Vector2,
        resize: ImageSizeOption,
    ) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();

        if content.strokes.is_empty() {
            return widget_flags;
        }

        // we need to always deselect all strokes
        // even though changing the pen style deselects too, but only when the pen is actually different.
        let all_strokes = self.store.stroke_keys_as_rendered();
        self.store.set_selected_keys(&all_strokes, false);
        widget_flags |= self.change_pen_style(PenStyle::Selector);

        // calculate ratio
        let ratio = match resize {
            ImageSizeOption::ResizeImage(resize) => {
                if let Some(size) = content.size() {
                    calculate_resize_ratio(resize, size, pos)
                } else {
                    1.0f64
                }
            }
            _ => 1.0f64,
        };
        let inserted_keys = self.store.insert_stroke_content(content, ratio, pos);

        // re generate view
        self.store.update_geometry_for_strokes(&inserted_keys);
        self.store.regenerate_rendering_in_viewport_threaded(
            self.tasks_tx.clone(),
            false,
            self.camera.viewport(),
            self.camera.image_scale(),
        );

        widget_flags |= self.doc_resize_autoexpand();
        widget_flags |= self
            .penholder
            .current_pen_update_state(&mut engine_view_mut!(self));

        widget_flags |= self.store.record(Instant::now());
        widget_flags.store_modified = true;
        widget_flags.redraw = true;

        widget_flags
    }
}
