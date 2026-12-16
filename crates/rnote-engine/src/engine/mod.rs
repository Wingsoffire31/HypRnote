// Modules
pub mod animation;
pub mod config;
pub mod export;
pub mod import;
pub mod rendering;
pub mod snapshot;
pub mod strokecontent;
pub mod visual_debug;

// Re-exports
pub use animation::Animation;
pub use config::EngineConfig;
pub use config::EngineConfigShared;
pub use export::ExportPrefs;
pub use import::ImportPrefs;
pub use snapshot::EngineSnapshot;
pub use strokecontent::{LayeredStroke, StrokeContent};

// Imports
use crate::Image;
use crate::document::Layout;
use crate::pens::PenMode;
use crate::pens::{Pen, PenStyle};
use crate::store::StrokeKey;
use crate::store::render_comp::{self, RenderCompState};
use crate::strokes::content::GeneratedContentImages;
use crate::strokes::textstroke::{TextAttribute, TextStyle};
use crate::strokes::{CropEdges, Stroke};
use crate::{Camera, Document, PenHolder, StrokeStore};
use crate::{SelectionCollision, WidgetFlags};
use futures::StreamExt;
use futures::channel::mpsc::UnboundedReceiver;
use futures::channel::{mpsc, oneshot};
use p2d::bounding_volume::{Aabb, BoundingVolume};
use p2d::math::Vector2;
use rnote_compose::eventresult::EventPropagation;
use rnote_compose::ext::AabbExt;
use rnote_compose::penevent::{PenEvent, ShortcutKey};
use rnote_compose::{Color, SplitOrder};
use serde::{Deserialize, Serialize};
use snapshot::Snapshotable;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Instant;
use tracing::error;

/// An immutable view into the engine, excluding the penholder.
#[derive(Debug)]
pub struct EngineView<'a> {
    pub tasks_tx: EngineTaskSender,
    pub config: &'a EngineConfig,
    pub document: &'a Document,
    pub store: &'a StrokeStore,
    pub camera: &'a Camera,
    #[cfg(feature = "ui")]
    pub audioplayer: &'a Option<crate::AudioPlayer>,
    pub animation: &'a Animation,
}

/// Constructs an `EngineView` from an identifier containing an `Engine` instance.
#[macro_export]
macro_rules! engine_view {
    ($engine:ident) => {
        $crate::engine::EngineView {
            tasks_tx: $engine.tasks_tx.clone(),
            config: &$engine.config.read(),
            document: &$engine.document,
            store: &$engine.store,
            camera: &$engine.camera,
            #[cfg(feature = "ui")]
            audioplayer: &$engine.audioplayer,
            animation: &$engine.animation,
        }
    };
}

/// A mutable view into the engine, excluding the penholder.
#[derive(Debug)]
pub struct EngineViewMut<'a> {
    pub tasks_tx: EngineTaskSender,
    pub config: &'a mut EngineConfig,
    pub document: &'a mut Document,
    pub store: &'a mut StrokeStore,
    pub camera: &'a mut Camera,
    #[cfg(feature = "ui")]
    pub audioplayer: &'a mut Option<crate::AudioPlayer>,
    pub animation: &'a mut Animation,
}

/// Constructs an `EngineViewMut` from an identifier containing an `Engine` instance.
#[macro_export]
macro_rules! engine_view_mut {
    ($engine:ident) => {
        $crate::engine::EngineViewMut {
            tasks_tx: $engine.tasks_tx.clone(),
            config: &mut $engine.config.write(),
            document: &mut $engine.document,
            store: &mut $engine.store,
            camera: &mut $engine.camera,
            #[cfg(feature = "ui")]
            audioplayer: &mut $engine.audioplayer,
            animation: &mut $engine.animation,
        }
    };
}

impl EngineViewMut<'_> {
    // Converts itself to the immutable view.
    pub(crate) fn as_im<'m>(&'m self) -> EngineView<'m> {
        EngineView::<'m> {
            tasks_tx: self.tasks_tx.clone(),
            config: self.config,
            document: self.document,
            store: self.store,
            camera: self.camera,
            #[cfg(feature = "ui")]
            audioplayer: self.audioplayer,
            animation: self.animation,
        }
    }
}

#[derive(Debug, Clone)]
/// An engine task, usually coming from a spawned thread and to be processed with [Engine::handle_engine_task].
pub enum EngineTask {
    /// Replace the images for rendering of the given stroke.
    ///
    /// The state of the render component should be set **before** spawning a thread, generating images and sending this task,
    /// to avoid spawning large amounts of already outdated rendering tasks when checking the render component's state on resize/zooming, etc. .
    UpdateStrokeWithImages {
        /// The stroke key.
        key: StrokeKey,
        /// The generated images.
        images: GeneratedContentImages,
        /// The image scale-factor the render task was using while generating the images.
        image_scale: f64,
        /// Render generation to discard stale task completions.
        generation: u64,
    },
    /// Indicates that generating images for a stroke failed, resetting its render state.
    RenderStrokeFailed {
        /// The stroke key.
        key: StrokeKey,
        /// Render generation when the failed task was spawned.
        generation: u64,
    },
    /// Appends the images to the rendering of the given stroke.
    ///
    /// The state of the render component should be set **before** spawning a thread, generating images and sending this task,
    /// to avoid spawning large amounts of already outdated rendering tasks when checking the render component's state on resize/zooming, etc. .
    AppendImagesToStroke {
        /// The stroke key
        key: StrokeKey,
        /// The generated images
        images: GeneratedContentImages,
    },
    /// Requests that the typewriter cursor should be blinked/toggled
    BlinkTypewriterCursor,
    /// Change the permanent zoom to the given value
    Zoom(f64),
    /// Indicates that the application is quitting. Sent to quit the handler which receives the tasks.
    Quit,
}

#[derive(Debug, Clone)]
pub struct EngineTaskSender(mpsc::UnboundedSender<EngineTask>);

impl EngineTaskSender {
    pub fn send(&self, task: EngineTask) {
        if let Err(e) = self.0.unbounded_send(task) {
            let err = format!("{e:?}");
            error!(
                "Failed to send engine task {:?}, Err: {err}",
                e.into_inner()
            );
        }
    }
}

#[derive(Debug)]
pub struct EngineTaskReceiver(mpsc::UnboundedReceiver<EngineTask>);

impl EngineTaskReceiver {
    pub fn recv(&mut self) -> futures::stream::Next<'_, UnboundedReceiver<EngineTask>> {
        self.0.next()
    }

    pub fn try_recv(&mut self) -> Option<EngineTask> {
        self.0.try_recv().ok()
    }
}

/// The engine.
#[derive(Debug, Serialize, Deserialize)]
#[serde(default, rename = "engine")]
pub struct Engine {
    #[serde(rename = "config")]
    pub(crate) config: EngineConfigShared,
    #[serde(rename = "document")]
    pub document: Document,
    #[serde(rename = "store")]
    pub store: StrokeStore,
    #[serde(rename = "camera")]
    pub camera: Camera,
    #[serde(rename = "penholder")]
    pub penholder: PenHolder,

    #[cfg(feature = "ui")]
    #[serde(skip)]
    audioplayer: Option<crate::AudioPlayer>,
    #[serde(skip)]
    pub animation: Animation,
    // the task sender. Must not be modified, only cloned.
    #[serde(skip)]
    tasks_tx: EngineTaskSender,
    #[serde(skip)]
    tasks_rx: Option<EngineTaskReceiver>,
    // Background rendering
    #[serde(skip)]
    background_tile_image: Option<Image>,
    #[cfg(feature = "ui")]
    #[serde(skip)]
    background_tile_texture: Option<gtk4::gdk::MemoryTexture>,
    #[cfg(feature = "ui")]
    #[serde(skip)]
    background_rendernodes: Vec<gtk4::gsk::RenderNode>,
    // Origin indicator rendering
    #[serde(skip)]
    origin_indicator_image: Option<Image>,
    #[cfg(feature = "ui")]
    #[serde(skip)]
    origin_indicator_texture: Option<gtk4::gdk::MemoryTexture>,
    #[cfg(feature = "ui")]
    #[serde(skip)]
    origin_indicator_rendernode: Option<gtk4::gsk::RenderNode>,
    // Transient search highlights (not serialized)
    #[serde(skip)]
    pub(crate) search_highlight_matches: Vec<Aabb>,
    #[serde(skip)]
    pub(crate) search_active_match: Option<Aabb>,
}

impl Default for Engine {
    fn default() -> Self {
        let (tasks_tx, tasks_rx) = futures::channel::mpsc::unbounded::<EngineTask>();

        Self {
            config: EngineConfigShared(Arc::new(RwLock::new(EngineConfig::default()))),
            document: Document::default(),
            store: StrokeStore::default(),
            camera: Camera::default(),
            penholder: PenHolder::default(),

            #[cfg(feature = "ui")]
            audioplayer: None,
            animation: Animation::default(),
            tasks_tx: EngineTaskSender(tasks_tx),
            tasks_rx: Some(EngineTaskReceiver(tasks_rx)),
            background_tile_image: None,
            #[cfg(feature = "ui")]
            background_tile_texture: None,
            #[cfg(feature = "ui")]
            background_rendernodes: Vec::default(),
            origin_indicator_image: None,
            #[cfg(feature = "ui")]
            origin_indicator_texture: None,
            #[cfg(feature = "ui")]
            origin_indicator_rendernode: None,
            search_highlight_matches: Vec::new(),
            search_active_match: None,
        }
    }
}

/// Detailed search result match inside a text block, PDF page, or Vision-indexed page.
#[derive(Debug, Clone)]
pub struct TextSearchMatch {
    pub stroke_key: Option<StrokeKey>,
    pub page: usize,
    pub bounds: Aabb,
    pub snippet: String,
}

fn normalize_for_search(text: &str) -> String {
    let dehyphenated = text.replace("-\r\n", "").replace("-\n", "");
    let mut out = String::with_capacity(dehyphenated.len());
    let mut prev_space = true;
    for ch in dehyphenated.chars() {
        if ch == '\u{00ad}' || matches!(ch, '*' | '_' | '`' | '#' | '~' | '$') {
            continue;
        }
        // Expand common PDF typographic ligatures so word searches match naturally.
        match ch {
            '\u{fb00}' => {
                out.push_str("ff");
                prev_space = false;
                continue;
            }
            '\u{fb01}' => {
                out.push_str("fi");
                prev_space = false;
                continue;
            }
            '\u{fb02}' => {
                out.push_str("fl");
                prev_space = false;
                continue;
            }
            '\u{fb03}' => {
                out.push_str("ffi");
                prev_space = false;
                continue;
            }
            '\u{fb04}' => {
                out.push_str("ffl");
                prev_space = false;
                continue;
            }
            _ => {}
        }
        if ch.is_whitespace() || ch == '\u{00a0}' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        }
    }
    out.trim().to_string()
}

fn build_search_snippet(text: &str, query_lower: &str) -> String {
    let single_line: String = text
        .chars()
        .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
        .collect();
    let lower = single_line.to_lowercase();
    let Some(byte_pos) = lower.find(query_lower) else {
        return single_line.chars().take(60).collect();
    };
    let total_chars = single_line.chars().count();
    let match_char_idx = lower[..byte_pos].chars().count().min(total_chars);
    let start = match_char_idx.saturating_sub(20);
    let end = (start + 60).min(total_chars);
    let core: String = single_line.chars().skip(start).take(end - start).collect();
    let prefix = if start > 0 { "…" } else { "" };
    let suffix = if end < total_chars { "…" } else { "" };
    format!("{prefix}{}{suffix}", core.trim())
}

fn strip_xml_tags_for_search(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len().min(32_768));
    let mut in_tag = false;
    let mut prev_space = true;
    for ch in xml.chars() {
        match ch {
            '<' => {
                in_tag = true;
                if !prev_space {
                    out.push(' ');
                    prev_space = true;
                }
            }
            '>' => in_tag = false,
            _ if in_tag => {}
            c if c.is_whitespace() => {
                if !prev_space {
                    out.push(' ');
                    prev_space = true;
                }
            }
            c => {
                out.push(c);
                prev_space = false;
            }
        }
    }
    out
}

fn map_norm_bounds_to_stroke(
    rect: &rnote_compose::shapes::Rectangle,
    norm: [f32; 4],
) -> Aabb {
    let hw = rect.cuboid.half_extents[0];
    let hh = rect.cuboid.half_extents[1];
    let lx0 = (2.0 * (norm[0] as f64) - 1.0) * hw;
    let ly0 = (2.0 * (norm[1] as f64) - 1.0) * hh;
    let lx1 = (2.0 * (norm[2] as f64) - 1.0) * hw;
    let ly1 = (2.0 * (norm[3] as f64) - 1.0) * hh;

    let corners = [
        rect.affine.transform_point2(Vector2::new(lx0, ly0)),
        rect.affine.transform_point2(Vector2::new(lx1, ly0)),
        rect.affine.transform_point2(Vector2::new(lx0, ly1)),
        rect.affine.transform_point2(Vector2::new(lx1, ly1)),
    ];
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for c in corners {
        min_x = min_x.min(c[0]);
        min_y = min_y.min(c[1]);
        max_x = max_x.max(c[0]);
        max_y = max_y.max(c[1]);
    }
    Aabb::new(
        Vector2::new(min_x, min_y),
        Vector2::new(max_x.max(min_x + 4.0), max_y.max(min_y + 4.0)),
    )
}

