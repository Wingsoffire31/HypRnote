// Modules
mod actions;
mod appsettings;
mod imp;

// Imports
use crate::{
    FileType, RnApp, RnCanvas, RnCanvasWrapper, RnMainHeader, RnOverlays, RnSidebar, config,
    dialogs, env,
};
use adw::{prelude::*, subclass::prelude::*};
use core::cell::{Ref, RefMut};
use gettextrs::gettext;
use gtk4::{Application, IconTheme, Widget, gdk, gio, glib, glib::clone};
use p2d::math::Vector2;
use rnote_compose::Color;
use rnote_engine::document::DocumentConfig;
use rnote_engine::engine::{EngineConfig, EngineConfigShared, StrokeContent};
use rnote_engine::ext::GdkRGBAExt;
use rnote_engine::pens::PenMode;
use rnote_engine::pens::PenStyle;
use rnote_engine::pens::pensconfig::brushconfig::BrushStyle;
use rnote_engine::pens::pensconfig::shaperconfig::ShaperStyle;
use rnote_engine::{WidgetFlags, engine::EngineTask};
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;
use tracing::{debug, error};

glib::wrapper! {
    pub(crate) struct RnAppWindow(ObjectSubclass<imp::RnAppWindow>)
        @extends Widget, gtk4::Window, adw::Window, gtk4::ApplicationWindow, adw::ApplicationWindow,
        @implements gio::ActionGroup, gio::ActionMap, gtk4::Accessible, gtk4::Buildable,
                    gtk4::ConstraintTarget, gtk4::Native, gtk4::Root, gtk4::ShortcutManager;
}

impl RnAppWindow {
    const AUTOSAVE_INTERVAL_DEFAULT: u32 = 30;
    const PERIODIC_CONFIGSAVE_INTERVAL: u32 = 10;

    pub(crate) fn new(app: &Application) -> Self {
        glib::Object::builder().property("application", app).build()
    }

    pub(crate) fn engine_config(&self) -> &EngineConfigShared {
        &self.imp().engine_config
    }