fn collect_word_matches(
    stroke_key: Option<StrokeKey>,
    rect: &rnote_compose::shapes::Rectangle,
    pages: &[Aabb],
    words: &[crate::engine::import::ExtractedWord],
    q_norm: &str,
    out: &mut Vec<TextSearchMatch>,
) {
    let q_tokens: Vec<&str> = q_norm.split_whitespace().collect();
    if q_tokens.is_empty() || words.is_empty() {
        return;
    }

    if q_tokens.len() == 1 {
        let needle = q_tokens[0];
        let mut i = 0;
        while i < words.len() {
            let w_norm = normalize_for_search(&words[i].text);
            let mut matched_span: Option<usize> = None;

            if w_norm.contains(needle) {
                matched_span = Some(1);
            } else if words[i].text.ends_with('-') && i + 1 < words.len() {
                let joined = format!(
                    "{}{}",
                    words[i].text.trim_end_matches('-'),
                    words[i + 1].text
                );
                if normalize_for_search(&joined).contains(needle) {
                    matched_span = Some(2);
                }
            }

            if let Some(span) = matched_span {
                let mut merged = words[i].norm_bounds;
                for w in &words[i + 1..i + span] {
                    merged[0] = merged[0].min(w.norm_bounds[0]);
                    merged[1] = merged[1].min(w.norm_bounds[1]);
                    merged[2] = merged[2].max(w.norm_bounds[2]);
                    merged[3] = merged[3].max(w.norm_bounds[3]);
                }
                let snippet_start = i.saturating_sub(3);
                let snippet_end = (i + span + 4).min(words.len());
                let snippet = words[snippet_start..snippet_end]
                    .iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                let bounds = map_norm_bounds_to_stroke(rect, merged);
                out.push(TextSearchMatch {
                    stroke_key,
                    page: page_for_bounds(pages, bounds),
                    bounds,
                    snippet,
                });
                i += span;
            } else {
                i += 1;
            }
        }
    } else {
        let win_len = q_tokens.len();
        if words.len() < win_len {
            return;
        }
        let mut i = 0;
        while i + win_len <= words.len() {
            let mut matched_span = None;
            let max_span = (win_len + 2).min(words.len() - i);
            for span in win_len..=max_span {
                let mut joined = String::new();
                for j in 0..span {
                    let w = words[i + j].text.as_str();
                    if w.ends_with('-') && j + 1 < span {
                        joined.push_str(w.trim_end_matches('-'));
                    } else {
                        joined.push_str(w);
                        if j + 1 < span {
                            joined.push(' ');
                        }
                    }
                }
                if normalize_for_search(&joined).contains(q_norm) {
                    matched_span = Some(span);
                    break;
                }
            }
            if let Some(span) = matched_span {
                let mut merged = words[i].norm_bounds;
                for w in &words[i + 1..i + span] {
                    merged[0] = merged[0].min(w.norm_bounds[0]);
                    merged[1] = merged[1].min(w.norm_bounds[1]);
                    merged[2] = merged[2].max(w.norm_bounds[2]);
                    merged[3] = merged[3].max(w.norm_bounds[3]);
                }
                let snippet_start = i.saturating_sub(2);
                let snippet_end = (i + span + 3).min(words.len());
                let snippet = words[snippet_start..snippet_end]
                    .iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                let bounds = map_norm_bounds_to_stroke(rect, merged);
                out.push(TextSearchMatch {
                    stroke_key,
                    page: page_for_bounds(pages, bounds),
                    bounds,
                    snippet,
                });
                i += span;
            } else {
                i += 1;
            }
        }
    }
}

fn page_for_bounds(pages: &[Aabb], bounds: Aabb) -> usize {
    let center = bounds.center();
    pages
        .iter()
        .position(|p| p.contains_local_point(center.into()))
        .or_else(|| {
            pages
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    (a.center() - center)
                        .length_squared()
                        .total_cmp(&(b.center() - center).length_squared())
                })
                .map(|(i, _)| i)
        })
        .map(|i| i + 1)
        .unwrap_or(1)
}

impl Engine {
    pub(crate) const STROKE_BOUNDS_INTERSECTION_TOLERANCE: f64 = 1e-3;

    pub fn install_config(
        &mut self,
        config: &EngineConfigShared,
        data_dir: Option<PathBuf>,
    ) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();

        let pen_sounds = config.read().pen_sounds;

        self.config = config.clone();
        self.set_pen_sounds(pen_sounds, data_dir);

        widget_flags |= self
            .penholder
            .reinstall_pen_current_style(&mut engine_view_mut!(self));
        widget_flags |= self.doc_resize_to_fit_content();
        widget_flags.redraw = true;
        widget_flags.refresh_ui = true;
        widget_flags
    }

    pub fn engine_tasks_tx(&self) -> EngineTaskSender {
        self.tasks_tx.clone()
    }

    pub fn take_engine_tasks_rx(&mut self) -> Option<EngineTaskReceiver> {
        self.tasks_rx.take()
    }

    /// Whether pen sounds are enabled.
    pub fn pen_sounds(&self) -> bool {
        self.config.read().pen_sounds
    }

    /// Enables/disables the pen sounds.
    ///
    /// If pen sound should be enabled, the pkg data dir must be provided.
    pub fn set_pen_sounds(&mut self, pen_sounds: bool, pkg_data_dir: Option<PathBuf>) {
        self.config.write().pen_sounds = pen_sounds;

        #[cfg(feature = "ui")]
        {
            if pen_sounds {
                if let Some(pkg_data_dir) = pkg_data_dir {
                    // Only create and init a new audioplayer if it does not already exist
                    if self.audioplayer.is_none() {
                        self.audioplayer = match crate::AudioPlayer::new_init(pkg_data_dir) {
                            Ok(audioplayer) => Some(audioplayer),
                            Err(e) => {
                                error!(
                                    "Creating a new audioplayer failed while enabling pen sounds, Err: {e:?}"
                                );
                                None
                            }
                        }
                    }
                }
            } else {
                self.audioplayer.take();
            }
        }
        #[cfg(not(feature = "ui"))]
        {
            let _ = pkg_data_dir;
        }
    }

    pub fn optimize_epd(&self) -> bool {
        self.config.read().optimize_epd
    }

    /// Takes a snapshot of the current state.
    pub fn take_snapshot(&self) -> EngineSnapshot {
        let mut store_history_entry = self.store.create_history_entry();

        // Remove all trashed strokes
        let trashed_keys = store_history_entry
            .trash_components
            .iter()
            .filter_map(|(key, trash_comp)| if trash_comp.trashed { Some(key) } else { None })
            .collect::<Vec<StrokeKey>>();

        for key in trashed_keys {
            Arc::make_mut(&mut store_history_entry.stroke_components).remove(key);
            Arc::make_mut(&mut store_history_entry.chrono_components).remove(key);
        }
        StrokeStore::clear_textstroke_editing_in_map(&mut store_history_entry.stroke_components);

        EngineSnapshot {
            document: self.document.extract_snapshot_data(),
            camera: self.camera.extract_snapshot_data(),
            stroke_components: Arc::clone(&store_history_entry.stroke_components),
            chrono_components: Arc::clone(&store_history_entry.chrono_components),
            chrono_counter: store_history_entry.chrono_counter,
        }
    }

    /// Imports an engine snapshot. A save file should always be loaded with this method.
    pub fn load_snapshot(&mut self, snapshot: EngineSnapshot) -> WidgetFlags {
        self.search_highlight_matches.clear();
        self.search_active_match = None;
        self.document = snapshot.document.extract_snapshot_data();
        self.camera = snapshot.camera.extract_snapshot_data();
        let mut widget_flags = self.store.import_from_snapshot(&snapshot)
            | self.doc_resize_autoexpand()
            | self.current_pen_update_state()
            | self.background_rendering_regenerate()
            | self.update_content_rendering_current_viewport();
        widget_flags.refresh_ui = true;
        widget_flags.view_modified = true;
        widget_flags
    }

    /// Records the current store state and saves it as a history entry.
    pub fn record(&mut self, now: Instant) -> WidgetFlags {
        self.store.record(now)
    }

    /// Update the state of the latest history entry with the current document state.
    pub fn update_latest_history_entry(&mut self, now: Instant) -> WidgetFlags {
        self.store.update_latest_history_entry(now)
    }

    fn ensure_fixed_size_covers_strokes(&mut self) {
        if self.document.config.layout != Layout::FixedSize {
            return;
        }
        use rnote_compose::shapes::Shapeable;
        let format_h = self.document.config.format.height().max(1.0);
        let max_y = self
            .store
            .stroke_keys_unordered()
            .into_iter()
            .filter_map(|k| self.store.get_stroke_ref(k).map(|s| s.bounds().maxs[1]))
            .fold(0.0_f64, f64::max);
        let needed_height = ((max_y.max(1.0)) / format_h).ceil().max(1.0) * format_h;
        if needed_height > self.document.height {
            self.document.height = needed_height;
        }
    }

    /// Undo the latest changes.
    pub fn undo(&mut self, now: Instant) -> WidgetFlags {
        self.search_highlight_matches.clear();
        self.search_active_match = None;
        let mut wf = self.store.undo(now) | self.doc_resize_autoexpand();
        self.ensure_fixed_size_covers_strokes();
        wf |= self.current_pen_update_state() | self.update_rendering_current_viewport();
        wf
    }

    /// Redo the latest changes.
    pub fn redo(&mut self, now: Instant) -> WidgetFlags {
        self.search_highlight_matches.clear();
        self.search_active_match = None;
        let mut wf = self.store.redo(now) | self.doc_resize_autoexpand();
        self.ensure_fixed_size_covers_strokes();
        wf |= self.current_pen_update_state() | self.update_rendering_current_viewport();
        wf
    }

    pub fn can_undo(&self) -> bool {
        self.store.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.store.can_redo()
    }

    // Clears the entire engine.
    pub fn clear(&mut self) -> WidgetFlags {
        self.search_highlight_matches.clear();
        self.search_active_match = None;
        self.document.bookmarks.clear();
        self.document.vision_search_index.clear();
        self.store.clear() | self.current_pen_update_state() | self.return_to_origin(None)
    }

    /// Handle a received task from tasks_rx.
    /// Returns [WidgetFlags] to indicate what needs to be updated in the UI.
    ///
    /// An example of how to use it:
    /// ```rust, ignore
    ///
    /// glib::spawn_future_local(clone!(@weak canvas, @weak appwindow => async move {
    ///    let mut task_rx = canvas.engine_mut().regenerate_channel();
    ///
    ///    loop {
    ///        if let Some(task) = task_rx.next().await {
    ///            let (widget_flags, quit) = canvas.engine_mut().handle_engine_task(task);
    ///            canvas.emit_handle_widget_flags(widget_flags);
    ///
    ///            if quit {
    ///                break;
    ///            }
    ///        }
    ///    }
    /// }));
    /// ```
    pub fn handle_engine_task(&mut self, task: EngineTask) -> (WidgetFlags, bool) {
        let mut widget_flags = WidgetFlags::default();
        let mut quit = false;

        match task {
            EngineTask::UpdateStrokeWithImages {
                key,
                images,
                image_scale,
                generation,
            } => {
                if let Some(state) = self.store.render_comp_state(key) {
                    if self.store.render_comp_generation(key) != Some(generation) {
                        return (widget_flags, quit);
                    }
                    match state {
                        RenderCompState::Complete | RenderCompState::ForViewport(_) => {
                            // The rendering was already regenerated in the meantime,
                            // so we just discard the render task result
                        }
                        RenderCompState::BusyRenderingInTask => {
                            let scale_matches = (self.camera.image_scale()
                                - render_comp::RENDER_IMAGE_SCALE_TOLERANCE
                                ..self.camera.image_scale()
                                    + render_comp::RENDER_IMAGE_SCALE_TOLERANCE)
                                .contains(&image_scale);
                            let needs_rerender = self.store.take_needs_rerender(key);
                            if scale_matches {
                                // Only when the image scale is roughly the same as when the render task was started,
                                // the new images are considered valid and can replace the old.
                                self.store.replace_rendering_with_images(key, images);
                            } else {
                                self.store.set_rendering_dirty(key);
                            }
                            if needs_rerender || !scale_matches {
                                self.store.set_rendering_dirty(key);
                                self.store.regenerate_rendering_for_stroke_threaded(
                                    self.engine_tasks_tx(),
                                    key,
                                    self.camera.viewport(),
                                    self.camera.image_scale(),
                                );
                            }
                            widget_flags.redraw = true;
                        }
                        RenderCompState::Dirty => {
                            // If the state was flagged dirty in the meantime,
                            // it is expected that retriggering rendering will be handled elsewhere
                        }
                    }
                }
            }
            EngineTask::RenderStrokeFailed { key, generation } => {
                self.store.handle_render_failed(key, generation);
                if self.store.take_needs_rerender(key) {
                    self.store.regenerate_rendering_for_stroke_threaded(
                        self.engine_tasks_tx(),
                        key,
                        self.camera.viewport(),
                        self.camera.image_scale(),
                    );
                }
                widget_flags.redraw = true;
            }
            EngineTask::AppendImagesToStroke { key, images } => {
                self.store.append_rendering_images(key, images);
                widget_flags.redraw = true;
            }
            EngineTask::BlinkTypewriterCursor => {
                if let Pen::Typewriter(typewriter) = self.penholder.current_pen_mut() {
                    typewriter.toggle_cursor_visibility();
                    widget_flags.redraw = true;
                }
            }
            EngineTask::Zoom(zoom) => {
                widget_flags |= self.camera.zoom_temporarily_to(1.0) | self.camera.zoom_to(zoom);

                let all_strokes = self.store.stroke_keys_unordered();
                self.store.set_rendering_dirty_for_strokes(&all_strokes);
                widget_flags |= self.doc_resize_autoexpand()
                    | self.background_rendering_regenerate()
                    | self.update_rendering_current_viewport();
            }
            EngineTask::Quit => {
                widget_flags |= self.set_active(false);
                quit = true;
            }
        }

        (widget_flags, quit)
    }

    /// Handle a pen event.
    pub fn handle_pen_event(
        &mut self,
        event: PenEvent,
        pen_mode: Option<PenMode>,
        now: Instant,
    ) -> (EventPropagation, WidgetFlags) {
        self.penholder
            .handle_pen_event(event, pen_mode, now, &mut engine_view_mut!(self))
    }

    /// Handle a pressed shortcut key.
    pub fn handle_pressed_shortcut_key(
        &mut self,
        shortcut_key: ShortcutKey,
        now: Instant,
    ) -> (EventPropagation, WidgetFlags) {
        self.penholder
            .handle_pressed_shortcut_key(shortcut_key, now, &mut engine_view_mut!(self))
    }

    /// Change the pen style.
    pub fn change_pen_style(&mut self, new_style: PenStyle) -> WidgetFlags {
        self.penholder
            .change_style(new_style, &mut engine_view_mut!(self))
    }

    /// Change the pen style (temporary) override.
    pub fn change_pen_style_override(
        &mut self,
        new_style_override: Option<PenStyle>,
    ) -> WidgetFlags {
        self.penholder
            .change_style_override(new_style_override, &mut engine_view_mut!(self))
    }

    /// Change the pen mode. Relevant for stylus input.
    pub fn change_pen_mode(&mut self, pen_mode: PenMode) -> WidgetFlags {
        self.penholder
            .change_pen_mode(pen_mode, &mut engine_view_mut!(self))
    }

    /// Reinstall the pen in the current style.
    pub fn reinstall_pen_current_style(&mut self) -> WidgetFlags {
        self.penholder
            .reinstall_pen_current_style(&mut engine_view_mut!(self))
    }

    /// Set the engine active or inactive.
    pub fn set_active(&mut self, active: bool) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        if active {
            widget_flags |= self.reinstall_pen_current_style()
                | self.background_rendering_regenerate()
                | self.update_content_rendering_current_viewport();
            widget_flags.view_modified = true;
        } else {
            widget_flags |= self.clear_rendering() | self.penholder.deinit_current_pen();
        }
        widget_flags
    }

    /// Generate bounds for each page on the document which contains content.
    pub(crate) fn pages_bounds_w_content_for(
        document: &Document,
        store: &StrokeStore,
        split_order: SplitOrder,
    ) -> Vec<Aabb> {
        use rnote_compose::shapes::Shapeable;

        let doc_bounds = document.bounds();

        let pages_bounds = doc_bounds
            .split_extended_origin_aligned(document.config.format.size(), split_order)
            .into_iter()
            .filter(|page_bounds| {
                // Use the spatial R*-tree index to check only strokes near this page
                store
                    .keys_unordered_intersecting_bounds(*page_bounds)
                    .into_iter()
                    .any(|key| {
                        !store.trashed(key).unwrap_or(false)
                            && store.get_stroke_ref(key).is_some_and(|stroke| {
                                stroke.bounds().intersects_w_tolerance(
                                    page_bounds,
                                    Self::STROKE_BOUNDS_INTERSECTION_TOLERANCE,
                                )
                            })
                    })
            })
            .collect::<Vec<Aabb>>();

        if pages_bounds.is_empty() {
            // If no page has content, return the origin page
            vec![Aabb::new(Vector2::ZERO, document.config.format.size())]
        } else {
            pages_bounds
        }
    }

    /// Generate bounds for each page on the document which contains content.
    pub fn pages_bounds_w_content(&self, split_order: SplitOrder) -> Vec<Aabb> {
        Self::pages_bounds_w_content_for(&self.document, &self.store, split_order)
    }

    /// Returns the page bounds used for navigation and page indicators.
    ///
    /// In semi-infinite layouts only pages with content (or the origin page if empty) are included.
    pub(crate) fn navigation_pages_bounds_for(
        document: &Document,
        store: &StrokeStore,
    ) -> Vec<Aabb> {
        if document.config.layout == Layout::SemiInfinite {
            Self::pages_bounds_w_content_for(document, store, SplitOrder::RowMajor)
        } else {
            document.pages_bounds(SplitOrder::RowMajor)
        }
    }

    /// Returns the page bounds used for navigation and page indicators.
    pub fn navigation_pages_bounds(&self) -> Vec<Aabb> {
        Self::navigation_pages_bounds_for(&self.document, &self.store)
    }

    /// Returns the vertical camera surface offset `(min_y, max_y)` spanning only written pages
    /// when in [`Layout::SemiInfinite`], or `None` for other layouts.
    pub(crate) fn semi_infinite_vertical_scroll_limits_for(
        document: &Document,
        store: &StrokeStore,
        camera: &Camera,
    ) -> Option<(f64, f64)> {
        if document.config.layout != Layout::SemiInfinite {
            return None;
        }
        let format_h = document.config.format.height().max(1.0);
        let keys = store.stroke_keys_unordered();
        let (min_doc_y, max_doc_y) = if let Some(bounds) = store.bounds_for_strokes(&keys) {
            let min_doc_y = ((bounds.mins[1] / format_h).floor() * format_h).max(0.0);
            let max_doc_y = ((bounds.maxs[1] / format_h).ceil() * format_h).max(min_doc_y + format_h);
            (min_doc_y, max_doc_y)
        } else {
            (0.0, format_h)
        };
        let zoom = camera.total_zoom();
        let view_h = camera.size()[1];
        let min_y = (min_doc_y - Document::SHADOW_WIDTH) * zoom;
        let max_y = ((max_doc_y + Document::SHADOW_WIDTH) * zoom - view_h).max(min_y);
        Some((min_y, max_y))
    }

    /// Returns vertical camera surface offset limits for arrow scrolling in semi-infinite layout.
    pub fn semi_infinite_vertical_scroll_limits(&self) -> Option<(f64, f64)> {
        Self::semi_infinite_vertical_scroll_limits_for(&self.document, &self.store, &self.camera)
    }

    /// Generates bounds which contain all pages on the doc with content, extended to fit the current format.
    pub fn bounds_w_content_extended(&self) -> Option<Aabb> {
        let pages_bounds = self.pages_bounds_w_content(SplitOrder::default());

        if pages_bounds.is_empty() {
            return None;
        }

        Some(
            pages_bounds
                .into_iter()
                .fold(Aabb::new_invalid(), |prev, next| prev.merged(&next)),
        )
    }

    /// First zoom temporarily and then permanently after a timeout.
    ///
    /// Repeated calls to this function reset the timeout.
    pub fn zoom_w_timeout(&mut self, zoom: f64) -> WidgetFlags {
        self.camera.zoom_w_timeout(zoom, self.tasks_tx.clone())
    }

    pub fn set_scale_factor(&mut self, scale_factor: f64) -> WidgetFlags {
        self.store
            .set_rendering_dirty_for_strokes(&self.store.stroke_keys_as_rendered());
        self.camera.set_scale_factor(scale_factor)
            | self.background_rendering_regenerate()
            | self.update_content_rendering_current_viewport()
    }

    /// Resizes the doc to the format and to fit all strokes.
    ///
    /// Background rendering then needs to be updated.
    pub fn doc_resize_to_fit_content(&mut self) -> WidgetFlags {
        let widget_flags = self
            .document
            .resize_to_fit_content(&self.store, &self.camera);
        if widget_flags.resize {
            widget_flags | self.update_rendering_current_viewport()
        } else {
            widget_flags
        }
    }

    pub fn return_to_origin(&mut self, parent_width: Option<f64>) -> WidgetFlags {
        let zoom = self.camera.zoom();
        let new_offset = if let Some(parent_width) = parent_width {
            if self.document.config.format.width() * zoom <= parent_width {
                Vector2::new(
                    (self.document.config.format.width() * 0.5 * zoom) - parent_width * 0.5,
                    -Document::SHADOW_WIDTH * zoom,
                )
            } else {
                // If the zoomed format width is larger than the displayed surface, we zoom to a fixed origin
                Vector2::new(
                    -Document::SHADOW_WIDTH * zoom,
                    -Document::SHADOW_WIDTH * zoom,
                )
            }
        } else {
            Vector2::new(
                -Document::SHADOW_WIDTH * zoom,
                -Document::SHADOW_WIDTH * zoom,
            )
        };
        self.camera_set_offset_expand(new_offset)
    }

    /// Returns `(current_page, total_pages)` (1-based) for the current camera viewport.
    pub fn current_page_info(&self) -> (usize, usize) {
        let pages = self.navigation_pages_bounds();
        let total = pages.len().max(1);
        if pages.is_empty() {
            return (1, 1);
        }
        let viewport = self.camera.viewport();
        let center = viewport.center();

        if let Some(idx) = pages.iter().position(|p| p.contains_local_point(center.into())) {
            return (idx + 1, total);
        }

        // Fall back to the page nearest to the viewport center.
        let nearest = pages
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                let da = (a.center() - center).length_squared();
                let db = (b.center() - center).length_squared();
                da.total_cmp(&db)
            })
            .map(|(idx, _)| idx)
            .unwrap_or(0);

        (nearest + 1, total)
    }

    /// Scrolls the camera to the given 1-based page number.
    pub fn go_to_page(&mut self, page_num: usize, parent_width: Option<f64>) -> WidgetFlags {
        let pages = self.navigation_pages_bounds();
        if pages.is_empty() {
            return WidgetFlags::default();
        }
        let idx = page_num.saturating_sub(1).min(pages.len() - 1);
        let page = pages[idx];
        let zoom = self.camera.zoom();

        let x = if let Some(parent_width) = parent_width {
            if page.extents()[0] * zoom <= parent_width {
                (page.center()[0] * zoom) - parent_width * 0.5
            } else {
                (page.mins[0] - Document::SHADOW_WIDTH) * zoom
            }
        } else {
            (page.mins[0] - Document::SHADOW_WIDTH) * zoom
        };
        let y = (page.mins[1] - Document::SHADOW_WIDTH) * zoom;

        let widget_flags = if self.document.config.layout == Layout::SemiInfinite {
            self.camera_set_offset(Vector2::new(x, y))
        } else {
            self.camera_set_offset_expand(Vector2::new(x, y))
        };
        widget_flags | self.update_rendering_current_viewport()
    }

    /// Resize the doc when in autoexpanding layouts. called e.g. when finishing a new stroke.
    ///
    /// Background rendering then needs to be updated.
    pub fn doc_resize_autoexpand(&mut self) -> WidgetFlags {
        let widget_flags = self.document.resize_autoexpand(&self.store, &self.camera);
        if widget_flags.resize {
            widget_flags | self.update_rendering_current_viewport()
        } else {
            widget_flags
        }
    }

    /// Expand the doc to the camera when in autoexpanding layouts. called e.g. when dragging with touch.
    ///
    /// Background and content rendering then need to be updated.
    pub fn doc_expand_autoexpand(&mut self) -> WidgetFlags {
        self.document.expand_autoexpand(&self.camera, &self.store)
    }

    /// Add a page to the document when in fixed size layout.
    ///
    /// Document layout must be set to fixed-size.
    pub fn doc_add_page_fixed_size(&mut self) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        if self.document.add_page_fixed_size() {
            widget_flags |= self.update_rendering_current_viewport();
            widget_flags.resize = true;
        }
        widget_flags
    }

    /// Remove a page from the document when in fixed size layout.
    ///
    /// Document layout must be set to fixed-size.
    pub fn doc_remove_page_fixed_size(&mut self) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        if self.document.remove_page_fixed_size() {
            self.store.set_trashed_keys(
                &self
                    .store
                    .keys_below_y(self.document.y + self.document.height),
                true,
            );
            let page_count = self.document.pages_bounds(SplitOrder::RowMajor).len();
            self.document.bookmarks.retain(|b| b.page <= page_count);
            self.document
                .vision_search_index
                .retain(|v| v.page <= page_count);
            widget_flags |= self.record(Instant::now()) | self.update_rendering_current_viewport();
            widget_flags.resize = true;
            widget_flags.store_modified = true;
        }
        widget_flags
    }

    /// Update the viewport offset of the camera, clamped to mins and maxs values depending on the document layout.
    ///
    /// Background and content rendering then need to be updated.
    pub fn camera_set_offset(&mut self, offset: Vector2) -> WidgetFlags {
        self.camera.set_offset(offset, &self.document)
    }

    /// Update the viewport offset of the camera, clamped to mins and maxs values depending on the document layout.
    ///
    /// Expands the document when in autoexpanding layouts.
    ///
    /// Background and content rendering then need to be updated.
    pub fn camera_set_offset_expand(&mut self, offset: Vector2) -> WidgetFlags {
        let widget_flags = self.camera.set_offset(offset, &self.document);
        widget_flags | self.doc_expand_autoexpand()
    }

    /// Update the viewport size of the camera.
    ///
    /// Background and content rendering then need to be updated.
    pub fn camera_set_size(&mut self, size: Vector2) -> WidgetFlags {
        self.camera.set_size(size)
    }

    /// The minimum and maximum surface bounds (document including overshoot) in surface coordinate space.
    pub fn camera_surface_mins_maxs(&self) -> (Vector2, Vector2) {
        self.camera.surface_mins_maxs(&self.document)
    }

    /// Update the current pen with the current engine state.
    ///
    /// Needs to be called when the engine state was changed outside of pen events.
    /// ( e.g. trash all strokes, set strokes selected, etc. )
    pub fn current_pen_update_state(&mut self) -> WidgetFlags {
        self.penholder
            .current_pen_update_state(&mut engine_view_mut!(self))
    }

    /// Fetch clipboard content from the current pen.
    #[allow(clippy::type_complexity)]
    pub fn fetch_clipboard_content(
        &self,
    ) -> oneshot::Receiver<anyhow::Result<(Vec<(Vec<u8>, String)>, WidgetFlags)>> {
        self.penholder.fetch_clipboard_content(&engine_view!(self))
    }

    /// Cut clipboard content from the current pen.
    #[allow(clippy::type_complexity)]
    pub fn cut_clipboard_content(
        &mut self,
    ) -> oneshot::Receiver<anyhow::Result<(Vec<(Vec<u8>, String)>, WidgetFlags)>> {
        self.penholder
            .cut_clipboard_content(&mut engine_view_mut!(self))
    }

    pub fn set_doc_layout(&mut self, layout: Layout) -> WidgetFlags {
        if self.document.config.layout != layout {
            self.document.config.layout = layout;
            self.doc_resize_to_fit_content()
        } else {
            self.doc_resize_autoexpand()
        }
    }

    pub fn select_all_strokes(&mut self) -> WidgetFlags {
        let widget_flags = self.change_pen_style(PenStyle::Selector);
        self.store
            .set_selected_keys(&self.store.stroke_keys_as_rendered(), true);
        widget_flags
            | self.current_pen_update_state()
            | self.doc_resize_autoexpand()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport()
    }

    pub fn deselect_all_strokes(&mut self) -> WidgetFlags {
        let widget_flags = self.change_pen_style(PenStyle::Selector);
        self.store
            .set_selected_keys(&self.store.selection_keys_as_rendered(), false);
        widget_flags
            | self.current_pen_update_state()
            | self.doc_resize_autoexpand()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport()
    }

    pub fn select_with_bounds(
        &mut self,
        bounds: Aabb,
        collision: SelectionCollision,
    ) -> WidgetFlags {
        let select = match collision {
            SelectionCollision::Contains => self.store.stroke_keys_as_rendered_in_bounds(bounds),
            SelectionCollision::Intersects => self
                .store
                .stroke_keys_as_rendered_intersecting_bounds(bounds),
        };
        self.store.set_selected_keys(&select, true);
        let mut widget_flags = self.current_pen_update_state()
            | self.doc_resize_autoexpand()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport();
        widget_flags.store_modified = true;
        widget_flags
    }

    pub fn duplicate_selection(&mut self) -> WidgetFlags {
        let new_selected = self.store.duplicate_selection();
        self.store.update_geometry_for_strokes(&new_selected);
        self.current_pen_update_state()
            | self.doc_resize_autoexpand()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport()
    }

    pub fn trash_selection(&mut self) -> WidgetFlags {
        let selection_keys = self.store.selection_keys_as_rendered();
        self.store.set_trashed_keys(&selection_keys, true);
        self.current_pen_update_state()
            | self.doc_resize_autoexpand()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport()
    }

    pub fn nothing_selected(&self) -> bool {
        self.store.selection_keys_unordered().is_empty()
    }

    pub fn selection_bounds(&self) -> Option<Aabb> {
        let keys = self.store.selection_keys_as_rendered();
        self.store.bounds_for_strokes(&keys)
    }

    /// Returns a copy of the single selected image stroke, if exactly one image is selected.
    pub fn selected_image_stroke(&self) -> Option<Stroke> {
        let keys = self.store.selection_keys_unordered();
        if keys.len() != 1 {
            return None;
        }

        match self.store.get_stroke_ref(keys[0])? {
            stroke @ (Stroke::BitmapImage(_) | Stroke::VectorImage(_)) => Some(stroke.clone()),
            _ => None,
        }
    }

    /// Crops the selected image stroke by the given edges.
    ///
    /// Returns `None` if no single valid image stroke is selected or the crop is invalid.
    pub fn crop_selected_image(&mut self, crop_edges: CropEdges) -> Option<WidgetFlags> {
        if !crop_edges.is_valid() {
            return None;
        }

        let keys = self.store.selection_keys_unordered();
        if keys.len() != 1 {
            return None;
        }
        let key = keys[0];

        let cropped_stroke = self.store.get_stroke_ref(key)?.cropped(crop_edges)?;
        let stroke = self.store.get_stroke_mut(key)?;
        *stroke = cropped_stroke;

        self.store.update_geometry_for_strokes(&[key]);
        self.store.regenerate_rendering_for_stroke_threaded(
            self.tasks_tx.clone(),
            key,
            self.camera.viewport(),
            self.camera.image_scale(),
        );

        let mut widget_flags = self.doc_resize_autoexpand()
            | self.current_pen_update_state()
            | self.record(Instant::now());
        widget_flags.store_modified = true;
        widget_flags.redraw = true;
        Some(widget_flags)
    }

    pub fn change_selection_stroke_colors(&mut self, stroke_color: Color) -> WidgetFlags {
        self.store
            .change_stroke_colors(&self.store.selection_keys_as_rendered(), stroke_color)
            | self.record(Instant::now())
            | self.update_content_rendering_current_viewport()
    }

    pub fn change_selection_fill_colors(&mut self, fill_color: Color) -> WidgetFlags {
        self.store
            .change_fill_colors(&self.store.selection_keys_as_rendered(), fill_color)
            | self.record(Instant::now())
            | self.update_content_rendering_current_viewport()
    }

    pub fn invert_selection_colors(&mut self) -> WidgetFlags {
        self.store
            .invert_color_brightness(&self.store.selection_keys_as_rendered())
            | self.record(Instant::now())
            | self.update_content_rendering_current_viewport()
    }

    pub fn text_selection_change_style<F>(&mut self, modify_func: F) -> WidgetFlags
    where
        F: FnOnce(&mut TextStyle),
    {
        let mut widget_flags = WidgetFlags::default();
        if let Pen::Typewriter(typewriter) = self.penholder.current_pen_mut() {
            widget_flags |= typewriter
                .change_text_style_in_modifying_stroke(modify_func, &mut engine_view_mut!(self))
        }
        widget_flags
    }

    pub fn text_selection_remove_attributes(&mut self) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        if let Pen::Typewriter(typewriter) = self.penholder.current_pen_mut() {
            widget_flags |=
                typewriter.remove_text_attributes_current_selection(&mut engine_view_mut!(self))
        }
        widget_flags
    }

    pub fn text_select_closest_word(&mut self) {
        if let Pen::Typewriter(typewriter) = self.penholder.current_pen_mut() {
            typewriter.select_closest_word(&mut engine_view_mut!(self))
        }
    }

    pub fn text_select_closest_line(&mut self) {
        if let Pen::Typewriter(typewriter) = self.penholder.current_pen_mut() {
            typewriter.select_closest_line(&mut engine_view_mut!(self))
        }
    }

    pub fn text_selection_toggle_attribute(
        &mut self,
        text_attribute: TextAttribute,
    ) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        if let Pen::Typewriter(typewriter) = self.penholder.current_pen_mut() {
            widget_flags |= typewriter.toggle_text_attribute_current_selection(
                text_attribute,
                &mut engine_view_mut!(self),
            )
        }
        widget_flags
    }

    pub fn text_selection_add_attribute(&mut self, text_attribute: TextAttribute) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        if let Pen::Typewriter(typewriter) = self.penholder.current_pen_mut() {
            widget_flags |= typewriter
                .add_text_attribute_current_selection(text_attribute, &mut engine_view_mut!(self))
        }
        widget_flags
    }

    pub fn text_change_color(&mut self, color: Color) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        if let Pen::Typewriter(typewriter) = self.penholder.current_pen_mut() {
            if typewriter.selection_range().is_some() {
                widget_flags |= typewriter.replace_text_attribute_current_selection(
                    TextAttribute::TextColor(color),
                    &mut engine_view_mut!(self),
                )
            } else {
                widget_flags |= typewriter.change_text_style_in_modifying_stroke(
                    |style| style.color = color,
                    &mut engine_view_mut!(self),
                )
            }
        }
        widget_flags
    }

    /// Handle a requested animation frame.
    ///
    /// Can request another frame using `EngineViewMut#animation.claim_frame()`.
    pub fn handle_animation_frame(&mut self) {
        self.penholder
            .handle_animation_frame(&mut engine_view_mut!(self));
    }

    pub fn current_pen_style_w_override(&self) -> PenStyle {
        self.penholder
            .current_pen_style_w_override(&engine_view!(self))
    }

    /// Case-insensitive text search across all non-trashed `TextStroke`s, sorted top-to-bottom, left-to-right.
    pub fn search_text(&self, query: &str) -> Vec<(StrokeKey, Aabb)> {
        use rnote_compose::shapes::Shapeable;
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let mut matches: Vec<(StrokeKey, Aabb)> = self
            .store
            .stroke_keys_as_rendered()
            .into_iter()
            .filter_map(|key| {
                let Stroke::TextStroke(ts) = self.store.get_stroke_ref(key)? else {
                    return None;
                };
                if ts.text.to_lowercase().contains(&q) {
                    Some((key, ts.bounds()))
                } else {
                    None
                }
            })
            .collect();
        matches.sort_by(|(_, a), (_, b)| {
            a.mins
                .y
                .partial_cmp(&b.mins.y)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    a.mins
                        .x
                        .partial_cmp(&b.mins.x)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
        matches
    }

    /// Returns all bookmarks stored on the document.
    pub fn bookmarks(&self) -> &[crate::document::PageBookmark] {
        &self.document.bookmarks
    }

    /// Inserts or updates a bookmark for `page` (1-based).
    pub fn set_bookmark(
        &mut self,
        page: usize,
        title: String,
        color: Option<String>,
    ) -> WidgetFlags {
        let page = page.max(1);
        let title = title.trim().to_string();
        if title.is_empty() {
            return WidgetFlags::default();
        }
        if let Some(existing) = self.document.bookmarks.iter_mut().find(|b| b.page == page) {
            existing.title = title;
            existing.color = color;
        } else {
            self.document.bookmarks.push(crate::document::PageBookmark {
                page,
                title,
                color,
            });
            self.document.bookmarks.sort_by_key(|b| b.page);
        }
        let mut widget_flags = WidgetFlags::default();
        widget_flags.store_modified = true;
        widget_flags.refresh_ui = true;
        widget_flags
    }

    /// Removes the bookmark on `page` (1-based), if present.
    pub fn remove_bookmark(&mut self, page: usize) -> WidgetFlags {
        let prev_len = self.document.bookmarks.len();
        self.document.bookmarks.retain(|b| b.page != page);
        let mut widget_flags = WidgetFlags::default();
        if self.document.bookmarks.len() != prev_len {
            widget_flags.store_modified = true;
            widget_flags.refresh_ui = true;
        }
        widget_flags
    }

    /// Sets transient canvas highlight rectangles for active search results.
    pub fn set_search_highlights(&mut self, matches: Vec<Aabb>, active: Option<Aabb>) -> WidgetFlags {
        self.search_highlight_matches = matches;
        self.search_active_match = active;
        WidgetFlags {
            redraw: true,
            ..Default::default()
        }
    }

    /// Clears transient search highlights from the canvas.
    pub fn clear_search_highlights(&mut self) -> WidgetFlags {
        if self.search_highlight_matches.is_empty() && self.search_active_match.is_none() {
            return WidgetFlags::default();
        }
        self.search_highlight_matches.clear();
        self.search_active_match = None;
        WidgetFlags {
            redraw: true,
            ..Default::default()
        }
    }

    /// Samples the rendered color at `doc_pos` (across PDFs, images, typed text, strokes, and background).
    pub fn sample_color_at(&self, doc_pos: Vector2) -> Option<Color> {
        let half = Vector2::splat(1.5);
        let sample_bounds = Aabb::new(doc_pos - half, doc_pos + half);
        let keys = self
            .store
            .stroke_keys_as_rendered_intersecting_bounds(sample_bounds);
        let content = self
            .stroke_content_from_sorted_keys(keys)
            .with_bounds(sample_bounds);
        let img = Image::gen_with_cairo(
            |cairo_cx| content.draw_to_cairo(cairo_cx, true, true, false, 0.0, 2.0),
            sample_bounds,
            2.0,
        )
        .ok()?;
        let w = img.pixel_width as usize;
        let h = img.pixel_height as usize;
        if w == 0 || h == 0 {
            return None;
        }
        let cx = w / 2;
        let cy = h / 2;
        let idx = (cy * w + cx) * 4;
        let bytes = img.data.as_ref();
        if idx + 3 >= bytes.len() {
            return None;
        }
        let a = f64::from(bytes[idx + 3]) / 255.0;
        let (r, g, b) = if a > 1e-4 {
            (
                (f64::from(bytes[idx]) / 255.0 / a).clamp(0.0, 1.0),
                (f64::from(bytes[idx + 1]) / 255.0 / a).clamp(0.0, 1.0),
                (f64::from(bytes[idx + 2]) / 255.0 / a).clamp(0.0, 1.0),
            )
        } else {
            (1.0, 1.0, 1.0)
        };
        Some(Color { r, g, b, a: 1.0 })
    }

    pub fn vision_index_page_count(&self) -> usize {
        self.document.vision_search_index.len()
    }

    /// Computes a deterministic 64-bit fingerprint for strokes intersecting `page_bounds`.
    pub fn page_content_fingerprint(&self, page_bounds: Aabb) -> u64 {
        use rnote_compose::shapes::Shapeable;

        let keys = self
            .store
            .stroke_keys_as_rendered_intersecting_bounds(page_bounds);
        let mut h: u64 = 0xcbf29ce484222325;
        let mix = |hash: &mut u64, val: u64| {
            *hash ^= val;
            *hash = hash.wrapping_mul(0x100000001b3);
        };
        mix(&mut h, keys.len() as u64);
        for key in keys {
            if let Some(stroke) = self.store.get_stroke_ref(key) {
                let kind_tag = match stroke {
                    Stroke::BrushStroke(_) => 1,
                    Stroke::ShapeStroke(_) => 2,
                    Stroke::TextStroke(_) => 3,
                    Stroke::VectorImage(_) => 4,
                    Stroke::BitmapImage(_) => 5,
                };
                mix(&mut h, kind_tag);
                let b = stroke.bounds();
                mix(&mut h, b.mins[0].to_bits());
                mix(&mut h, b.mins[1].to_bits());
                mix(&mut h, b.maxs[0].to_bits());
                mix(&mut h, b.maxs[1].to_bits());
            }
        }
        h
    }

    /// Returns `(page_num_1based, render_page_index_0based, content_hash)` for pages that
    /// contain strokes (PDF/images/handwriting/shapes) not yet indexed for the current content.
    pub fn unindexed_vision_pages(&self) -> Vec<(usize, usize, u64)> {
        let nav_pages = self.navigation_pages_bounds();
        let all_pages = crate::page_html::page_bounds_list(self);
        let mut out = Vec::new();
        for (idx, &page_bounds) in nav_pages.iter().enumerate() {
            let page_num = idx + 1;
            let keys = self
                .store
                .stroke_keys_as_rendered_intersecting_bounds(page_bounds);
            let has_visual = keys.iter().any(|k| {
                matches!(
                    self.store.get_stroke_ref(*k),
                    Some(
                        Stroke::BrushStroke(_)
                            | Stroke::ShapeStroke(_)
                            | Stroke::VectorImage(_)
                            | Stroke::BitmapImage(_)
                    )
                )
            });
            if !has_visual {
                continue;
            }
            let fp = self.page_content_fingerprint(page_bounds);
            if self
                .document
                .vision_search_index
                .iter()
                .any(|entry| entry.page == page_num && entry.content_hash == fp)
            {
                continue;
            }
            let c = page_bounds.center();
            let render_idx = all_pages
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    (a.center() - c)
                        .length_squared()
                        .total_cmp(&(b.center() - c).length_squared())
                })
                .map(|(i, _)| i)
                .unwrap_or(idx);
            out.push((page_num, render_idx, fp));
        }
        out
    }

    /// Fast early-exit check whether at least one page has visual content missing from `vision_search_index`.
    pub fn has_unindexed_vision_pages(&self) -> bool {
        let nav_pages = self.navigation_pages_bounds();
        for (idx, &page_bounds) in nav_pages.iter().enumerate() {
            let page_num = idx + 1;
            let has_visual = self
                .store
                .keys_unordered_intersecting_bounds(page_bounds)
                .into_iter()
                .any(|k| {
                    !self.store.trashed(k).unwrap_or(false)
                        && matches!(
                            self.store.get_stroke_ref(k),
                            Some(
                                Stroke::BrushStroke(_)
                                    | Stroke::ShapeStroke(_)
                                    | Stroke::VectorImage(_)
                                    | Stroke::BitmapImage(_)
                            )
                        )
                });
            if !has_visual {
                continue;
            }
            let fp = self.page_content_fingerprint(page_bounds);
            if !self
                .document
                .vision_search_index
                .iter()
                .any(|entry| entry.page == page_num && entry.content_hash == fp)
            {
                return true;
            }
        }
        false
    }

    /// Inserts or updates a Vision search index entry for `entry.page` (1-based).
    pub fn set_vision_page_index(&mut self, entry: crate::document::VisionPageIndex) -> WidgetFlags {
        if let Some(existing) = self
            .document
            .vision_search_index
            .iter_mut()
            .find(|e| e.page == entry.page)
        {
            *existing = entry;
        } else {
            self.document.vision_search_index.push(entry);
            self.document.vision_search_index.sort_by_key(|e| e.page);
        }
        WidgetFlags {
            store_modified: true,
            ..Default::default()
        }
    }

    /// Returns `true` if any rendered vector/bitmap image lacks an extracted searchable text layer.
    pub fn has_unindexed_image_pages(&self) -> bool {
        self.store.stroke_keys_as_rendered().into_iter().any(|key| {
            match self.store.get_stroke_ref(key) {
                Some(Stroke::VectorImage(vi)) => {
                    vi.extracted_text.is_none()
                        && vi.extracted_words.is_empty()
                        && vi.html_source.is_none()
                        && !vi.svg_data.contains("<text")
                }
                Some(Stroke::BitmapImage(bi)) => {
                    bi.extracted_text.is_none()
                        && bi.extracted_words.is_empty()
                        && bi.html_source.is_none()
                }
                _ => false,
            }
        })
    }

    /// Case-insensitive search across typed/Markdown text, HTML artifacts, and imported PDF text.
    pub fn search_text_detailed(&self, query: &str) -> Vec<TextSearchMatch> {
        use rnote_compose::shapes::Shapeable;
        let q_lower = query.trim().to_lowercase();
        let q_norm = normalize_for_search(query);
        if q_lower.is_empty() && q_norm.is_empty() {
            return Vec::new();
        }
        let q_effective = if q_norm.is_empty() {
            q_lower.clone()
        } else {
            q_norm
        };

        let pages = self.navigation_pages_bounds();
        let mut matches: Vec<TextSearchMatch> = Vec::new();

        for key in self.store.stroke_keys_as_rendered() {
            let Some(stroke) = self.store.get_stroke_ref(key) else {
                continue;
            };
            let stroke_bounds = stroke.bounds();
            match stroke {
                Stroke::TextStroke(ts) => {
                    let lines: Vec<&str> = ts.text.lines().collect();
                    let n_lines = lines.len().max(1);
                    let line_h = (stroke_bounds.extents()[1] / n_lines as f64).max(16.0);
                    let mut line_hits = 0usize;

                    for (idx, line) in lines.iter().enumerate() {
                        let line_lower = line.to_lowercase();
                        let line_norm = normalize_for_search(line);
                        if line_lower.contains(&q_lower) || line_norm.contains(&q_effective) {
                            let y0 = stroke_bounds.mins[1] + idx as f64 * line_h;
                            let y1 = (stroke_bounds.mins[1] + (idx + 1) as f64 * line_h)
                                .min(stroke_bounds.maxs[1])
                                .max(y0 + 14.0);
                            let line_bounds = Aabb::new(
                                Vector2::new(stroke_bounds.mins[0], y0),
                                Vector2::new(stroke_bounds.maxs[0], y1),
                            );
                            let snippet = if line_lower.contains(&q_lower) {
                                build_search_snippet(line, &q_lower)
                            } else {
                                build_search_snippet(&line_norm, &q_effective)
                            };
                            matches.push(TextSearchMatch {
                                stroke_key: Some(key),
                                page: page_for_bounds(&pages, line_bounds),
                                bounds: line_bounds,
                                snippet,
                            });
                            line_hits += 1;
                        }
                    }

                    if line_hits == 0 {
                        let whole_norm = normalize_for_search(&ts.text);
                        if ts.text.to_lowercase().contains(&q_lower)
                            || whole_norm.contains(&q_effective)
                        {
                            matches.push(TextSearchMatch {
                                stroke_key: Some(key),
                                page: page_for_bounds(&pages, stroke_bounds),
                                bounds: stroke_bounds,
                                snippet: build_search_snippet(&whole_norm, &q_effective),
                            });
                        }
                    }
                }
                Stroke::VectorImage(vi) => {
                    if !vi.extracted_words.is_empty() {
                        collect_word_matches(
                            Some(key),
                            &vi.rectangle,
                            &pages,
                            &vi.extracted_words,
                            &q_effective,
                            &mut matches,
                        );
                    } else if let Some(txt) = vi.extracted_text.as_deref() {
                        let txt_norm = normalize_for_search(txt);
                        if txt.to_lowercase().contains(&q_lower) || txt_norm.contains(&q_effective) {
                            matches.push(TextSearchMatch {
                                stroke_key: Some(key),
                                page: page_for_bounds(&pages, stroke_bounds),
                                bounds: stroke_bounds,
                                snippet: build_search_snippet(&txt_norm, &q_effective),
                            });
                        }
                    } else if let Some(html) = vi.html_source.as_ref() {
                        let plain = normalize_for_search(&strip_xml_tags_for_search(&html.html));
                        if plain.contains(&q_effective) {
                            matches.push(TextSearchMatch {
                                stroke_key: Some(key),
                                page: page_for_bounds(&pages, stroke_bounds),
                                bounds: stroke_bounds,
                                snippet: build_search_snippet(&plain, &q_effective),
                            });
                        }
                    } else if vi.svg_data.contains("<text") {
                        let plain = normalize_for_search(&strip_xml_tags_for_search(&vi.svg_data));
                        if plain.contains(&q_effective) {
                            matches.push(TextSearchMatch {
                                stroke_key: Some(key),
                                page: page_for_bounds(&pages, stroke_bounds),
                                bounds: stroke_bounds,
                                snippet: build_search_snippet(&plain, &q_effective),
                            });
                        }
                    }
                }
                Stroke::BitmapImage(bi) => {
                    if !bi.extracted_words.is_empty() {
                        collect_word_matches(
                            Some(key),
                            &bi.rectangle,
                            &pages,
                            &bi.extracted_words,
                            &q_effective,
                            &mut matches,
                        );
                    } else if let Some(txt) = bi.extracted_text.as_deref() {
                        let txt_norm = normalize_for_search(txt);
                        if txt.to_lowercase().contains(&q_lower) || txt_norm.contains(&q_effective) {
                            matches.push(TextSearchMatch {
                                stroke_key: Some(key),
                                page: page_for_bounds(&pages, stroke_bounds),
                                bounds: stroke_bounds,
                                snippet: build_search_snippet(&txt_norm, &q_effective),
                            });
                        }
                    } else if let Some(html) = bi.html_source.as_ref() {
                        let plain = normalize_for_search(&strip_xml_tags_for_search(&html.html));
                        if plain.contains(&q_effective) {
                            matches.push(TextSearchMatch {
                                stroke_key: Some(key),
                                page: page_for_bounds(&pages, stroke_bounds),
                                bounds: stroke_bounds,
                                snippet: build_search_snippet(&plain, &q_effective),
                            });
                        }
                    }
                }
                _ => {}
            }
        }

        // Also search AI Vision-indexed page transcriptions (covers legacy PDFs, scans & handwriting).
        let mut vision_matches: Vec<TextSearchMatch> = Vec::new();
        for entry in &self.document.vision_search_index {
            let Some(&page_bounds) = pages.get(entry.page.saturating_sub(1)) else {
                continue;
            };
            let page_rect = rnote_compose::shapes::Rectangle::from_half_extents(
                page_bounds.center(),
                page_bounds.extents() * 0.5,
            );
            let before = vision_matches.len();
            if !entry.words.is_empty() {
                collect_word_matches(
                    None,
                    &page_rect,
                    &pages,
                    &entry.words,
                    &q_effective,
                    &mut vision_matches,
                );
            }
            if vision_matches.len() == before && !entry.text.trim().is_empty() {
                let lines: Vec<&str> = entry.text.lines().collect();
                let n_lines = lines.len().max(1);
                let line_h = (page_bounds.extents()[1] / n_lines as f64).max(16.0);
                for (idx, line) in lines.iter().enumerate() {
                    let line_lower = line.to_lowercase();
                    let line_norm = normalize_for_search(line);
                    if line_lower.contains(&q_lower) || line_norm.contains(&q_effective) {
                        let y0 = page_bounds.mins[1] + idx as f64 * line_h;
                        let y1 = (page_bounds.mins[1] + (idx + 1) as f64 * line_h)
                            .min(page_bounds.maxs[1])
                            .max(y0 + 14.0);
                        let line_bounds = Aabb::new(
                            Vector2::new(page_bounds.mins[0] + 24.0, y0),
                            Vector2::new(page_bounds.maxs[0] - 24.0, y1),
                        );
                        let snippet = if line_lower.contains(&q_lower) {
                            build_search_snippet(line, &q_lower)
                        } else {
                            build_search_snippet(&line_norm, &q_effective)
                        };
                        vision_matches.push(TextSearchMatch {
                            stroke_key: None,
                            page: entry.page,
                            bounds: line_bounds,
                            snippet,
                        });
                    }
                }
            }
        }
        for vm in vision_matches {
            let duplicate = matches
                .iter()
                .any(|m| m.page == vm.page && m.bounds.intersects(&vm.bounds));
            if !duplicate {
                matches.push(vm);
            }
        }

        matches.sort_by(|a, b| {
            a.page
                .cmp(&b.page)
                .then_with(|| a.bounds.mins[1].total_cmp(&b.bounds.mins[1]))
                .then_with(|| a.bounds.mins[0].total_cmp(&b.bounds.mins[0]))
        });
        matches
    }

    /// Centers the camera viewport on `bounds`.
    pub fn focus_bounds(&mut self, bounds: Aabb, parent_size: Option<Vector2>) -> WidgetFlags {
        let zoom = self.camera.total_zoom();
        let view_size = parent_size.unwrap_or_else(|| self.camera.size());
        let offset = bounds.center() * zoom - view_size * 0.5;
        let widget_flags = if self.document.config.layout == Layout::SemiInfinite {
            self.camera_set_offset(offset)
        } else {
            self.camera_set_offset_expand(offset)
        };
        widget_flags | self.update_rendering_current_viewport()
    }

    /// Inserts a Markdown/LaTeX summary/TOC stroke at the beginning (page 1, shifting existing
    /// content down) or as a new page at the end of the written document.
    pub fn insert_summary_page(
        &mut self,
        markdown_text: &str,
        at_beginning: bool,
    ) -> anyhow::Result<WidgetFlags> {
        use crate::strokes::Content;
        use crate::strokes::textstroke::TextStroke;
        use rnote_compose::shapes::Shapeable;

        let content = markdown_text.trim();
        if content.is_empty() {
            anyhow::bail!("Summary text must not be empty");
        }

        let format_w = self.document.config.format.width().max(200.0);
        let format_h = self.document.config.format.height().max(200.0);
        let margin = 48.0;
        let max_width = (format_w - 2.0 * margin).max(200.0);

        let mut style = TextStyle::default();
        style.font_size = 16.0;
        style.markdown_enabled = true;
        style.set_max_width(Some(max_width));
        let bg = self.document.config.background.color;
        let bg_luma = 0.2126 * bg.r + 0.7152 * bg.g + 0.0722 * bg.b;
        style.color = if bg_luma < 0.45 {
            Color::WHITE
        } else {
            Color::BLACK
        };

        let mut probe = TextStroke::new(content.to_string(), Vector2::ZERO, style.clone());
        probe.update_geometry();
        let text_h = probe.bounds().extents()[1];
        let pages_needed = ((text_h + 2.0 * margin) / format_h).ceil().max(1.0) as usize;

        let mut widget_flags = WidgetFlags::default();

        if at_beginning {
            let shift_y = pages_needed as f64 * format_h;
            let all_keys = self.store.stroke_keys_unordered();
            let existing_min_y = self
                .store
                .bounds_for_strokes(&all_keys)
                .map(|b| b.mins[1]);
            let insert_origin = if self.document.config.layout == Layout::Infinite
                && existing_min_y.is_some_and(|min_y| min_y < 0.0)
            {
                let min_y = existing_min_y.unwrap_or(0.0);
                Vector2::new(self.document.x + margin, min_y - shift_y + margin)
            } else {
                if !all_keys.is_empty() {
                    self.store
                        .translate_strokes(&all_keys, Vector2::new(0.0, shift_y));
                    self.store
                        .translate_strokes_images(&all_keys, Vector2::new(0.0, shift_y));
                    self.store.update_geometry_for_strokes(&all_keys);
                    widget_flags |= self.current_pen_update_state();
                }
                if self.document.config.layout == Layout::FixedSize {
                    let add_count = if all_keys.is_empty() {
                        pages_needed.saturating_sub(1)
                    } else {
                        pages_needed
                    };
                    for _ in 0..add_count {
                        self.document.add_page_fixed_size();
                    }
                }
                Vector2::new(margin, margin)
            };
            for bookmark in &mut self.document.bookmarks {
                bookmark.page += pages_needed;
            }
            for entry in &mut self.document.vision_search_index {
                entry.page += pages_needed;
            }
            let stroke = TextStroke::new(content.to_string(), insert_origin, style);
            let key = self.store.insert_stroke(Stroke::TextStroke(stroke), None);
            self.store.update_geometry_for_stroke(key);
            widget_flags |= self.doc_resize_autoexpand();
            widget_flags |= self.record(Instant::now());
            widget_flags |= self.go_to_page(1, None);
        } else {
            let rendered_keys = self.store.stroke_keys_as_rendered();
            let insert_y = if let Some(bounds) = self.store.bounds_for_strokes(&rendered_keys) {
                (bounds.maxs[1].max(0.0) / format_h).ceil() * format_h
            } else {
                0.0
            };
            if self.document.config.layout == Layout::FixedSize {
                let target_h = insert_y + pages_needed as f64 * format_h;
                while self.document.height + 1.0 < target_h {
                    if !self.document.add_page_fixed_size() {
                        break;
                    }
                }
            }
            let stroke = TextStroke::new(
                content.to_string(),
                Vector2::new(margin, insert_y + margin),
                style,
            );
            let key = self.store.insert_stroke(Stroke::TextStroke(stroke), None);
            self.store.update_geometry_for_stroke(key);
            let stroke_bounds = self
                .store
                .get_stroke_ref(key)
                .map(|s| s.bounds())
                .unwrap_or_else(|| Aabb::new(Vector2::new(0.0, insert_y), Vector2::new(format_w, insert_y + format_h)));
            widget_flags |= self.doc_resize_autoexpand();
            widget_flags |= self.record(Instant::now());
            widget_flags |= self.focus_bounds(stroke_bounds, None);
        }

        widget_flags |= self.update_rendering_current_viewport();
        widget_flags.store_modified = true;
        widget_flags.redraw = true;
        widget_flags.resize = true;
        widget_flags.refresh_ui = true;
        Ok(widget_flags)
    }

    /// Inserts a rendered Markdown/LaTeX `TextStroke` at `origin` with contrast-matched ink color
    /// and selects it so the user can move or resize it immediately.
    pub fn insert_markdown_text_at(
        &mut self,
        markdown_text: &str,
        origin: Vector2,
        max_width: Option<f64>,
    ) -> anyhow::Result<WidgetFlags> {
        use crate::strokes::Content;
        use crate::strokes::textstroke::TextStroke;

        let content = markdown_text.trim();
        if content.is_empty() {
            anyhow::bail!("Markdown/LaTeX text must not be empty");
        }

        let format_w = self.document.config.format.width().max(200.0);
        let max_w = max_width
            .unwrap_or((format_w - 96.0).max(200.0))
            .max(180.0);

        let mut style = TextStyle::default();
        style.font_size = 16.0;
        style.markdown_enabled = true;
        style.set_max_width(Some(max_w));
        let bg = self.document.config.background.color;
        let bg_luma = 0.2126 * bg.r + 0.7152 * bg.g + 0.0722 * bg.b;
        style.color = if bg_luma < 0.45 {
            Color::WHITE
        } else {
            Color::BLACK
        };

        let mut stroke = TextStroke::new(content.to_string(), origin, style);
        stroke.update_geometry();
        let key = self.store.insert_stroke(Stroke::TextStroke(stroke), None);
        self.store.update_geometry_for_stroke(key);

        let prev_sel = self.store.selection_keys_unordered();
        if !prev_sel.is_empty() {
            self.store.set_selected_keys(&prev_sel, false);
        }
        self.store.set_selected(key, true);

        let mut widget_flags = self.doc_resize_autoexpand()
            | self.current_pen_update_state()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport();
        widget_flags.store_modified = true;
        widget_flags.redraw = true;
        widget_flags.resize = true;
        widget_flags.refresh_ui = true;
        Ok(widget_flags)
    }

    fn stroke_keys_on_page(&self, page_bounds: Aabb) -> Vec<StrokeKey> {
        use rnote_compose::shapes::Shapeable;
        self.store
            .keys_sorted_chrono_intersecting_bounds(page_bounds)
            .into_iter()
            .filter(|&k| {
                !self.store.trashed(k).unwrap_or(false)
                    && self.store.get_stroke_ref(k).is_some_and(|s| {
                        let c = s.bounds().center();
                        c[1] >= page_bounds.mins[1]
                            && c[1] < page_bounds.maxs[1]
                            && c[0] >= page_bounds.mins[0] - 1.0
                            && c[0] < page_bounds.maxs[0] + 1.0
                    })
            })
            .collect()
    }

    fn stroke_keys_in_column_from_y_downward(&self, page_bounds: Aabb) -> Vec<StrokeKey> {
        use rnote_compose::shapes::Shapeable;
        let eps = 1.0;
        self.store
            .stroke_keys_unordered()
            .into_iter()
            .filter(|&k| {
                self.store.get_stroke_ref(k).is_some_and(|s| {
                    let c = s.bounds().center();
                    c[0] >= page_bounds.mins[0] - eps
                        && c[0] <= page_bounds.maxs[0] + eps
                        && c[1] >= page_bounds.maxs[1]
                })
            })
            .collect()
    }

    /// Inserts a blank page after `page_num` (1-based) by shifting subsequent content down.
    pub fn insert_blank_page_after(&mut self, page_num: usize) -> WidgetFlags {
        let pages = self.navigation_pages_bounds();
        let Some(&page_bounds) = page_num.checked_sub(1).and_then(|i| pages.get(i)) else {
            return WidgetFlags::default();
        };
        let format_h = self.document.config.format.height().max(1.0);
        let shift_keys = self.stroke_keys_in_column_from_y_downward(page_bounds);
        if self.document.config.layout != Layout::FixedSize && shift_keys.is_empty() {
            return WidgetFlags::default();
        }
        if !shift_keys.is_empty() {
            let offset = Vector2::new(0.0, format_h);
            self.store.translate_strokes(&shift_keys, offset);
            self.store.translate_strokes_images(&shift_keys, offset);
            self.store.update_geometry_for_strokes(&shift_keys);
        }
        if self.document.config.layout == Layout::FixedSize {
            self.document.add_page_fixed_size();
        }
        if self.document.config.layout != Layout::SemiInfinite {
            for bm in &mut self.document.bookmarks {
                if bm.page > page_num {
                    bm.page += 1;
                }
            }
            for entry in &mut self.document.vision_search_index {
                if entry.page > page_num {
                    entry.page += 1;
                }
            }
        }
        let mut wf = self.doc_resize_autoexpand()
            | self.current_pen_update_state()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport();
        wf.store_modified = true;
        wf.redraw = true;
        wf.resize = true;
        wf.refresh_ui = true;
        wf
    }

    /// Duplicates `page_num` (1-based) directly below itself and shifts later pages down.
    pub fn duplicate_page(&mut self, page_num: usize) -> WidgetFlags {
        use rnote_compose::Transformable;

        let pages = self.navigation_pages_bounds();
        let Some(&page_bounds) = page_num.checked_sub(1).and_then(|i| pages.get(i)) else {
            return WidgetFlags::default();
        };
        let format_h = self.document.config.format.height().max(1.0);
        let source_keys = self.stroke_keys_on_page(page_bounds);
        let source_content = self.store.fetch_stroke_content(&source_keys);

        let shift_keys = self.stroke_keys_in_column_from_y_downward(page_bounds);
        let offset = Vector2::new(0.0, format_h);
        if !shift_keys.is_empty() {
            self.store.translate_strokes(&shift_keys, offset);
            self.store.translate_strokes_images(&shift_keys, offset);
            self.store.update_geometry_for_strokes(&shift_keys);
        }

        for ls in source_content.strokes {
            let mut cloned = (*ls.stroke).clone();
            cloned.translate(offset);
            let k = self.store.insert_stroke(cloned, Some(ls.layer));
            self.store.update_geometry_for_stroke(k);
        }

        if self.document.config.layout == Layout::FixedSize {
            self.document.add_page_fixed_size();
        }
        for bm in &mut self.document.bookmarks {
            if bm.page > page_num {
                bm.page += 1;
            }
        }
        for entry in &mut self.document.vision_search_index {
            if entry.page > page_num {
                entry.page += 1;
            }
        }
        let mut wf = self.doc_resize_autoexpand()
            | self.current_pen_update_state()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport();
        wf.store_modified = true;
        wf.redraw = true;
        wf.resize = true;
        wf.refresh_ui = true;
        wf
    }

    /// Moves `page_num` (1-based) by `delta` (`-1` or `+1`) by swapping page contents.
    pub fn move_page(&mut self, page_num: usize, delta: isize) -> WidgetFlags {
        let pages = self.navigation_pages_bounds();
        let target_isize = page_num as isize + delta;
        if page_num == 0 || target_isize < 1 || target_isize as usize > pages.len() || delta == 0 {
            return WidgetFlags::default();
        }
        let target_page = target_isize as usize;
        let src_bounds = pages[page_num - 1];
        let dst_bounds = pages[target_page - 1];
        let src_keys = self.stroke_keys_on_page(src_bounds);
        let dst_keys = self.stroke_keys_on_page(dst_bounds);
        let to_dst = dst_bounds.mins - src_bounds.mins;
        let to_src = src_bounds.mins - dst_bounds.mins;

        if !src_keys.is_empty() {
            self.store.translate_strokes(&src_keys, to_dst);
            self.store.translate_strokes_images(&src_keys, to_dst);
            self.store.update_geometry_for_strokes(&src_keys);
        }
        if !dst_keys.is_empty() {
            self.store.translate_strokes(&dst_keys, to_src);
            self.store.translate_strokes_images(&dst_keys, to_src);
            self.store.update_geometry_for_strokes(&dst_keys);
        }

        for bm in &mut self.document.bookmarks {
            if bm.page == page_num {
                bm.page = target_page;
            } else if bm.page == target_page {
                bm.page = page_num;
            }
        }
        self.document.bookmarks.sort_by_key(|b| b.page);

        for entry in &mut self.document.vision_search_index {
            if entry.page == page_num {
                entry.page = target_page;
            } else if entry.page == target_page {
                entry.page = page_num;
            }
        }
        self.document.vision_search_index.sort_by_key(|e| e.page);

        let mut wf = self.doc_resize_autoexpand()
            | self.current_pen_update_state()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport();
        wf.store_modified = true;
        wf.redraw = true;
        wf.resize = true;
        wf.refresh_ui = true;
        wf
    }

    /// Deletes `page_num` (1-based) if the document has more than one page, shifting later pages up.
    pub fn delete_page(&mut self, page_num: usize) -> WidgetFlags {
        let pages = self.navigation_pages_bounds();
        if pages.len() <= 1 {
            return WidgetFlags::default();
        }
        let Some(&page_bounds) = page_num.checked_sub(1).and_then(|i| pages.get(i)) else {
            return WidgetFlags::default();
        };
        let format_h = self.document.config.format.height().max(1.0);
        let to_trash = self.stroke_keys_on_page(page_bounds);
        if !to_trash.is_empty() {
            self.store.set_trashed_keys(&to_trash, true);
        }
        let shift_keys = self.stroke_keys_in_column_from_y_downward(page_bounds);
        if !shift_keys.is_empty() {
            let offset = Vector2::new(0.0, -format_h);
            self.store.translate_strokes(&shift_keys, offset);
            self.store.translate_strokes_images(&shift_keys, offset);
            self.store.update_geometry_for_strokes(&shift_keys);
        }
        if self.document.config.layout == Layout::FixedSize {
            self.document.remove_page_fixed_size();
        }
        self.document.bookmarks.retain(|b| b.page != page_num);
        for bm in &mut self.document.bookmarks {
            if bm.page > page_num {
                bm.page -= 1;
            }
        }
        self.document
            .vision_search_index
            .retain(|e| e.page != page_num);
        for entry in &mut self.document.vision_search_index {
            if entry.page > page_num {
                entry.page -= 1;
            }
        }
        let mut wf = self.doc_resize_autoexpand()
            | self.current_pen_update_state()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport();
        wf.store_modified = true;
        wf.redraw = true;
        wf.resize = true;
        wf.refresh_ui = true;
        wf
    }

    /// Converts plain `text` into handwritten `BrushStroke` paths at `origin` and selects them.
    /// When `color_override` / `width_override` are `None`, inherits the user's active brush settings.
    #[allow(clippy::too_many_arguments)]
    pub fn insert_handwriting_text(
        &mut self,
        text: &str,
        origin: Vector2,
        font_size: f64,
        max_width: Option<f64>,
        handwriting_style: crate::handwriting::HandwritingStyle,
        custom_font: Option<&crate::handwriting::CustomHandwritingFont>,
        color_override: Option<Color>,
        width_override: Option<f64>,
    ) -> anyhow::Result<WidgetFlags> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Handwriting text must not be empty");
        }
        let (mut brush_style, layer) = {
            let cfg = self.config.read();
            (
                cfg.pens_config.brush_config.style_for_current_options(),
                cfg.pens_config.brush_config.layer_for_current_options(),
            )
        };
        if let Some(color) = color_override {
            brush_style.set_stroke_color(color);
        }
        if let Some(w) = width_override {
            brush_style.set_stroke_width(w.clamp(0.2, 50.0));
        }

        let format_w = self.document.config.format.width().max(200.0);
        let wrap_w = max_width
            .unwrap_or((format_w - 96.0).max(200.0))
            .max(160.0);
        let strokes = crate::handwriting::generate_handwriting_strokes(
            trimmed,
            origin,
            font_size,
            wrap_w,
            handwriting_style,
            custom_font,
            brush_style,
        );
        if strokes.is_empty() {
            anyhow::bail!("No handwriting strokes generated from text");
        }

        let prev_sel = self.store.selection_keys_unordered();
        if !prev_sel.is_empty() {
            self.store.set_selected_keys(&prev_sel, false);
        }
        for s in strokes {
            let key = self.store.insert_stroke(s, Some(layer));
            self.store.update_geometry_for_stroke(key);
            self.store.set_selected(key, true);
        }

        let mut wf = self.doc_resize_autoexpand()
            | self.current_pen_update_state()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport();
        wf.store_modified = true;
        wf.redraw = true;
        wf.resize = true;
        wf.refresh_ui = true;
        Ok(wf)
    }

    /// Converts the currently edited Typewriter `TextStroke` (or all currently selected
    /// `TextStroke`s) in-place into handwritten `BrushStroke`s, trashing the original text strokes.
    pub fn convert_active_text_to_handwriting(
        &mut self,
        handwriting_style: crate::handwriting::HandwritingStyle,
        custom_font: Option<&crate::handwriting::CustomHandwritingFont>,
        use_active_brush_style: bool,
    ) -> anyhow::Result<WidgetFlags> {
        use rnote_compose::shapes::Shapeable;

        let active_tw_key = if let Pen::Typewriter(tw) = self.penholder.current_pen_ref() {
            tw.active_stroke_key()
        } else {
            None
        };

        let target_keys: Vec<StrokeKey> = if let Some(key) = active_tw_key {
            vec![key]
        } else {
            self.store
                .selection_keys_unordered()
                .into_iter()
                .filter(|&k| matches!(self.store.get_stroke_ref(k), Some(Stroke::TextStroke(_))))
                .collect()
        };

        if target_keys.is_empty() {
            anyhow::bail!("Bitte zuerst ein Textfeld bearbeiten oder einen Text auswählen.");
        }

        let (base_brush_style, layer) = {
            let cfg = self.config.read();
            (
                cfg.pens_config.brush_config.style_for_current_options(),
                cfg.pens_config.brush_config.layer_for_current_options(),
            )
        };
        let format_w = self.document.config.format.width().max(200.0);

        // Validate and generate all handwriting strokes before mutating any Typewriter or Store state.
        let mut prepared: Vec<(StrokeKey, Vec<Stroke>)> = Vec::new();
        for key in target_keys {
            let Some(Stroke::TextStroke(ts)) = self.store.get_stroke_ref(key) else {
                continue;
            };
            let trimmed = ts.text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let text = trimmed.to_string();
            let origin = ts.bounds().mins;
            let hw_font_size = (ts.text_style.font_size * 1.45).clamp(16.0, 96.0);
            let wrap_w = ts
                .text_style
                .max_width()
                .unwrap_or((format_w - origin[0] - 48.0).max(200.0))
                .max(120.0);
            let text_color = ts.text_style.color;

            let mut brush_style = base_brush_style.clone();
            if !use_active_brush_style {
                brush_style.set_stroke_color(text_color);
                brush_style.set_stroke_width((hw_font_size * 0.08).clamp(1.4, 5.0));
            }

            let strokes = crate::handwriting::generate_handwriting_strokes(
                &text,
                origin,
                hw_font_size,
                wrap_w,
                handwriting_style,
                custom_font,
                brush_style,
            );
            if !strokes.is_empty() {
                prepared.push((key, strokes));
            }
        }

        if prepared.is_empty() {
            anyhow::bail!("Der Text ist leer oder enthält keine darstellbaren Zeichen.");
        }

        if active_tw_key.is_some()
            && let Pen::Typewriter(tw) = self.penholder.current_pen_mut()
        {
            tw.take_active_stroke_key(&mut self.store, &self.camera);
        }

        let mut inserted_keys = Vec::new();
        for (old_key, strokes) in prepared {
            self.store.set_trashed_keys(&[old_key], true);
            for s in strokes {
                let new_key = self.store.insert_stroke(s, Some(layer));
                self.store.update_geometry_for_stroke(new_key);
                inserted_keys.push(new_key);
            }
        }

        let mut wf = self.change_pen_style(PenStyle::Selector);
        let prev_sel = self.store.selection_keys_unordered();
        if !prev_sel.is_empty() {
            self.store.set_selected_keys(&prev_sel, false);
        }
        self.store.set_selected_keys(&inserted_keys, true);

        wf |= self.doc_resize_autoexpand()
            | self.current_pen_update_state()
            | self.record(Instant::now())
            | self.update_rendering_current_viewport();
        if active_tw_key.is_some() {
            wf.enable_text_input = Some(false);
        }
        wf.store_modified = true;
        wf.redraw = true;
        wf.resize = true;
        wf.refresh_ui = true;
        Ok(wf)
    }
}