    pub(crate) fn document_config_preset_ref(&self) -> Ref<'_, DocumentConfig> {
        self.imp().document_config_preset.borrow()
    }

    pub(crate) fn document_config_preset_mut(&self) -> RefMut<'_, DocumentConfig> {
        self.imp().document_config_preset.borrow_mut()
    }

    #[allow(unused)]
    pub(crate) fn pen_sounds(&self) -> bool {
        self.property::<bool>("pen-sounds")
    }

    #[allow(unused)]
    pub(crate) fn set_pen_sounds(&self, pen_sounds: bool) {
        self.set_property("pen-sounds", pen_sounds.to_value());
    }

    #[allow(unused)]
    pub(crate) fn snap_positions(&self) -> bool {
        self.property::<bool>("snap-positions")
    }

    #[allow(unused)]
    pub(crate) fn set_snap_positions(&self, snap_positions: bool) {
        self.set_property("snap-positions", snap_positions.to_value());
    }

    #[allow(unused)]
    pub(crate) fn pen_style(&self) -> PenStyle {
        PenStyle::from_variant(&self.property::<glib::Variant>("pen-style")).unwrap()
    }

    #[allow(unused)]
    pub(crate) fn set_pen_style(&self, pen_style: PenStyle) {
        self.set_property("pen-style", pen_style.to_variant().to_value());
    }

    /// sets the pen style on the appwindow only if the penmode does
    /// not hold a lock
    pub(crate) fn set_pen_style_with_lock(&self, pen_style: PenStyle) {
        if let Some(canvas) = self.active_tab_canvas() {
            let current_penstyle = canvas.engine_ref().current_pen_style_w_override();
            let current_penmode = canvas.engine_ref().penholder.pen_mode_state().pen_mode();

            let locked = self.lock_pen_state(current_penmode);
            if current_penstyle != pen_style {
                if locked {
                    self.overlays().dispatch_toast_w_button_singleton(
                        &gettext("Tool Locked"),
                        &gettext("Unlock"),
                        clone!(
                            #[weak(rename_to=appwindow)]
                            self,
                            #[weak]
                            canvas,
                            move |_reload_toast| {
                                let current_penmode =
                                    canvas.engine_ref().penholder.pen_mode_state().pen_mode();
                                appwindow.set_lock_pen_state(current_penmode, false);
                                appwindow.refresh_ui();
                            }
                        ),
                        Some(Duration::from_secs(2)),
                        &canvas.imp().locked_tool_toast_singleton,
                    );
                    self.refresh_ui();
                } else {
                    self.overlays().colorpicker().set_eyedropper_active(false);
                    self.set_pen_style(pen_style);
                }
            }
        }
    }

    #[allow(unused)]
    pub(crate) fn autosave(&self) -> bool {
        self.property::<bool>("autosave")
    }

    #[allow(unused)]
    pub(crate) fn set_autosave(&self, autosave: bool) {
        self.set_property("autosave", autosave.to_value());
    }

    #[allow(unused)]
    pub(crate) fn autosave_interval_secs(&self) -> u32 {
        self.property::<u32>("autosave-interval-secs")
    }

    #[allow(unused)]
    pub(crate) fn set_autosave_interval_secs(&self, autosave_interval_secs: u32) {
        self.set_property("autosave-interval-secs", autosave_interval_secs.to_value());
    }

    #[allow(unused)]
    pub(crate) fn righthanded(&self) -> bool {
        self.property::<bool>("righthanded")
    }

    #[allow(unused)]
    pub(crate) fn set_righthanded(&self, righthanded: bool) {
        self.set_property("righthanded", righthanded.to_value());
    }

    #[allow(unused)]
    pub(crate) fn block_pinch_zoom(&self) -> bool {
        self.property::<bool>("block-pinch-zoom")
    }

    #[allow(unused)]
    pub(crate) fn set_block_pinch_zoom(&self, block_pinch_zoom: bool) {
        self.set_property("block-pinch-zoom", block_pinch_zoom.to_value());
    }

    #[allow(unused)]
    pub(crate) fn respect_borders(&self) -> bool {
        self.property::<bool>("respect-borders")
    }

    #[allow(unused)]
    pub(crate) fn set_respect_borders(&self, respect_borders: bool) {
        self.set_property("respect-borders", respect_borders.to_value());
    }

    #[allow(unused)]
    pub(crate) fn touch_drawing(&self) -> bool {
        self.property::<bool>("touch-drawing")
    }

    #[allow(unused)]
    pub(crate) fn set_touch_drawing(&self, touch_drawing: bool) {
        self.set_property("touch-drawing", touch_drawing.to_value());
    }

    #[allow(unused)]
    pub(crate) fn focus_mode(&self) -> bool {
        self.property::<bool>("focus-mode")
    }

    #[allow(unused)]
    pub(crate) fn set_focus_mode(&self, focus_mode: bool) {
        self.set_property("focus-mode", focus_mode.to_value());
    }

    #[allow(unused)]
    pub(crate) fn devel_mode(&self) -> bool {
        self.property::<bool>("devel-mode")
    }

    #[allow(unused)]
    pub(crate) fn set_devel_mode(&self, devel_mode: bool) {
        self.set_property("devel-mode", devel_mode.to_value());
    }

    #[allow(unused)]
    pub(crate) fn visual_debug(&self) -> bool {
        self.property::<bool>("visual-debug")
    }

    #[allow(unused)]
    pub(crate) fn set_visual_debug(&self, visual_debug: bool) {
        self.set_property("visual-debug", visual_debug.to_value());
    }

    #[allow(unused)]
    pub(crate) fn save_in_progress(&self) -> bool {
        self.property::<bool>("save-in-progress")
    }

    #[allow(unused)]
    pub(crate) fn set_save_in_progress(&self, save_in_progress: bool) {
        self.set_property("save-in-progress", save_in_progress.to_value());
    }

    pub(crate) fn lock_pen_state(&self, pen_mode: PenMode) -> bool {
        match pen_mode {
            PenMode::Pen => self.property::<bool>("lock-pen"),
            PenMode::Eraser => self.property::<bool>("lock-eraser"),
        }
    }

    pub(crate) fn set_lock_pen_state(&self, pen_mode: PenMode, lock: bool) {
        match pen_mode {
            PenMode::Pen => self.set_property("lock-pen", lock.to_value()),
            PenMode::Eraser => self.set_property("lock-eraser", lock.to_value()),
        }
    }

    pub(crate) fn app(&self) -> RnApp {
        self.application().unwrap().downcast::<RnApp>().unwrap()
    }

    pub(crate) fn overview(&self) -> adw::TabOverview {
        self.imp().overview.get()
    }

    pub(crate) fn main_header(&self) -> RnMainHeader {
        self.imp().main_header.get()
    }

    pub(crate) fn split_view(&self) -> adw::OverlaySplitView {
        self.imp().split_view.get()
    }

    pub(crate) fn sidebar(&self) -> RnSidebar {
        self.imp().sidebar.get()
    }

    pub(crate) fn overlays(&self) -> RnOverlays {
        self.imp().overlays.get()
    }

    pub(crate) fn ai_chat_panel(&self) -> crate::RnAiChatPanel {
        self.imp().ai_chat_panel.get()
    }

    /// Must be called after application is associated with the window else the init will panic
    pub(crate) fn init(&self, add_initial_tab: bool) {
        let imp = self.imp();

        imp.overlays.get().init(self);
        imp.ai_chat_panel.get().init(self);
        imp.sidebar.get().init(self);
        imp.main_header.get().init(self);

        // actions and settings AFTER widget inits
        self.setup_icon_theme();
        self.setup_actions();
        self.setup_action_accels();

        // Ctrl+Shift+I opens the file import dialog. Use GTK's shortcut
        // manager (instead of an application accelerator or a raw key
        // controller) so it works regardless of focus and keyval case.
        let import_controller = gtk4::ShortcutController::new();
        import_controller.set_propagation_phase(gtk4::PropagationPhase::Capture);
        import_controller.set_scope(gtk4::ShortcutScope::Global);
        for trigger_str in ["<Control><Shift>i", "<Control><Shift>I"] {
            if let Some(import_trigger) = gtk4::ShortcutTrigger::parse_string(trigger_str) {
                let import_action = gtk4::CallbackAction::new(clone!(
                    #[weak(rename_to = window)]
                    self,
                    #[upgrade_or]
                    glib::Propagation::Proceed,
                    move |_, _| {
                        dialogs::import::trigger_import(&window);
                        glib::Propagation::Stop
                    }
                ));
                import_controller
                    .add_shortcut(gtk4::Shortcut::new(Some(import_trigger), Some(import_action)));
            }
        }
        self.add_controller(import_controller);

        // Ctrl+F toggles/focuses the document-wide text search bar.
        let win_shortcuts = gtk4::ShortcutController::new();
        win_shortcuts.set_propagation_phase(gtk4::PropagationPhase::Capture);
        win_shortcuts.set_scope(gtk4::ShortcutScope::Global);
        if let Some(search_trigger) = gtk4::ShortcutTrigger::parse_string("<Control>f") {
            let search_action = gtk4::CallbackAction::new(clone!(
                #[weak(rename_to = window)]
                self,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, _| {
                    window.toggle_search();
                    glib::Propagation::Stop
                }
            ));
            win_shortcuts.add_shortcut(gtk4::Shortcut::new(
                Some(search_trigger),
                Some(search_action),
            ));
        }
        self.add_controller(win_shortcuts);

        self.setup_search();

        // Window-level arrow navigation so Up/Down smoothly scroll and Left/Right
        // jump page-by-page immediately without having to click into the canvas first.
        fn apply_vertical_arrow_step(canvas: &RnCanvas, step: f64, y_limits: Option<(f64, f64)>) {
            let offset = canvas.engine_ref().camera.offset();
            let widget_flags = if let Some((min_y, max_y)) = y_limits {
                let new_y = if step > 0.0 {
                    (offset.y + step).min(max_y.max(offset.y))
                } else {
                    (offset.y + step).max(min_y.min(offset.y))
                };
                canvas
                    .engine_mut()
                    .camera_set_offset(Vector2::new(offset.x, new_y))
            } else {
                canvas
                    .engine_mut()
                    .camera_set_offset_expand(Vector2::new(offset.x, offset.y + step))
            };
            canvas.emit_handle_widget_flags(widget_flags);
        }

        let held_arrow_dir = Rc::new(Cell::new(0_i8));
        let held_arrow_fast = Rc::new(Cell::new(false));
        let arrow_timer_running = Rc::new(Cell::new(false));
        let held_arrow_y_limits: Rc<Cell<Option<(f64, f64)>>> = Rc::new(Cell::new(None));

        let arrow_controller = gtk4::EventControllerKey::new();
        arrow_controller.set_propagation_phase(gtk4::PropagationPhase::Capture);

        arrow_controller.connect_key_pressed(clone!(
            #[weak(rename_to = window)]
            self,
            #[strong]
            held_arrow_dir,
            #[strong]
            held_arrow_fast,
            #[strong]
            arrow_timer_running,
            #[strong]
            held_arrow_y_limits,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, modifiers| {
                if modifiers.contains(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK)
                    && !modifiers.intersects(gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK)
                    && matches!(key, gdk::Key::i | gdk::Key::I)
                {
                    dialogs::import::trigger_import(&window);
                    return glib::Propagation::Stop;
                }
                if key == gdk::Key::Escape && window.overlays().colorpicker().eyedropper_active() {
                    window.overlays().colorpicker().set_eyedropper_active(false);
                    return glib::Propagation::Stop;
                }
                if key == gdk::Key::Escape && window.imp().search_revealer.reveals_child() {
                    window.close_search();
                    return glib::Propagation::Stop;
                }
                if modifiers.intersects(
                    gdk::ModifierType::ALT_MASK
                        | gdk::ModifierType::SUPER_MASK
                        | gdk::ModifierType::SHIFT_MASK,
                ) {
                    return glib::Propagation::Proceed;
                }

                let is_arrow = matches!(
                    key,
                    gdk::Key::Up
                        | gdk::Key::KP_Up
                        | gdk::Key::Down
                        | gdk::Key::KP_Down
                        | gdk::Key::Left
                        | gdk::Key::KP_Left
                        | gdk::Key::Right
                        | gdk::Key::KP_Right
                );
                if !is_arrow {
                    return glib::Propagation::Proceed;
                }

                // Never hijack arrow keys from text inputs, dropdowns, popovers, or dialogs.
                if let Some(focus_widget) = gtk4::prelude::GtkWindowExt::focus(&window)
                    && (focus_widget.is::<gtk4::Editable>()
                        || focus_widget.is::<gtk4::TextView>()
                        || focus_widget.is::<gtk4::DropDown>()
                        || focus_widget.ancestor(gtk4::Editable::static_type()).is_some()
                        || focus_widget.ancestor(gtk4::TextView::static_type()).is_some()
                        || focus_widget.ancestor(gtk4::DropDown::static_type()).is_some()
                        || focus_widget.ancestor(gtk4::Popover::static_type()).is_some()
                        || focus_widget.ancestor(adw::Dialog::static_type()).is_some())
                {
                    return glib::Propagation::Proceed;
                }

                let Some(canvas) = window.active_tab_canvas() else {
                    return glib::Propagation::Proceed;
                };
                if canvas.imp().text_input_enabled.get() {
                    return glib::Propagation::Proceed;
                }

                let ctrl = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
                match key {
                    gdk::Key::Left | gdk::Key::KP_Left => {
                        if ctrl {
                            let step = -canvas.engine_ref().camera.size()[0] * 0.25;
                            let offset = canvas.engine_ref().camera.offset();
                            let new_offset = Vector2::new(offset.x + step, offset.y);
                            let is_semi_infinite = canvas.engine_ref().document.config.layout
                                == rnote_engine::document::Layout::SemiInfinite;
                            let mut widget_flags = if is_semi_infinite {
                                canvas.engine_mut().camera_set_offset(new_offset)
                            } else {
                                canvas.engine_mut().camera_set_offset_expand(new_offset)
                            };
                            widget_flags
                                |= canvas.engine_mut().update_rendering_current_viewport();
                            canvas.emit_handle_widget_flags(widget_flags);
                        } else {
                            let (curr, _) = canvas.engine_ref().current_page_info();
                            if curr > 1 {
                                window.jump_to_page(curr - 1);
                            }
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::Right | gdk::Key::KP_Right => {
                        if ctrl {
                            let step = canvas.engine_ref().camera.size()[0] * 0.25;
                            let offset = canvas.engine_ref().camera.offset();
                            let new_offset = Vector2::new(offset.x + step, offset.y);
                            let is_semi_infinite = canvas.engine_ref().document.config.layout
                                == rnote_engine::document::Layout::SemiInfinite;
                            let mut widget_flags = if is_semi_infinite {
                                canvas.engine_mut().camera_set_offset(new_offset)
                            } else {
                                canvas.engine_mut().camera_set_offset_expand(new_offset)
                            };
                            widget_flags
                                |= canvas.engine_mut().update_rendering_current_viewport();
                            canvas.emit_handle_widget_flags(widget_flags);
                        } else {
                            let (curr, total) = canvas.engine_ref().current_page_info();
                            if curr < total {
                                window.jump_to_page(curr + 1);
                            }
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::Up | gdk::Key::KP_Up | gdk::Key::Down | gdk::Key::KP_Down => {
                        let dir: i8 =
                            if matches!(key, gdk::Key::Up | gdk::Key::KP_Up) { -1 } else { 1 };
                        held_arrow_dir.set(dir);
                        held_arrow_fast.set(ctrl);

                        if !arrow_timer_running.get() {
                            let y_limits =
                                canvas.engine_ref().semi_infinite_vertical_scroll_limits();
                            held_arrow_y_limits.set(y_limits);

                            let step = f64::from(dir) * if ctrl { 72.0 } else { 36.0 };
                            apply_vertical_arrow_step(&canvas, step, y_limits);

                            arrow_timer_running.set(true);
                            glib::timeout_add_local(
                                Duration::from_millis(16),
                                clone!(
                                    #[weak]
                                    window,
                                    #[strong]
                                    held_arrow_dir,
                                    #[strong]
                                    held_arrow_fast,
                                    #[strong]
                                    arrow_timer_running,
                                    #[strong]
                                    held_arrow_y_limits,
                                    #[upgrade_or]
                                    glib::ControlFlow::Break,
                                    move || {
                                        let dir = held_arrow_dir.get();
                                        let Some(canvas) = window.active_tab_canvas() else {
                                            held_arrow_dir.set(0);
                                            held_arrow_y_limits.set(None);
                                            arrow_timer_running.set(false);
                                            return glib::ControlFlow::Break;
                                        };
                                        if dir == 0
                                            || !window.is_active()
                                            || canvas.imp().text_input_enabled.get()
                                        {
                                            held_arrow_dir.set(0);
                                            held_arrow_y_limits.set(None);
                                            arrow_timer_running.set(false);
                                            let widget_flags = canvas
                                                .engine_mut()
                                                .update_rendering_current_viewport();
                                            canvas.emit_handle_widget_flags(widget_flags);
                                            return glib::ControlFlow::Break;
                                        }

                                        let step = f64::from(dir)
                                            * if held_arrow_fast.get() { 84.0 } else { 42.0 };
                                        apply_vertical_arrow_step(
                                            &canvas,
                                            step,
                                            held_arrow_y_limits.get(),
                                        );
                                        glib::ControlFlow::Continue
                                    }
                                ),
                            );
                        }
                        glib::Propagation::Stop
                    }
                    _ => glib::Propagation::Proceed,
                }
            }
        ));

        arrow_controller.connect_key_released(clone!(
            #[strong]
            held_arrow_dir,
            #[strong]
            held_arrow_fast,
            #[strong]
            held_arrow_y_limits,
            move |_, key, _, _| {
                match key {
                    gdk::Key::Up | gdk::Key::KP_Up => {
                        if held_arrow_dir.get() == -1 {
                            held_arrow_dir.set(0);
                            held_arrow_y_limits.set(None);
                        }
                    }
                    gdk::Key::Down | gdk::Key::KP_Down => {
                        if held_arrow_dir.get() == 1 {
                            held_arrow_dir.set(0);
                            held_arrow_y_limits.set(None);
                        }
                    }
                    gdk::Key::Control_L | gdk::Key::Control_R => {
                        held_arrow_fast.set(false);
                    }
                    _ => {}
                }
            }
        ));

        self.connect_is_active_notify(clone!(
            #[strong]
            held_arrow_dir,
            #[strong]
            held_arrow_fast,
            #[strong]
            held_arrow_y_limits,
            move |win| {
                if !win.is_active() {
                    held_arrow_dir.set(0);
                    held_arrow_fast.set(false);
                    held_arrow_y_limits.set(None);
                }
            }
        ));

        self.add_controller(arrow_controller);

        if !self.app().settings_schema_found() {
            // Display an error toast if settings schema could not be found
            self.overlays().dispatch_toast_error(&gettext(
                "Settings schema is not installed. App settings could not be loaded and won't be saved.",
            ));
        } else {
            if let Err(e) = self.setup_settings_binds() {
                error!("Failed to setup settings binds, Err: {e:?}");
            }
            if let Err(e) = self.setup_periodic_save() {
                error!("Failed to setup periodic save, Err: {e:?}");
            }
            if let Err(e) = self.load_settings() {
                error!("Failed to load initial settings, Err: {e:?}");
            }
        }

        // An initial tab (canvas).
        if add_initial_tab {
            self.add_initial_tab();
        }

        // Always show the notebooks workspace sidebar on startup.
        self.sidebar()
            .sidebar_stack()
            .set_visible_child_name("workspacebrowser_page");
        self.split_view().set_show_sidebar(true);
        if let Some(canvas) = self.active_tab_canvas() {
            canvas.grab_focus();
        }

        // Anything that needs to be done right before showing the appwindow

        self.refresh_ui();
    }

    fn setup_icon_theme(&self) {
        // add icon theme resource path because automatic lookup does not work in the devel build.
        let app_icon_theme =
            IconTheme::for_display(&<Self as gtk4::prelude::WidgetExt>::display(self));
        app_icon_theme.add_resource_path((String::from(config::APP_IDPATH) + "icons").as_str());
    }

    /// Called to close the window
    pub(crate) fn close_force(&self) {
        if self.app().settings_schema_found() {
            // Saving all state
            if let Err(e) = self.save_to_settings() {
                error!("Failed to save appwindow to settings, Err: {e:?}");
            }
        }

        // Closing the state tasks channel receiver for all tabs
        for tab in self
            .tabs_snapshot()
            .into_iter()
            .map(|p| p.child().downcast::<RnCanvasWrapper>().unwrap())
        {
            let canvas = tab.canvas();
            if let Err(err) = canvas.discard_draft() {
                error!(
                    "Discarding draft '{}' failed: {err}",
                    canvas.draft_file_name()
                )
            }
            let _ = canvas.engine_mut().set_active(false);
            canvas.engine_ref().engine_tasks_tx().send(EngineTask::Quit);
        }

        self.destroy();
    }

    // Returns true if the flags indicate that any loop that handles the flags should be quit. (usually an async event loop)
    pub(crate) fn handle_widget_flags(&self, widget_flags: WidgetFlags, canvas: &RnCanvas) {
        //debug!("handling widget flags: '{widget_flags:?}'");

        if widget_flags.redraw {
            canvas.queue_draw();
        }
        if widget_flags.resize {
            canvas.queue_resize();
        }
        if widget_flags.refresh_ui {
            self.refresh_ui();
        }
        if widget_flags.store_modified {
            canvas.set_unsaved_changes(true);
            canvas.set_empty(false);
            if self.split_view().shows_sidebar()
                && self.sidebar().sidebar_stack().visible_child_name().as_deref()
                    == Some("pages_page")
                && self.active_tab_canvas().is_some_and(|c| &c == canvas)
            {
                self.sidebar().pages_panel().schedule_refresh();
            }
        }
        if widget_flags.view_modified {
            canvas.queue_allocate();
        }
        if widget_flags.view_modified
            || widget_flags.resize
            || widget_flags.zoomed
            || widget_flags.zoomed_temporarily
        {
            self.refresh_page_indicators(canvas);
        }
        if widget_flags.zoomed_temporarily {
            let total_zoom = canvas.engine_ref().camera.total_zoom();

            self.main_header()
                .canvasmenu()
                .refresh_zoom_reset_label(total_zoom);
            canvas.queue_resize();
        }
        if widget_flags.zoomed {
            let total_zoom = canvas.engine_ref().camera.total_zoom();
            let viewport = canvas.engine_ref().camera.viewport();

            canvas.canvas_layout_manager().update_old_viewport(viewport);
            self.main_header()
                .canvasmenu()
                .refresh_zoom_reset_label(total_zoom);
            canvas.queue_resize();
        }
        if widget_flags.deselect_color_setters {
            self.overlays().colorpicker().deselect_setters();
        }
        if let Some(hide_undo) = widget_flags.hide_undo {
            self.overlays()
                .penpicker()
                .undo_button()
                .set_sensitive(!hide_undo);
        }
        if let Some(hide_redo) = widget_flags.hide_redo {
            self.overlays()
                .penpicker()
                .redo_button()
                .set_sensitive(!hide_redo);
        }
        if let Some(enable_text_input) = widget_flags.enable_text_input {
            canvas.enable_text_input(enable_text_input);
        }
        if let Some((stroke_key, pos)) = widget_flags.open_artifact_editor {
            dialogs::artifact_editor::open_artifact_editor(
                self,
                canvas,
                stroke_key,
                [pos[0] as f64, pos[1] as f64],
            );
        }
    }

    /// Get the active (selected) tab page.
    pub(crate) fn active_tab_page(&self) -> Option<adw::TabPage> {
        self.imp().overlays.tabview().selected_page()
    }

    pub(crate) fn transfer_page(
        &self,
        page: &adw::TabPage,
        other_view: &adw::TabView,
        position: i32,
    ) {
        self.imp()
            .overlays
            .tabview()
            .transfer_page(page, other_view, position);
    }

    pub(crate) fn n_tabs_open(&self) -> usize {
        self.imp().overlays.tabview().pages().n_items() as usize
    }

    /// Returns a vector of all tabs of the current windows
    pub(crate) fn get_all_tabs(&self) -> Vec<RnCanvasWrapper> {
        let n_tabs = self.n_tabs_open();
        let mut tabs = Vec::with_capacity(n_tabs);

        for i in 0..n_tabs {
            let wrapper = self
                .imp()
                .overlays
                .tabview()
                .pages()
                .item(i as u32)
                .unwrap()
                .downcast::<adw::TabPage>()
                .unwrap()
                .child()
                .downcast::<crate::RnCanvasWrapper>()
                .unwrap();
            tabs.push(wrapper);
        }
        tabs
    }

    /// Get the active (selected) tab page child.
    pub(crate) fn jump_to_page(&self, page_num: usize) {
        let Some(canvas) = self.active_tab_canvas() else {
            return;
        };
        let parent_width = canvas.parent().map(|p| p.width() as f64);
        let widget_flags = canvas.engine_mut().go_to_page(page_num, parent_width);
        self.handle_widget_flags(widget_flags, &canvas);
    }

    pub(crate) fn refresh_page_indicators(&self, canvas: &RnCanvas) {
        let Some(active) = self.active_tab_canvas() else {
            return;
        };
        if &active != canvas {
            return;
        }
        let (current, total) = canvas.engine_ref().current_page_info();
        self.imp()
            .ai_chat_panel
            .get()
            .refresh_page_indicator(current, total);
        self.main_header()
            .canvasmenu()
            .refresh_page_indicator(current, total);
        if current > 0 {
            self.sidebar().pages_panel().update_active_page(current);
        }
    }

    pub(crate) fn begin_close_with_pdf_sync(&self) {
        self.imp().close_in_progress.set(true);
        self.main_header().set_sensitive(false);
        self.sidebar().headerbar().set_sensitive(false);
    }

    fn setup_search(&self) {
        let imp = self.imp();
        let revealer = imp.search_revealer.get();
        revealer.connect_reveal_child_notify(|r| {
            if r.reveals_child() {
                r.set_visible(true);
            } else if !r.is_child_revealed() {
                r.set_visible(false);
            }
        });
        revealer.connect_child_revealed_notify(|r| {
            if !r.reveals_child() && !r.is_child_revealed() {
                r.set_visible(false);
            }
        });

        gtk4::prelude::EditableExt::connect_changed(
            &imp.search_entry.get(),
            clone!(
                #[weak(rename_to = window)]
                self,
                move |entry| {
                    if let Some(id) = window.imp().search_debounce_source.borrow_mut().take() {
                        id.remove();
                    }
                    if entry.text().is_empty() {
                        window.run_text_search();
                    } else {
                        let win_weak = window.downgrade();
                        let id = glib::timeout_add_local_once(
                            std::time::Duration::from_millis(180),
                            move || {
                                if let Some(w) = win_weak.upgrade() {
                                    w.imp().search_debounce_source.borrow_mut().take();
                                    w.run_text_search();
                                }
                            },
                        );
                        *window.imp().search_debounce_source.borrow_mut() = Some(id);
                    }
                }
            ),
        );
        imp.search_entry.connect_activate(clone!(
            #[weak(rename_to = window)]
            self,
            move |entry| {
                if let Some(id) = window.imp().search_debounce_source.borrow_mut().take() {
                    id.remove();
                }
                let current_query = entry.text().to_string();
                let needs_refresh = window.imp().last_search_query.borrow().as_str()
                    != current_query.as_str()
                    || window.imp().search_matches.borrow().is_empty();
                if needs_refresh {
                    window.run_text_search();
                } else {
                    window.step_search_match(1);
                }
            }
        ));
        imp.search_vision_index_button.connect_clicked(clone!(
            #[weak(rename_to = window)]
            self,
            move |_| {
                window.toggle_vision_search_indexing();
            }
        ));
        imp.search_prev_button.connect_clicked(clone!(
            #[weak(rename_to = window)]
            self,
            move |_| {
                window.step_search_match(-1);
            }
        ));
        imp.search_next_button.connect_clicked(clone!(
            #[weak(rename_to = window)]
            self,
            move |_| {
                window.step_search_match(1);
            }
        ));
        imp.search_close_button.connect_clicked(clone!(
            #[weak(rename_to = window)]
            self,
            move |_| {
                window.close_search();
            }
        ));

        imp.search_entry.connect_stop_search(clone!(
            #[weak(rename_to = window)]
            self,
            move |_| {
                window.close_search();
            }
        ));

        let entry_key = gtk4::EventControllerKey::new();
        entry_key.connect_key_pressed(clone!(
            #[weak(rename_to = window)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, mods| {
                if key == gdk::Key::Escape {
                    window.close_search();
                    return glib::Propagation::Stop;
                }
                if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
                    && mods.contains(gdk::ModifierType::SHIFT_MASK)
                {
                    window.step_search_match(-1);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }
        ));
        imp.search_entry.add_controller(entry_key);

        // Refresh pages panel when the sidebar becomes visible on pages_page.
        self.split_view().connect_show_sidebar_notify(clone!(
            #[weak(rename_to = window)]
            self,
            move |split| {
                if split.shows_sidebar()
                    && window.sidebar().sidebar_stack().visible_child_name().as_deref()
                        == Some("pages_page")
                {
                    window.sidebar().pages_panel().refresh();
                }
            }
        ));

        // Keep pages panel, eyedropper, and active search bar synced with tab switches.
        self.overlays().tabview().connect_selected_page_notify(clone!(
            #[weak(rename_to = window)]
            self,
            move |_| {
                window.overlays().colorpicker().set_eyedropper_active(false);
                if window.split_view().shows_sidebar()
                    && window.sidebar().sidebar_stack().visible_child_name().as_deref()
                        == Some("pages_page")
                {
                    window.sidebar().pages_panel().refresh();
                }
                window.clear_all_tabs_search_highlights();
                if window.imp().search_revealer.reveals_child() {
                    window.run_text_search();
                }
            }
        ));
    }

    pub(crate) fn clear_all_tabs_search_highlights(&self) {
        let tabview = self.overlays().tabview();
        for idx in 0..tabview.n_pages() {
            let page = tabview.nth_page(idx);
            if let Ok(wrapper) = page.child().downcast::<RnCanvasWrapper>() {
                let canvas = wrapper.canvas();
                if let Ok(mut engine) = canvas.try_engine_mut() {
                    let wf = engine.clear_search_highlights();
                    drop(engine);
                    self.handle_widget_flags(wf, &canvas);
                }
            }
        }
    }

    pub(crate) fn toggle_search(&self) {
        let imp = self.imp();
        let search_entry_widget = imp.search_entry.get().upcast::<Widget>();
        let entry_has_focus = gtk4::prelude::GtkWindowExt::focus(self)
            .is_some_and(|w| w == search_entry_widget || w.is_ancestor(&search_entry_widget));
        if !imp.search_revealer.reveals_child() {
            imp.search_revealer.set_visible(true);
            imp.search_revealer.set_reveal_child(true);
            imp.search_entry.grab_focus();
            imp.search_entry.select_region(0, -1);
            self.run_text_search();
        } else if !entry_has_focus {
            imp.search_entry.grab_focus();
            imp.search_entry.select_region(0, -1);
        } else {
            self.close_search();
        }
    }

    pub(crate) fn close_search(&self) {
        let imp = self.imp();
        if let Some(id) = imp.search_debounce_source.borrow_mut().take() {
            id.remove();
        }
        imp.search_revealer.set_reveal_child(false);
        self.clear_all_tabs_search_highlights();
        if let Some(canvas) = self.active_tab_canvas() {
            canvas.grab_focus();
        }
    }

    fn reset_vision_index_button(&self) {
        let imp = self.imp();
        imp.vision_index_running.set(false);
        imp.search_vision_index_button.set_label("KI-Index");
        imp.search_vision_index_button
            .remove_css_class("destructive-action");
    }

    pub(crate) fn toggle_vision_search_indexing(&self) {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };

        let imp = self.imp();
        if imp.vision_index_running.get() {
            if let Some(flag) = imp.vision_index_cancel.borrow_mut().take() {
                flag.store(true, Ordering::Relaxed);
            }
            self.reset_vision_index_button();
            imp.search_count_label.set_text("KI-Index gestoppt");
            return;
        }

        let (provider, api_key, model, token_saver) = self.ai_chat_panel().current_api_config();
        if api_key.trim().is_empty() {
            self.main_header()
                .ai_chat_reveal_toggle()
                .set_active(true);
            self.overlays().dispatch_toast_error(&format!(
                "Bitte zuerst einen {}-API-Key im KI-Assistent eintragen.",
                provider.display_name()
            ));
            return;
        }
        if !crate::aichat::is_vision_model(&model) {
            self.main_header()
                .ai_chat_reveal_toggle()
                .set_active(true);
            self.overlays().dispatch_toast_error(
                "Gewähltes KI-Modell unterstützt keine Bilder — bitte ein Vision-Modell wählen.",
            );
            return;
        }

        let Some(origin_canvas) = self.active_tab_canvas() else {
            return;
        };
        let todo = match origin_canvas.try_engine_ref() {
            Ok(engine) => engine.unindexed_vision_pages(),
            Err(_) => {
                self.overlays().dispatch_toast_error(
                    "Dokument ist gerade beschäftigt — bitte erneut versuchen.",
                );
                return;
            }
        };
        if todo.is_empty() {
            self.overlays().dispatch_toast_text(
                "Alle Seiten sind bereits für die Suche indexiert.",
                crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
            );
            self.run_text_search();
            return;
        }

        let cancel_flag = Arc::new(AtomicBool::new(false));
        *imp.vision_index_cancel.borrow_mut() = Some(cancel_flag.clone());
        imp.vision_index_running.set(true);
        imp.search_vision_index_button.set_label("Stop");
        imp.search_vision_index_button
            .add_css_class("destructive-action");

        let window_weak = self.downgrade();
        let canvas_weak = origin_canvas.downgrade();
        let total = todo.len();

        glib::spawn_future_local(async move {
            let mut done_count = 0usize;
            let mut last_err: Option<String> = None;

            for (i, (page_num, render_idx, content_hash)) in todo.into_iter().enumerate() {
                if cancel_flag.load(Ordering::Relaxed) {
                    break;
                }
                let Some(window) = window_weak.upgrade() else {
                    return;
                };
                window
                    .imp()
                    .search_count_label
                    .set_text(&format!("KI-Index: {}/{} …", i + 1, total));
                let Some(canvas) = canvas_weak.upgrade() else {
                    break;
                };
                let page_scale = if token_saver { 0.9 } else { 1.25 };
                let rx = match canvas.try_engine_ref() {
                    Ok(engine) => engine.export_doc_page_png(render_idx, page_scale),
                    Err(_) => {
                        last_err = Some("Dokument war während des Exports beschäftigt.".to_string());
                        continue;
                    }
                };
                let Ok(Ok(png_bytes)) = rx.await else {
                    last_err = Some(format!("Seite {page_num} konnte nicht gerendert werden."));
                    continue;
                };
                if cancel_flag.load(Ordering::Relaxed) {
                    break;
                }

                let api_key_c = api_key.clone();
                let model_c = model.clone();
                let cancel_c = cancel_flag.clone();
                let res = blocking::unblock(move || {
                    crate::aichat::index_page_with_vision_http(
                        provider,
                        &api_key_c,
                        &model_c,
                        png_bytes,
                        token_saver,
                        &cancel_c,
                    )
                })
                .await;

                if cancel_flag.load(Ordering::Relaxed) {
                    break;
                }
                let Some(window) = window_weak.upgrade() else {
                    return;
                };
                let Some(canvas) = canvas_weak.upgrade() else {
                    break;
                };

                match res {
                    Ok((text, words)) => {
                        if let Ok(mut engine) = canvas.try_engine_mut() {
                            let wf = engine.set_vision_page_index(
                                rnote_engine::document::VisionPageIndex {
                                    page: page_num,
                                    text,
                                    words,
                                    content_hash,
                                },
                            );
                            drop(engine);
                            window.handle_widget_flags(wf, &canvas);
                            done_count += 1;
                            if window.active_tab_canvas().as_ref() == Some(&canvas)
                                && !window.imp().search_entry.text().trim().is_empty()
                            {
                                window.run_text_search();
                            }
                        }
                    }
                    Err(err) => {
                        last_err = Some(err);
                    }
                }
            }

            if let Some(window) = window_weak.upgrade() {
                window.imp().vision_index_cancel.borrow_mut().take();
                window.reset_vision_index_button();
                if cancel_flag.load(Ordering::Relaxed) {
                    window.overlays().dispatch_toast_text(
                        &format!("KI-Index gestoppt ({done_count}/{total} Seiten gespeichert)."),
                        crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
                    );
                } else if done_count > 0 {
                    window.overlays().dispatch_toast_text(
                        &format!("{done_count} Seiten für die Suche indexiert (PDF + Handschrift)."),
                        crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
                    );
                } else if let Some(err) = last_err {
                    window
                        .overlays()
                        .dispatch_toast_error(&format!("KI-Index fehlgeschlagen: {err}"));
                }
                window.run_text_search();
            }
        });
    }

    fn run_text_search(&self) {
        let imp = self.imp();
        if let Some(id) = imp.search_debounce_source.borrow_mut().take() {
            id.remove();
        }
        let query = imp.search_entry.text().to_string();
        *imp.last_search_query.borrow_mut() = query.clone();
        let Some(canvas) = self.active_tab_canvas() else {
            imp.search_matches.borrow_mut().clear();
            imp.search_count_label.set_text("0 / 0");
            return;
        };
        let matches = canvas.engine_ref().search_text_detailed(&query);
        let count = matches.len();
        *imp.search_matches.borrow_mut() = matches;
        imp.search_match_idx.set(0);

        if count == 0 {
            let wf = canvas.engine_mut().clear_search_highlights();
            self.handle_widget_flags(wf, &canvas);
            if imp.vision_index_running.get() {
                return;
            }
            if query.trim().is_empty() {
                imp.search_count_label.set_text("0 / 0");
                imp.search_count_label.set_tooltip_text(None);
            } else {
                let needs_index = canvas.engine_ref().has_unindexed_image_pages()
                    || canvas.engine_ref().has_unindexed_vision_pages();
                if needs_index {
                    imp.search_count_label
                        .set_text("0 Treffer — klicke „KI-Index“ für PDFs & Handschrift");
                    imp.search_count_label.set_tooltip_text(Some(
                        "Bereits gespeicherte PDFs, Scans und Handschrift mit KI-Vision durchsuchbar machen.",
                    ));
                } else {
                    imp.search_count_label.set_text("Keine Treffer");
                    imp.search_count_label.set_tooltip_text(None);
                }
            }
        } else {
            imp.search_count_label.set_tooltip_text(None);
            self.focus_search_match(0);
        }
    }

    fn step_search_match(&self, delta: isize) {
        let count = self.imp().search_matches.borrow().len();
        if count == 0 {
            return;
        }
        let cur = self.imp().search_match_idx.get() as isize;
        let next = (cur + delta).rem_euclid(count as isize) as usize;
        self.imp().search_match_idx.set(next);
        self.focus_search_match(next);
    }

    fn focus_search_match(&self, idx: usize) {
        let (all_bounds, total, matched) = {
            let matches = self.imp().search_matches.borrow();
            let bounds: Vec<p2d::bounding_volume::Aabb> =
                matches.iter().map(|m| m.bounds).collect();
            (bounds, matches.len(), matches.get(idx).cloned())
        };
        let Some(matched) = matched else {
            self.imp().search_count_label.set_text("0 / 0");
            return;
        };
        let Some(canvas) = self.active_tab_canvas() else {
            return;
        };
        let parent_size = canvas
            .parent()
            .map(|p| Vector2::new(p.width() as f64, p.height() as f64));
        let mut wf = canvas
            .engine_mut()
            .set_search_highlights(all_bounds, Some(matched.bounds));
        wf |= canvas
            .engine_mut()
            .focus_bounds(matched.bounds, parent_size);
        self.handle_widget_flags(wf, &canvas);
        self.imp().search_count_label.set_text(&format!(
            "{} / {} (S. {})",
            idx + 1,
            total,
            matched.page
        ));
    }

    pub(crate) fn active_tab_wrapper(&self) -> Option<RnCanvasWrapper> {
        self.active_tab_page()
            .map(|c| c.child().downcast::<RnCanvasWrapper>().unwrap())
    }

    /// Get the active (selected) tab page canvas.
    pub(crate) fn active_tab_canvas(&self) -> Option<RnCanvas> {
        self.active_tab_wrapper().map(|w| w.canvas())
    }

    /// adds the initial tab to the tabview
    fn add_initial_tab(&self) -> adw::TabPage {
        let wrapper = self.new_canvas_wrapper();
        self.append_wrapper_new_tab(&wrapper)
    }

    /// Creates a new canvas wrapper without attaching it as a tab.
    pub(crate) fn new_canvas_wrapper(&self) -> RnCanvasWrapper {
        let wrapper = RnCanvasWrapper::new();
        let widget_flags = wrapper
            .canvas()
            .engine_mut()
            .install_config(self.engine_config(), crate::env::pkg_data_dir().ok());
        wrapper.canvas().engine_mut().document.config = self.document_config_preset_ref().clone();
        self.handle_widget_flags(widget_flags, &wrapper.canvas());
        wrapper
    }

    /// Append the wrapper as a new tab and set it selected.
    pub(crate) fn append_wrapper_new_tab(&self, wrapper: &RnCanvasWrapper) -> adw::TabPage {
        // The tab page connections are handled in page_attached,
        // which is emitted when the page is added to the tabview.
        let page = self.overlays().tabview().append(wrapper);
        self.overlays().tabview().set_selected_page(&page);
        page
    }

    pub(crate) fn tabs_snapshot(&self) -> Vec<adw::TabPage> {
        self.overlays()
            .tabview()
            .pages()
            .snapshot()
            .into_iter()
            .map(|o| o.downcast::<adw::TabPage>().unwrap())
            .collect()
    }

    pub(crate) fn tabs_any_unsaved_changes(&self) -> bool {
        self.overlays()
            .tabview()
            .pages()
            .snapshot()
            .iter()
            .map(|o| {
                o.downcast_ref::<adw::TabPage>()
                    .unwrap()
                    .child()
                    .downcast_ref::<RnCanvasWrapper>()
                    .unwrap()
                    .canvas()
            })
            .any(|c| c.unsaved_changes())
    }

    pub(crate) fn tabs_any_saves_in_progress(&self) -> bool {
        self.overlays()
            .tabview()
            .pages()
            .snapshot()
            .iter()
            .map(|o| {
                o.downcast_ref::<adw::TabPage>()
                    .unwrap()
                    .child()
                    .downcast_ref::<RnCanvasWrapper>()
                    .unwrap()
                    .canvas()
            })
            .any(|c| c.save_in_progress())
    }

    pub(crate) fn tabs_any_pdf_sync_pending(&self) -> bool {
        self.get_all_tabs()
            .into_iter()
            .any(|tab| tab.canvas().has_pending_or_active_pdf_sync())
    }

    pub(crate) async fn flush_all_tabs_pdf_sync(&self) {
        for tab in self.get_all_tabs() {
            let canvas = tab.canvas();
            if canvas.has_pending_or_active_pdf_sync() {
                canvas.flush_pending_pdf_sync().await;
            }
        }
    }

    pub(crate) fn tabs_query_file_opened(
        &self,
        input_file_path: impl AsRef<Path>,
    ) -> Option<adw::TabPage> {
        self.overlays()
            .tabview()
            .pages()
            .snapshot()
            .into_iter()
            .filter_map(|o| {
                let tab_page = o.downcast::<adw::TabPage>().unwrap();
                Some((
                    tab_page.clone(),
                    tab_page
                        .child()
                        .downcast_ref::<RnCanvasWrapper>()
                        .unwrap()
                        .canvas()
                        .output_file()?
                        .path()?,
                ))
            })
            .find(|(_, output_file_path)| {
                crate::utils::paths_abs_eq(output_file_path, input_file_path.as_ref())
                    .unwrap_or(false)
            })
            .map(|(found, _)| found)
    }

    /// Set all unselected tabs inactive.
    ///
    /// This clears the rendering and deinits the current pen of the engine in the tabs.
    ///
    /// To set a tab active again and reinit all necessary state, use `canvas.engine_mut().set_active(true)`.
    pub(crate) fn tabs_set_unselected_inactive(&self) {
        for inactive_page in self
            .overlays()
            .tabview()
            .pages()
            .snapshot()
            .into_iter()
            .map(|o| o.downcast::<adw::TabPage>().unwrap())
            .filter(|p| !p.is_selected())
        {
            let canvas = inactive_page
                .child()
                .downcast::<RnCanvasWrapper>()
                .unwrap()
                .canvas();
            // no need to handle the widget flags, since the tabs become inactive
            let _ = canvas.engine_mut().set_active(false);
        }
    }

    /// Request to close the given tab.
    ///
    /// This must then be followed up by close_tab_finish() with confirm = true to close the tab,
    /// or confirm = false to revert.
    pub(crate) fn close_tab_request(&self, tab_page: &adw::TabPage) {
        self.overlays().tabview().close_page(tab_page);
    }

    /// Complete a close_tab_request.
    ///
    /// Closes the given tab when confirm is true, else reverts so that close_tab_request() can be called again.
    pub(crate) fn close_tab_finish(&self, tab_page: &adw::TabPage, confirm: bool) {
        let canvas = tab_page
            .child()
            .downcast::<RnCanvasWrapper>()
            .unwrap()
            .canvas();
        if confirm && let Err(err) = canvas.discard_draft() {
            error!(
                "Discarding draft '{}' failed: {err}",
                canvas.draft_file_name()
            );
        }
        self.overlays()
            .tabview()
            .close_page_finish(tab_page, confirm);
    }

    pub(crate) fn refresh_titles(&self, canvas: &RnCanvas) {
        if let Some(active) = self.active_tab_canvas()
            && &active != canvas
        {
            return;
        }
        // Titles
        let title = canvas.doc_title_display();
        let subtitle = canvas.doc_folderpath_display();

        self.set_title(Some(
            &(title.clone() + " - " + config::APP_NAME_CAPITALIZED),
        ));

        self.main_header()
            .main_title_unsaved_indicator()
            .set_visible(canvas.unsaved_changes());
        if canvas.unsaved_changes() {
            self.main_header()
                .main_title()
                .add_css_class("unsaved_changes");
        } else {
            self.main_header()
                .main_title()
                .remove_css_class("unsaved_changes");
        }

        self.main_header().main_title().set_title(&title);
        self.main_header().main_title().set_subtitle(&subtitle);
    }

    /// Open the file, with import dialogs when appropriate.
    ///
    /// When the file is a rnote save file, `rnote_file_new_tab` determines if a new tab is opened,
    /// or if it loads and overwrites the content of the current active one.
    ///
    /// When import was successful, returns `Some(RnCanvasWrapper)` to which the file was imported to.
    /// If failed returns `None`.
    pub(crate) async fn open_file_w_dialogs(
        &self,
        input_file: gio::File,
        target_pos: Option<Vector2>,
        rnote_file_new_tab: bool,
    ) -> Option<RnCanvasWrapper> {
        self.overlays().progressbar_start_pulsing();
        match self
            .try_open_file(input_file, target_pos, rnote_file_new_tab)
            .await
        {
            Ok(Some(wrapper)) => {
                self.overlays().progressbar_finish();
                if self.split_view().shows_sidebar()
                    && self
                        .sidebar()
                        .sidebar_stack()
                        .visible_child_name()
                        .as_deref()
                        == Some("pages_page")
                {
                    self.sidebar().pages_panel().refresh();
                }
                Some(wrapper)
            }
            Ok(None) => {
                self.overlays().progressbar_abort();
                None
            }
            Err(err) => {
                error!("Opening file with dialogs failed, Err: {err:?}");
                self.overlays()
                    .dispatch_toast_error(&gettext("Opening file failed"));
                self.overlays().progressbar_abort();
                None
            }
        }
    }

    /// Internal method for opening/importing content from a file with a supported content type.
    ///
    /// Returns Ok(Some) if file was imported, Ok(None) if not, Err if the import failed.
    async fn try_open_file(
        &self,
        input_file: gio::File,
        target_pos: Option<Vector2>,
        rnote_file_new_tab: bool,
    ) -> anyhow::Result<Option<RnCanvasWrapper>> {
        let file_imported = match FileType::lookup_file_type(&input_file) {
            FileType::RnoteFile => {
                let input_file_path = input_file.path().ok_or_else(|| {
                    anyhow::anyhow!("Could not open file '{input_file:?}', file path is None.")
                })?;

                // we grab focus
                self.present();
                // If the file is already opened in a tab, simply switch to it
                if let Some(page) = self.tabs_query_file_opened(input_file_path) {
                    self.overlays().tabview().set_selected_page(&page);
                    None
                } else {
                    let (rnote_file_new_tab, wrapper) =
                        match (rnote_file_new_tab, self.active_tab_wrapper()) {
                            (true, None) => (true, self.new_canvas_wrapper()),
                            // Create a new tab when the existing is already used
                            (true, Some(active_wrapper))
                                if !active_wrapper.canvas().empty()
                                    || active_wrapper.canvas().output_file().is_some() =>
                            {
                                (true, self.new_canvas_wrapper())
                            }
                            // Reuse the existing empty tab otherwise
                            (true, Some(active_wrapper)) => (false, active_wrapper),
                            (false, None) => (true, self.new_canvas_wrapper()),
                            (false, Some(active_wrapper)) => (false, active_wrapper),
                        };

                    let (bytes, _) = input_file.load_bytes_future().await?;
                    let widget_flags = wrapper
                        .canvas()
                        .load_in_rnote_bytes(bytes.to_vec(), input_file.path())
                        .await?;
                    if rnote_file_new_tab {
                        self.append_wrapper_new_tab(&wrapper);
                    }
                    self.handle_widget_flags(widget_flags, &wrapper.canvas());
                    Some(wrapper)
                }
            }
            FileType::VectorImageFile => {
                let wrapper = self
                    .active_tab_wrapper()
                    .ok_or_else(|| anyhow::anyhow!("No active tab to import into"))?;
                let (bytes, _) = input_file.load_bytes_future().await?;
                wrapper
                    .canvas()
                    .load_in_vectorimage_bytes(bytes.to_vec(), target_pos, self.respect_borders())
                    .await?;
                Some(wrapper)
            }
            FileType::BitmapImageFile => {
                let wrapper = self
                    .active_tab_wrapper()
                    .ok_or_else(|| anyhow::anyhow!("No active tab to import into"))?;
                let (bytes, _) = input_file.load_bytes_future().await?;
                wrapper
                    .canvas()
                    .load_in_bitmapimage_bytes(bytes.to_vec(), target_pos, self.respect_borders())
                    .await?;
                Some(wrapper)
            }
            FileType::XoppFile => {
                // a new tab for xopp file import
                let wrapper = self.new_canvas_wrapper();
                let file_imported = dialogs::import::dialog_import_xopp_w_prefs(
                    self,
                    &wrapper.canvas(),
                    input_file,
                )
                .await?;
                if file_imported {
                    self.append_wrapper_new_tab(&wrapper);
                    Some(wrapper)
                } else {
                    None
                }
            }
            FileType::PdfFile => {
                let wrapper = self
                    .active_tab_wrapper()
                    .ok_or_else(|| anyhow::anyhow!("No active tab to import into"))?;
                let file_imported = dialogs::import::dialog_import_pdf_w_prefs(
                    self,
                    &wrapper.canvas(),
                    input_file,
                    target_pos,
                )
                .await?;
                if file_imported { Some(wrapper) } else { None }
            }
            FileType::PlaintextFile => {
                let wrapper = self
                    .active_tab_wrapper()
                    .ok_or_else(|| anyhow::anyhow!("No active tab to import into"))?;
                let (bytes, _) = input_file.load_bytes_future().await?;
                wrapper
                    .canvas()
                    .load_in_text(String::from_utf8(bytes.to_vec())?, target_pos)?;
                Some(wrapper)
            }
            FileType::Folder => {
                if let Some(dir) = input_file.path() {
                    self.sidebar()
                        .workspacebrowser()
                        .workspacesbar()
                        .set_selected_workspace_dir(dir);
                }
                None
            }
            FileType::Unsupported => {
                return Err(anyhow::anyhow!("Tried to open unsupported file type"));
            }
        };

        Ok(file_imported)
    }

    /// Refresh the UI from the global state and from the current active tab page.
    pub(crate) fn refresh_ui(&self) {
        let canvas = self.active_tab_canvas();

        self.overlays().penssidebar().brush_page().refresh_ui(self);
        self.overlays().penssidebar().shaper_page().refresh_ui(self);
        self.overlays()
            .penssidebar()
            .typewriter_page()
            .refresh_ui(self);
        self.overlays().penssidebar().eraser_page().refresh_ui(self);
        self.overlays()
            .penssidebar()
            .selector_page()
            .refresh_ui(self);
        self.overlays().penssidebar().tools_page().refresh_ui(self);
        self.sidebar().settings_panel().refresh_ui(self);

        if let Some(canvas) = canvas {
            self.refresh_titles(&canvas);

            // Avoids already borrowed
            let pen_style = canvas.engine_ref().current_pen_style_w_override();
            let pen_sounds = canvas.engine_ref().pen_sounds();
            let snap_positions = self.engine_config().read().snap_positions;
            let total_zoom = canvas.engine_ref().camera.total_zoom();
            let can_undo = canvas.engine_ref().can_undo();
            let can_redo = canvas.engine_ref().can_redo();
            let visual_debug = self.engine_config().read().visual_debug;

            self.overlays()
                .penpicker()
                .undo_button()
                .set_sensitive(can_undo);
            self.overlays()
                .penpicker()
                .redo_button()
                .set_sensitive(can_redo);
            self.main_header()
                .canvasmenu()
                .refresh_zoom_reset_label(total_zoom);
            self.refresh_page_indicators(&canvas);
            self.set_pen_style(pen_style);
            self.set_pen_sounds(pen_sounds);
            self.set_snap_positions(snap_positions);
            self.set_visual_debug(visual_debug);

            // Current pen
            match pen_style {
                PenStyle::Brush => {
                    self.overlays().penpicker().brush_toggle().set_active(true);
                    self.overlays()
                        .penssidebar()
                        .sidebar_stack()
                        .set_visible_child_name("brush_page");

                    let style = self.engine_config().read().pens_config.brush_config.style;
                    match style {
                        BrushStyle::Marker => {
                            let stroke_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .brush_config
                                .marker_options
                                .stroke_color
                                .unwrap_or(Color::TRANSPARENT);
                            let fill_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .brush_config
                                .marker_options
                                .fill_color
                                .unwrap_or(Color::TRANSPARENT);
                            self.overlays().imp().colorpicker_refreshing.set(true);
                            self.overlays()
                                .colorpicker()
                                .set_stroke_color(gdk::RGBA::from_compose_color(stroke_color));
                            self.overlays()
                                .colorpicker()
                                .set_fill_color(gdk::RGBA::from_compose_color(fill_color));
                            self.overlays().imp().colorpicker_refreshing.set(false);
                        }
                        BrushStyle::Solid => {
                            let stroke_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .brush_config
                                .solid_options
                                .stroke_color
                                .unwrap_or(Color::TRANSPARENT);
                            let fill_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .brush_config
                                .solid_options
                                .fill_color
                                .unwrap_or(Color::TRANSPARENT);
                            self.overlays().imp().colorpicker_refreshing.set(true);
                            self.overlays()
                                .colorpicker()
                                .set_stroke_color(gdk::RGBA::from_compose_color(stroke_color));
                            self.overlays()
                                .colorpicker()
                                .set_fill_color(gdk::RGBA::from_compose_color(fill_color));
                            self.overlays().imp().colorpicker_refreshing.set(false);
                        }
                        BrushStyle::Textured => {
                            let stroke_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .brush_config
                                .textured_options
                                .stroke_color
                                .unwrap_or(Color::TRANSPARENT);
                            self.overlays().imp().colorpicker_refreshing.set(true);
                            self.overlays()
                                .colorpicker()
                                .set_stroke_color(gdk::RGBA::from_compose_color(stroke_color));
                            self.overlays().imp().colorpicker_refreshing.set(false);
                        }
                    }
                }
                PenStyle::Shaper => {
                    self.overlays().penpicker().shaper_toggle().set_active(true);
                    self.overlays()
                        .penssidebar()
                        .sidebar_stack()
                        .set_visible_child_name("shaper_page");

                    let style = self.engine_config().read().pens_config.shaper_config.style;
                    match style {
                        ShaperStyle::Smooth => {
                            let stroke_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .shaper_config
                                .smooth_options
                                .stroke_color
                                .unwrap_or(Color::TRANSPARENT);
                            let fill_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .shaper_config
                                .smooth_options
                                .fill_color
                                .unwrap_or(Color::TRANSPARENT);
                            self.overlays().imp().colorpicker_refreshing.set(true);
                            self.overlays()
                                .colorpicker()
                                .set_stroke_color(gdk::RGBA::from_compose_color(stroke_color));
                            self.overlays()
                                .colorpicker()
                                .set_fill_color(gdk::RGBA::from_compose_color(fill_color));
                            self.overlays().imp().colorpicker_refreshing.set(false);
                        }
                        ShaperStyle::Rough => {
                            let stroke_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .shaper_config
                                .rough_options
                                .stroke_color
                                .unwrap_or(Color::TRANSPARENT);
                            let fill_color = self
                                .engine_config()
                                .read()
                                .pens_config
                                .shaper_config
                                .rough_options
                                .fill_color
                                .unwrap_or(Color::TRANSPARENT);
                            self.overlays().imp().colorpicker_refreshing.set(true);
                            self.overlays()
                                .colorpicker()
                                .set_stroke_color(gdk::RGBA::from_compose_color(stroke_color));
                            self.overlays()
                                .colorpicker()
                                .set_fill_color(gdk::RGBA::from_compose_color(fill_color));
                            self.overlays().imp().colorpicker_refreshing.set(false);
                        }
                    }
                }
                PenStyle::Typewriter => {
                    self.overlays()
                        .penpicker()
                        .typewriter_toggle()
                        .set_active(true);
                    self.overlays()
                        .penssidebar()
                        .sidebar_stack()
                        .set_visible_child_name("typewriter_page");

                    let text_color = self
                        .engine_config()
                        .read()
                        .pens_config
                        .typewriter_config
                        .text_style
                        .color;
                    self.overlays().imp().colorpicker_refreshing.set(true);
                    self.overlays()
                        .colorpicker()
                        .set_stroke_color(gdk::RGBA::from_compose_color(text_color));
                    self.overlays().imp().colorpicker_refreshing.set(false);
                }
                PenStyle::Eraser => {
                    self.overlays().penpicker().eraser_toggle().set_active(true);
                    self.overlays()
                        .penssidebar()
                        .sidebar_stack()
                        .set_visible_child_name("eraser_page");
                }
                PenStyle::Selector => {
                    self.overlays()
                        .penpicker()
                        .selector_toggle()
                        .set_active(true);
                    self.overlays()
                        .penssidebar()
                        .sidebar_stack()
                        .set_visible_child_name("selector_page");
                }
                PenStyle::Tools => {
                    self.overlays().penpicker().tools_toggle().set_active(true);
                    self.overlays()
                        .penssidebar()
                        .sidebar_stack()
                        .set_visible_child_name("tools_page");
                }
            }
        }
    }

    pub(crate) fn load_global_config_from_settings(
        &self,
        settings: &gio::Settings,
    ) -> anyhow::Result<()> {
        {
            // load engine config
            let engine_config_str = settings.string("engine-config");

            if engine_config_str.is_empty() {
                // On first app startup the engine config is empty, so we don't log an error
                debug!("Did not load `engine-config` from settings, was empty");
            } else {
                let engine_config = serde_json::from_str::<EngineConfig>(&engine_config_str)?;
                self.engine_config().load_values(engine_config);
            }
        }

        {
            // load document config preset
            let document_config_preset_str = settings.string("document-config-preset");

            if document_config_preset_str.is_empty() {
                // On first app startup the document config preset is empty, so we don't log an error
                debug!("Did not load `document-config-preset` from settings, was empty");
            } else {
                let document_config_preset =
                    serde_json::from_str::<DocumentConfig>(&document_config_preset_str)?;
                self.imp()
                    .document_config_preset
                    .replace(document_config_preset);
            }
        }

        if let Some(canvas) = self.active_tab_canvas() {
            let widget_flags = canvas
                .engine_mut()
                .install_config(self.engine_config(), env::pkg_data_dir().ok());
            self.handle_widget_flags(widget_flags, &canvas);
        }
        Ok(())
    }

    pub(crate) fn save_global_config_to_settings(
        &self,
        settings: &gio::Settings,
    ) -> anyhow::Result<()> {
        let engine_config_str = serde_json::to_string(self.engine_config())?;
        settings.set_string("engine-config", engine_config_str.as_str())?;
        let document_config_preset_str =
            serde_json::to_string(&*self.document_config_preset_ref())?;
        settings.set_string(
            "document-config-preset",
            document_config_preset_str.as_str(),
        )?;
        Ok(())
    }

    /// exports and writes the engine config as json into the file.
    /// Only for debugging!
    pub(crate) async fn export_engine_config(&self, file: &gio::File) -> anyhow::Result<()> {
        let config_serialized = serde_json::to_string_pretty(self.engine_config())?;

        crate::utils::create_replace_file_future(config_serialized.into_bytes(), file).await?;

        if let Some(canvas) = self.active_tab_canvas() {
            canvas.set_last_export_dir(file.parent());
        }

        Ok(())
    }

    /// Loads a sticker from the sticker directory by filename.
    /// Returns the deserialized StrokeContent if successful.
    pub(crate) fn load_sticker(&self, filename: &str) -> Option<StrokeContent> {
        let safe_name = std::path::Path::new(filename).file_name()?;
        let stickers_dir = match crate::env::stickers_dir() {
            Ok(d) => d,
            Err(e) => {
                error!("Failed to get stickers dir: {e:?}");
                return None;
            }
        };
        let sticker_path = stickers_dir.join(safe_name);

        if !sticker_path.exists() {
            error!("Sticker file not found: {}", sticker_path.display());
            return None;
        }

        let content_str = std::fs::read_to_string(&sticker_path).ok()?;
        serde_json::from_str(&content_str).ok()
    }
}