#[cfg(test)]
mod navigation_bookmarks_tests {
    use super::*;
    use crate::strokes::TextStroke;
    use rnote_compose::shapes::Shapeable;

    #[test]
    fn bookmarks_upsert_sort_remove_and_serde_default() {
        let mut engine = Engine::default();
        let _ = engine.set_bookmark(4, "  Klausur  ".to_string(), Some("#e01b24".to_string()));
        let _ = engine.set_bookmark(2, "Grundlagen".to_string(), None);
        let _ = engine.set_bookmark(4, "Klausurthemen".to_string(), Some("#3584e4".to_string()));

        assert_eq!(engine.bookmarks().len(), 2);
        assert_eq!(engine.bookmarks()[0].page, 2);
        assert_eq!(engine.bookmarks()[0].title, "Grundlagen");
        assert_eq!(engine.bookmarks()[1].page, 4);
        assert_eq!(engine.bookmarks()[1].title, "Klausurthemen");
        assert_eq!(engine.bookmarks()[1].color.as_deref(), Some("#3584e4"));

        let _ = engine.remove_bookmark(2);
        assert_eq!(engine.bookmarks().len(), 1);
        assert_eq!(engine.bookmarks()[0].page, 4);

        let val = ijson::to_value(&engine.document).expect("serialize doc");
        let parsed: Document = ijson::from_value(&val).expect("deserialize doc");
        assert_eq!(parsed.bookmarks, engine.document.bookmarks);

        // Ensure old docs without `bookmarks` deserialize cleanly with default empty Vec.
        let mut obj = val.as_object().expect("doc object").clone();
        obj.remove("bookmarks");
        let parsed_legacy: Document =
            ijson::from_value(&ijson::IValue::from(obj)).expect("deserialize legacy doc");
        assert!(parsed_legacy.bookmarks.is_empty());
    }

    #[test]
    fn search_text_detailed_finds_sorted_matches_across_pages() {
        let mut engine = Engine::default();
        engine.document.config.layout = Layout::FixedSize;
        let format_h = engine.document.config.format.height();
        engine.document.height = format_h * 3.0;

        let t_p3 = TextStroke::new(
            "Der Satz des Pythagoras beschreibt Dreiecke.".to_string(),
            Vector2::new(50.0, format_h * 2.0 + 100.0),
            TextStyle::default(),
        );
        let t_p1 = TextStroke::new(
            "Intro zu PYTHAGORAS und Trigonometrie".to_string(),
            Vector2::new(50.0, 80.0),
            TextStyle::default(),
        );
        let k3 = engine.store.insert_stroke(Stroke::TextStroke(t_p3), None);
        let k1 = engine.store.insert_stroke(Stroke::TextStroke(t_p1), None);
        engine.store.update_geometry_for_stroke(k3);
        engine.store.update_geometry_for_stroke(k1);

        let matches = engine.search_text_detailed("pythagoras");
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].page, 1);
        assert_eq!(matches[1].page, 3);
        assert!(matches[0].snippet.to_lowercase().contains("pythagoras"));
    }

    #[test]
    fn insert_summary_page_at_beginning_and_end() {
        let mut engine = Engine::default();
        engine.document.config.layout = Layout::FixedSize;
        let format_h = engine.document.config.format.height();

        let existing = TextStroke::new(
            "Bestehender Inhalt auf Seite 1".to_string(),
            Vector2::new(60.0, 120.0),
            TextStyle::default(),
        );
        let existing_key = engine.store.insert_stroke(Stroke::TextStroke(existing), None);
        engine.store.update_geometry_for_stroke(existing_key);
        let _ = engine.set_bookmark(1, "Alte Seite 1".to_string(), None);

        let flags_front = engine
            .insert_summary_page("# Inhaltsverzeichnis\n\n- Punkt A\n- Punkt B", true)
            .expect("insert front");
        assert!(flags_front.store_modified);

        // Existing stroke and bookmark shifted down by 1 page.
        let shifted_bounds = engine
            .store
            .get_stroke_ref(existing_key)
            .expect("existing stroke")
            .bounds();
        assert!((shifted_bounds.mins[1] - (120.0 + format_h)).abs() < 1e-3);
        assert_eq!(engine.bookmarks()[0].page, 2);

        let flags_end = engine
            .insert_summary_page("## Anhang\n\nAbschlussnotiz", false)
            .expect("insert end");
        assert!(flags_end.store_modified);
        let appendix = engine.search_text_detailed("Abschlussnotiz");
        assert_eq!(appendix.len(), 1);
        assert_eq!(appendix[0].page, 3);
    }

    #[test]
    fn search_text_detailed_matches_markdown_and_pdf_extracted_text() {
        use crate::strokes::{BitmapImage, VectorImage};

        let mut engine = Engine::default();
        engine.document.config.layout = Layout::FixedSize;
        let format_h = engine.document.config.format.height();
        engine.document.height = format_h * 3.0;

        let md = TextStroke::new(
            "**Satz** des *Pythagoras* und $a^2+b^2=c^2$".to_string(),
            Vector2::new(50.0, 80.0),
            TextStyle::default(),
        );
        let k_md = engine.store.insert_stroke(Stroke::TextStroke(md), None);
        engine.store.update_geometry_for_stroke(k_md);

        let mut vi = VectorImage::default();
        vi.rectangle = rnote_compose::shapes::Rectangle::from_half_extents(
            Vector2::new(300.0, format_h + 200.0),
            Vector2::new(200.0, 200.0),
        );
        vi.extracted_text = Some("Vorlesung Lineare Algebra: Eigenwerte und Matrix".to_string());
        let k_vi = engine.store.insert_stroke(Stroke::VectorImage(vi), None);
        engine.store.update_geometry_for_stroke(k_vi);

        let mut bi = BitmapImage::default();
        bi.rectangle = rnote_compose::shapes::Rectangle::from_half_extents(
            Vector2::new(300.0, format_h * 2.0 + 200.0),
            Vector2::new(200.0, 200.0),
        );
        bi.extracted_text = Some("Klausurhinweis: Matrix Inverse berechnen".to_string());
        let k_bi = engine.store.insert_stroke(Stroke::BitmapImage(bi), None);
        engine.store.update_geometry_for_stroke(k_bi);

        let md_hits = engine.search_text_detailed("satz des pythagoras");
        assert_eq!(md_hits.len(), 1);
        assert_eq!(md_hits[0].page, 1);

        let pdf_hits = engine.search_text_detailed("matrix");
        assert_eq!(pdf_hits.len(), 2);
        assert_eq!(pdf_hits[0].page, 2);
        assert_eq!(pdf_hits[1].page, 3);
    }

    #[test]
    fn search_text_detailed_multiline_and_bbox_word_highlights() {
        use crate::engine::import::ExtractedWord;
        use crate::strokes::BitmapImage;

        let mut engine = Engine::default();
        engine.document.config.layout = Layout::FixedSize;

        let multiline = TextStroke::new(
            "Erste Zeile mit Integral\nZweite Zeile ohne Treffer\nDritte Zeile: Integral gelöst"
                .to_string(),
            Vector2::new(50.0, 50.0),
            TextStyle::default(),
        );
        let k_text = engine
            .store
            .insert_stroke(Stroke::TextStroke(multiline), None);
        engine.store.update_geometry_for_stroke(k_text);

        let text_hits = engine.search_text_detailed("integral");
        assert_eq!(text_hits.len(), 2);
        assert!(text_hits[1].bounds.mins[1] > text_hits[0].bounds.mins[1]);

        let mut bi = BitmapImage::default();
        bi.rectangle = rnote_compose::shapes::Rectangle::from_half_extents(
            Vector2::new(400.0, 600.0),
            Vector2::new(300.0, 400.0),
        );
        bi.extracted_text = Some("Definition der Eigenwerte und Basisvektoren".to_string());
        bi.extracted_words = vec![
            ExtractedWord {
                text: "Definition".to_string(),
                norm_bounds: [0.1, 0.1, 0.25, 0.14],
            },
            ExtractedWord {
                text: "der".to_string(),
                norm_bounds: [0.27, 0.1, 0.33, 0.14],
            },
            ExtractedWord {
                text: "Eigenwerte".to_string(),
                norm_bounds: [0.35, 0.1, 0.55, 0.14],
            },
            ExtractedWord {
                text: "und".to_string(),
                norm_bounds: [0.57, 0.1, 0.63, 0.14],
            },
            ExtractedWord {
                text: "Basisvektoren".to_string(),
                norm_bounds: [0.65, 0.1, 0.85, 0.14],
            },
        ];
        let k_bi = engine.store.insert_stroke(Stroke::BitmapImage(bi), None);
        engine.store.update_geometry_for_stroke(k_bi);

        let phrase_hits = engine.search_text_detailed("der eigenwerte");
        assert_eq!(phrase_hits.len(), 1);
        // Word bounds cover only columns 0.27..0.55 (not full page width).
        assert!(phrase_hits[0].bounds.extents()[0] < 300.0);
    }

    #[test]
    fn build_search_snippet_handles_unicode_case_length_changes() {
        let s1 = build_search_snippet("GROẞÜBUNG im Sommer", "übung");
        assert!(s1.contains("ÜBUNG"));
        let s2 = build_search_snippet("İİa", "a");
        assert!(s2.contains('a'));
    }

    #[test]
    fn vision_page_index_roundtrip_search_and_dedup() {
        use crate::document::VisionPageIndex;
        use crate::engine::import::ExtractedWord;
        use crate::strokes::VectorImage;

        let mut engine = Engine::default();
        engine.document.config.layout = Layout::FixedSize;
        let format_h = engine.document.config.format.height();
        engine.document.height = format_h * 2.0;

        let mut vi = VectorImage::default();
        vi.rectangle = rnote_compose::shapes::Rectangle::from_half_extents(
            Vector2::new(300.0, 200.0),
            Vector2::new(200.0, 200.0),
        );
        let k_vi = engine.store.insert_stroke(Stroke::VectorImage(vi), None);
        engine.store.update_geometry_for_stroke(k_vi);

        let todo = engine.unindexed_vision_pages();
        assert_eq!(todo.len(), 1);
        let (page_num, _render_idx, hash) = todo[0];
        assert_eq!(page_num, 1);

        let _ = engine.set_vision_page_index(VisionPageIndex {
            page: page_num,
            text: "Handschrift Integralrechnung".to_string(),
            words: vec![
                ExtractedWord {
                    text: "Handschrift".to_string(),
                    norm_bounds: [0.1, 0.2, 0.4, 0.25],
                },
                ExtractedWord {
                    text: "Integralrechnung".to_string(),
                    norm_bounds: [0.42, 0.2, 0.8, 0.25],
                },
            ],
            content_hash: hash,
        });

        assert!(engine.unindexed_vision_pages().is_empty());
        let hits = engine.search_text_detailed("integralrechnung");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].page, 1);
        assert!(hits[0].stroke_key.is_none());

        let val = ijson::to_value(&engine.document).expect("serialize doc");
        let parsed: Document = ijson::from_value(&val).expect("deserialize doc");
        assert_eq!(parsed.vision_search_index.len(), 1);
    }

    #[test]
    fn insert_markdown_text_at_selects_and_inserts_stroke() {
        let mut engine = Engine::default();
        let wf = engine
            .insert_markdown_text_at("$$E = mc^2$$", Vector2::new(80.0, 120.0), Some(300.0))
            .expect("insert markdown");
        assert!(wf.store_modified);
        assert_eq!(engine.store.n_strokes(), 1);
        assert_eq!(engine.store.selection_keys_unordered().len(), 1);
    }

    #[test]
    fn page_management_insert_duplicate_move_and_delete() {
        let mut engine = Engine::default();
        engine.document.config.layout = Layout::FixedSize;
        let format_h = engine.document.config.format.height();
        engine.document.height = format_h * 2.0;

        let s1 = TextStroke::new(
            "PageOneMarker".to_string(),
            Vector2::new(60.0, 60.0),
            TextStyle::default(),
        );
        let s2 = TextStroke::new(
            "PageTwoMarker".to_string(),
            Vector2::new(60.0, format_h + 60.0),
            TextStyle::default(),
        );
        let k1 = engine.store.insert_stroke(Stroke::TextStroke(s1), None);
        let k2 = engine.store.insert_stroke(Stroke::TextStroke(s2), None);
        engine.store.update_geometry_for_strokes(&[k1, k2]);
        let _ = engine.set_bookmark(2, "BM2".to_string(), None);

        // Insert blank page after page 1 -> PageTwoMarker moves to page 3, bookmark shifts to 3.
        let _ = engine.insert_blank_page_after(1);
        assert_eq!(engine.navigation_pages_bounds().len(), 3);
        assert_eq!(engine.search_text_detailed("PageTwoMarker")[0].page, 3);
        assert_eq!(engine.bookmarks()[0].page, 3);

        // Move page 3 up to page 2.
        let _ = engine.move_page(3, -1);
        assert_eq!(engine.search_text_detailed("PageTwoMarker")[0].page, 2);
        assert_eq!(engine.bookmarks()[0].page, 2);

        // Duplicate page 1 -> produces 4 pages, PageOneMarker now on pages 1 & 2, PageTwoMarker on page 3.
        let _ = engine.duplicate_page(1);
        assert_eq!(engine.navigation_pages_bounds().len(), 4);
        assert_eq!(engine.search_text_detailed("PageOneMarker").len(), 2);
        assert_eq!(engine.search_text_detailed("PageTwoMarker")[0].page, 3);

        // Delete duplicated page 2 -> back to 3 pages and PageTwoMarker back on page 2.
        let _ = engine.delete_page(2);
        assert_eq!(engine.navigation_pages_bounds().len(), 3);
        assert_eq!(engine.search_text_detailed("PageOneMarker").len(), 1);
        assert_eq!(engine.search_text_detailed("PageTwoMarker")[0].page, 2);
        assert_eq!(engine.bookmarks()[0].page, 2);
    }
}

#[cfg(test)]
mod shape_hitbox_tests {
    use super::*;
    use crate::pens::PenStyle;
    use crate::strokes::ShapeStroke;
    use p2d::math::Vector2;
    use rnote_compose::PenEvent;
    use rnote_compose::penpath::Element;
    use rnote_compose::shapes::Line;
    use rnote_compose::shapes::Shape as ComposeShape;
    use std::collections::HashSet;
    use std::time::Instant;

    #[test]
    fn deserialized_shape_stroke_is_erasable_without_geometry_update() {
        let shape = ComposeShape::Line(Line {
            start: Vector2::new(100.0, 100.0),
            end: Vector2::new(300.0, 100.0),
        });
        let stroke = Stroke::ShapeStroke(ShapeStroke::new(shape, rnote_compose::Style::default()));
        // Serde drops the cached hitboxes.
        let value = ijson::to_value(&stroke).expect("serialize");
        let stroke: Stroke = ijson::from_value(&value).expect("deserialize");

        let mut engine = Engine::default();
        let key = engine.store.insert_stroke(stroke, None);
        let _ = engine.change_pen_style(PenStyle::Eraser);
        let _ = engine.handle_pen_event(
            PenEvent::Down {
                element: Element::new(Vector2::new(200.0, 100.0), 0.5),
                modifier_keys: HashSet::new(),
            },
            None,
            Instant::now(),
        );
        assert!(
            engine.store.trashed(key).unwrap_or(false),
            "reloaded shape stroke was not erased"
        );
    }

    #[test]
    fn sample_color_at_reads_stroke_and_background_colors() {
        use crate::strokes::BitmapImage;
        use rnote_compose::shapes::Rectangle;

        let mut engine = Engine::default();
        engine.document.config.background.color = Color {
            r: 0.95,
            g: 0.90,
            b: 0.80,
            a: 1.0,
        };

        // Empty spot samples background color.
        let bg = engine
            .sample_color_at(Vector2::new(50.0, 50.0))
            .expect("background sample");
        assert!((bg.r - 0.95).abs() < 0.03);
        assert!((bg.g - 0.90).abs() < 0.03);
        assert!((bg.b - 0.80).abs() < 0.03);

        // Solid green BitmapImage (simulates PDF page / drawing).
        let img = image::RgbaImage::from_pixel(40, 40, image::Rgba([30, 200, 70, 255]));
        let mut bi = BitmapImage::from_image(
            Image::from(image::DynamicImage::ImageRgba8(img)),
            Vector2::new(100.0, 100.0),
            crate::strokes::resize::ImageSizeOption::RespectOriginalSize,
        );
        bi.rectangle = Rectangle::from_half_extents(
            Vector2::new(120.0, 120.0),
            Vector2::new(20.0, 20.0),
        );
        let k = engine.store.insert_stroke(Stroke::BitmapImage(bi), None);
        engine.store.update_geometry_for_stroke(k);

        let fg = engine
            .sample_color_at(Vector2::new(120.0, 120.0))
            .expect("foreground sample");
        assert!(fg.g > 0.7 && fg.r < 0.25 && fg.b < 0.4);
    }

    #[test]
    fn export_selection_png_works_for_handwritten_brushstroke() {
        use crate::engine::export::{SelectionExportFormat, SelectionExportPrefs};
        use crate::strokes::BrushStroke;
        use rnote_compose::PenPath;
        use rnote_compose::penpath::Segment;

        let mut engine = Engine::default();
        let path = PenPath::new_w_segments(
            Element::new(Vector2::new(40.0, 40.0), 0.5),
            vec![
                Segment::LineTo {
                    end: Element::new(Vector2::new(120.0, 80.0), 0.5),
                },
                Segment::LineTo {
                    end: Element::new(Vector2::new(160.0, 45.0), 0.5),
                },
            ],
        );
        let k = engine.store.insert_stroke(
            Stroke::BrushStroke(BrushStroke::from_penpath(path, rnote_compose::Style::default())),
            None,
        );
        engine.store.update_geometry_for_stroke(k);
        engine.store.set_selected(k, true);

        let prefs = SelectionExportPrefs {
            export_format: SelectionExportFormat::Png,
            with_background: true,
            with_pattern: true,
            optimize_printing: false,
            bitmap_scalefactor: 1.0,
            jpeg_quality: 90,
            margin: 12.0,
        };
        let rx = engine.export_selection(Some(prefs));
        let bytes = futures::executor::block_on(rx)
            .expect("oneshot ok")
            .expect("export ok")
            .expect("non-empty selection bytes");
        assert!(bytes.starts_with(b"\x89PNG"));

        // Also test at deep notebook coordinates with grid background pattern.
        use crate::document::background::PatternStyle;
        engine.document.config.background.pattern = PatternStyle::Grid;
        let deep_path = PenPath::new_w_segments(
            Element::new(Vector2::new(80.0, 45_000.0), 0.5),
            vec![Segment::LineTo {
                end: Element::new(Vector2::new(260.0, 45_090.0), 0.5),
            }],
        );
        let k_deep = engine.store.insert_stroke(
            Stroke::BrushStroke(BrushStroke::from_penpath(
                deep_path,
                rnote_compose::Style::default(),
            )),
            None,
        );
        engine.store.update_geometry_for_stroke(k_deep);
        engine.store.set_selected(k, false);
        engine.store.set_selected(k_deep, true);

        let rx_deep = engine.export_selection(Some(prefs));
        let deep_bytes = futures::executor::block_on(rx_deep)
            .expect("oneshot ok")
            .expect("deep export ok")
            .expect("non-empty deep selection bytes");
        assert!(deep_bytes.starts_with(b"\x89PNG"));
    }

    #[test]
    fn convert_active_text_to_handwriting_replaces_selected_text() {
        let mut engine = Engine::default();
        let ts = crate::strokes::TextStroke::new(
            "Hallo HypRnote".to_string(),
            Vector2::new(60.0, 80.0),
            TextStyle::default(),
        );
        let text_key = engine.store.insert_stroke(Stroke::TextStroke(ts), None);
        engine.store.update_geometry_for_stroke(text_key);
        engine.store.set_selected(text_key, true);

        let wf = engine
            .convert_active_text_to_handwriting(
                crate::handwriting::HandwritingStyle::Cursive,
                None,
                true,
            )
            .expect("conversion succeeds");

        assert!(wf.store_modified);
        assert_eq!(engine.store.trashed(text_key), Some(true));
        let sel = engine.store.selection_keys_unordered();
        assert!(!sel.is_empty());
        assert!(sel.iter().all(|&k| matches!(
            engine.store.get_stroke_ref(k),
            Some(Stroke::BrushStroke(_))
        )));
    }
}
