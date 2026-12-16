// Imports
use crate::RnAppWindow;
use gtk4::{
    Button, CheckButton, CompositeTemplate, DropDown, EmojiChooser, FontDialog, MenuButton,
    Popover, SpinButton, StringList, ToggleButton, Widget, glib, glib::clone, pango,
    prelude::*, subclass::prelude::*,
};
use rnote_engine::handwriting::{CustomHandwritingFont, HandwritingStyle};
use rnote_engine::strokes::textstroke::{TextAlignment, TextAttribute, TextStyle};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use tracing::debug;

mod imp {
    use super::*;

    #[derive(Default, Debug, CompositeTemplate)]
    #[template(resource = "/com/github/flxzt/rnote/ui/penssidebar/typewriterpage.ui")]
    pub(crate) struct RnTypewriterPage {
        pub(super) prev_picked_font_family: RefCell<Option<pango::FontFamily>>,
        pub(super) refreshing: Cell<bool>,
        pub(super) custom_fonts: RefCell<Vec<(PathBuf, CustomHandwritingFont)>>,

        #[template_child]
        pub(crate) fontdialog_button: TemplateChild<Button>,
        #[template_child]
        pub(crate) font_size_spinbutton: TemplateChild<SpinButton>,
        #[template_child]
        pub(crate) emojichooser_menubutton: TemplateChild<MenuButton>,
        #[template_child]
        pub(crate) emojichooser: TemplateChild<EmojiChooser>,
        #[template_child]
        pub(crate) text_reset_button: TemplateChild<Button>,
        #[template_child]
        pub(crate) text_strikethrough_button: TemplateChild<Button>,
        #[template_child]
        pub(crate) markdown_togglebutton: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) text_align_start_togglebutton: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) text_align_center_togglebutton: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) text_align_end_togglebutton: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) text_align_fill_togglebutton: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) convert_to_handwriting_button: TemplateChild<Button>,
        #[template_child]
        pub(crate) handwriting_options_menubutton: TemplateChild<MenuButton>,
        #[template_child]
        pub(crate) handwriting_options_popover: TemplateChild<Popover>,
        #[template_child]
        pub(crate) handwriting_style_dropdown: TemplateChild<DropDown>,
        #[template_child]
        pub(crate) handwriting_use_pen_checkbutton: TemplateChild<CheckButton>,
        #[template_child]
        pub(crate) handwriting_record_button: TemplateChild<Button>,
        #[template_child]
        pub(crate) handwriting_delete_font_button: TemplateChild<Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnTypewriterPage {
        const NAME: &'static str = "RnTypewriterPage";
        type Type = super::RnTypewriterPage;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for RnTypewriterPage {
        fn constructed(&self) {
            self.parent_constructed();
        }

        fn dispose(&self) {
            self.dispose_template();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for RnTypewriterPage {}
}

glib::wrapper! {
    pub(crate) struct RnTypewriterPage(ObjectSubclass<imp::RnTypewriterPage>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnTypewriterPage {
    fn default() -> Self {
        Self::new()
    }
}

impl RnTypewriterPage {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn emojichooser_menubutton(&self) -> MenuButton {
        self.imp().emojichooser_menubutton.get()
    }

    #[allow(unused)]
    pub(crate) fn alignment(&self) -> Option<TextAlignment> {
        if self.imp().text_align_start_togglebutton.is_active() {
            Some(TextAlignment::Start)
        } else if self.imp().text_align_center_togglebutton.is_active() {
            Some(TextAlignment::Center)
        } else if self.imp().text_align_end_togglebutton.is_active() {
            Some(TextAlignment::End)
        } else if self.imp().text_align_fill_togglebutton.is_active() {
            Some(TextAlignment::Fill)
        } else {
            None
        }
    }

    pub(crate) fn set_alignment(&self, alignment: TextAlignment) {
        match alignment {
            TextAlignment::Start => self.imp().text_align_start_togglebutton.set_active(true),
            TextAlignment::Center => self.imp().text_align_center_togglebutton.set_active(true),
            TextAlignment::End => self.imp().text_align_end_togglebutton.set_active(true),
            TextAlignment::Fill => self.imp().text_align_fill_togglebutton.set_active(true),
        }
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();

        imp.fontdialog_button.connect_clicked(clone!(#[weak(rename_to=typewriterpage)] self , #[weak] appwindow , move |_| {
            glib::spawn_future_local(clone!(#[weak] typewriterpage, #[weak] appwindow , async move {
                let dialog = FontDialog::builder().modal(false).build();
                let prev_picked_font_family = typewriterpage.imp().prev_picked_font_family.borrow().clone();
                let Some(canvas) = appwindow.active_tab_canvas() else {
                    return;
                };

                match dialog.choose_family_future(Some(&appwindow), prev_picked_font_family.as_ref()).await {
                    Ok(new_font_family) => {
                        let font_family_name = new_font_family.name().to_string();

                        typewriterpage.imp().prev_picked_font_family.borrow_mut().replace(new_font_family);
                        appwindow.engine_config().write().pens_config.typewriter_config.text_style.font_family.clone_from(&font_family_name);
                        let widget_flags = canvas.engine_mut().text_selection_change_style(|style| {style.font_family = font_family_name});
                        appwindow.handle_widget_flags(widget_flags, &canvas);
                    }
                    Err(e) => debug!("Did not choose new font family (Error or dialog dismissed by user), Err: {e:?}"),
                }
            }));
        }));

        // Font size
        imp.font_size_spinbutton.set_increments(1.0, 5.0);
        imp.font_size_spinbutton
            .set_range(TextStyle::FONT_SIZE_MIN, TextStyle::FONT_SIZE_MAX);
        imp.font_size_spinbutton
            .set_value(TextStyle::FONT_SIZE_DEFAULT);

        imp.font_size_spinbutton.connect_value_changed(clone!(
            #[weak(rename_to=typewriterpage)]
            self,
            #[weak]
            appwindow,
            move |spinbutton| {
                if typewriterpage.imp().refreshing.get() {
                    return;
                }
                let font_size = spinbutton.value();
                let Some(canvas) = appwindow.active_tab_canvas() else {
                    return;
                };

                appwindow
                    .engine_config()
                    .write()
                    .pens_config
                    .typewriter_config
                    .text_style
                    .font_size = font_size;
                let widget_flags = canvas
                    .engine_mut()
                    .text_selection_change_style(|style| style.font_size = font_size);
                appwindow.handle_widget_flags(widget_flags, &canvas);
            }
        ));

        // Emojis
        imp.emojichooser.connect_emoji_picked(clone!(
            #[weak]
            appwindow,
            move |_, emoji_str| {
                let Some(canvas) = appwindow.active_tab_canvas() else {
                    return;
                };
                let widget_flags = canvas.engine_mut().insert_text(emoji_str.to_string(), None);
                appwindow.handle_widget_flags(widget_flags, &canvas);
            }
        ));

        // reset
        imp.text_reset_button.connect_clicked(clone!(
            #[weak]
            appwindow,
            move |_| {
                let Some(canvas) = appwindow.active_tab_canvas() else {
                    return;
                };
                let widget_flags = canvas.engine_mut().text_selection_remove_attributes();
                appwindow.handle_widget_flags(widget_flags, &canvas);
            }
        ));

        // Strikethrough
        imp.text_strikethrough_button.connect_clicked(clone!(
            #[weak]
            appwindow,
            move |_| {
                let Some(canvas) = appwindow.active_tab_canvas() else {
                    return;
                };
                let widget_flags = canvas
                    .engine_mut()
                    .text_selection_toggle_attribute(TextAttribute::Strikethrough(true));
                appwindow.handle_widget_flags(widget_flags, &canvas);
            }
        ));

        // Markdown & LaTeX
        imp.markdown_togglebutton.connect_active_notify(clone!(
            #[weak(rename_to=typewriterpage)]
            self,
            #[weak]
            appwindow,
            move |togglebutton| {
                if typewriterpage.imp().refreshing.get() {
                    return;
                }
                let active = togglebutton.is_active();
                let Some(canvas) = appwindow.active_tab_canvas() else {
                    return;
                };
                appwindow
                    .engine_config()
                    .write()
                    .pens_config
                    .typewriter_config
                    .text_style
                    .markdown_enabled = active;
                let widget_flags = canvas
                    .engine_mut()
                    .text_selection_change_style(|style| style.markdown_enabled = active);
                appwindow.handle_widget_flags(widget_flags, &canvas);
            }
        ));

        // Alignment
        imp.text_align_start_togglebutton
            .connect_active_notify(clone!(
                #[weak(rename_to=typewriterpage)]
                self,
                #[weak]
                appwindow,
                move |togglebutton| {
                    if typewriterpage.imp().refreshing.get() || !togglebutton.is_active() {
                        return;
                    }
                    let Some(canvas) = appwindow.active_tab_canvas() else {
                        return;
                    };
                    appwindow
                        .engine_config()
                        .write()
                        .pens_config
                        .typewriter_config
                        .text_style
                        .alignment = TextAlignment::Start;
                    let widget_flags = canvas.engine_mut().text_selection_change_style(|style| {
                        style.alignment = TextAlignment::Start
                    });
                    appwindow.handle_widget_flags(widget_flags, &canvas);
                }
            ));

        imp.text_align_center_togglebutton
            .connect_active_notify(clone!(
                #[weak(rename_to=typewriterpage)]
                self,
                #[weak]
                appwindow,
                move |togglebutton| {
                    if typewriterpage.imp().refreshing.get() || !togglebutton.is_active() {
                        return;
                    }
                    let Some(canvas) = appwindow.active_tab_canvas() else {
                        return;
                    };
                    appwindow
                        .engine_config()
                        .write()
                        .pens_config
                        .typewriter_config
                        .text_style
                        .alignment = TextAlignment::Center;
                    let widget_flags = canvas.engine_mut().text_selection_change_style(|style| {
                        style.alignment = TextAlignment::Center
                    });
                    appwindow.handle_widget_flags(widget_flags, &canvas);
                }
            ));

        imp.text_align_end_togglebutton
            .connect_active_notify(clone!(
                #[weak(rename_to=typewriterpage)]
                self,
                #[weak]
                appwindow,
                move |togglebutton| {
                    if typewriterpage.imp().refreshing.get() || !togglebutton.is_active() {
                        return;
                    }
                    let Some(canvas) = appwindow.active_tab_canvas() else {
                        return;
                    };
                    appwindow
                        .engine_config()
                        .write()
                        .pens_config
                        .typewriter_config
                        .text_style
                        .alignment = TextAlignment::End;
                    let widget_flags = canvas
                        .engine_mut()
                        .text_selection_change_style(|style| style.alignment = TextAlignment::End);
                    appwindow.handle_widget_flags(widget_flags, &canvas);
                }
            ));

        imp.text_align_fill_togglebutton
            .connect_active_notify(clone!(
                #[weak(rename_to=typewriterpage)]
                self,
                #[weak]
                appwindow,
                move |togglebutton| {
                    if typewriterpage.imp().refreshing.get() || !togglebutton.is_active() {
                        return;
                    }
                    let Some(canvas) = appwindow.active_tab_canvas() else {
                        return;
                    };
                    appwindow
                        .engine_config()
                        .write()
                        .pens_config
                        .typewriter_config
                        .text_style
                        .alignment = TextAlignment::Fill;
                    let widget_flags = canvas
                        .engine_mut()
                        .text_selection_change_style(|style| style.alignment = TextAlignment::Fill);
                    appwindow.handle_widget_flags(widget_flags, &canvas);
                }
            ));

        // Text -> Handwriting
        self.refresh_handwriting_fonts(None);

        imp.handwriting_style_dropdown.connect_selected_notify(clone!(
            #[weak(rename_to = typewriterpage)]
            self,
            move |dd| {
                typewriterpage
                    .imp()
                    .handwriting_delete_font_button
                    .set_visible(dd.selected() >= 3);
            }
        ));

        imp.convert_to_handwriting_button.connect_clicked(clone!(
            #[weak(rename_to = typewriterpage)]
            self,
            #[weak]
            appwindow,
            move |_| {
                typewriterpage.convert_active_text_to_handwriting(&appwindow);
            }
        ));

        imp.handwriting_options_popover.connect_show(clone!(
            #[weak(rename_to = typewriterpage)]
            self,
            move |_| {
                typewriterpage.refresh_handwriting_fonts(None);
            }
        ));

        imp.handwriting_record_button.connect_clicked(clone!(
            #[weak(rename_to = typewriterpage)]
            self,
            #[weak]
            appwindow,
            move |_| {
                let imp = typewriterpage.imp();
                imp.handwriting_options_popover.popdown();
                let idx = imp.handwriting_style_dropdown.selected() as usize;
                let existing = if idx >= 3 {
                    imp.custom_fonts.borrow().get(idx - 3).cloned()
                } else {
                    None
                };
                let page_weak = typewriterpage.downgrade();
                let on_saved: Rc<dyn Fn(Option<String>)> = Rc::new(move |saved_name| {
                    if let Some(page) = page_weak.upgrade() {
                        page.refresh_handwriting_fonts(saved_name.as_deref());
                    }
                });
                crate::templatespanel::open_handwriting_recorder_dialog(
                    &appwindow,
                    existing,
                    on_saved,
                );
            }
        ));

        imp.handwriting_delete_font_button.connect_clicked(clone!(
            #[weak(rename_to = typewriterpage)]
            self,
            move |_| {
                let imp = typewriterpage.imp();
                let idx = imp.handwriting_style_dropdown.selected() as usize;
                if idx < 3 {
                    return;
                }
                let path_opt = imp.custom_fonts.borrow().get(idx - 3).map(|(p, _)| p.clone());
                if let Some(path) = path_opt {
                    if let Err(e) = std::fs::remove_file(&path) {
                        tracing::error!("Failed to remove custom font '{}': {e:?}", path.display());
                    }
                    typewriterpage.refresh_handwriting_fonts(None);
                    imp.handwriting_style_dropdown.set_selected(0);
                }
            }
        ));
    }

    pub(crate) fn refresh_handwriting_fonts(&self, select_name: Option<&str>) {
        let imp = self.imp();
        let prev_idx = imp.handwriting_style_dropdown.selected();
        let fonts = crate::templatespanel::load_custom_fonts();
        let mut labels = vec![
            "Schreibschrift (verbunden)".to_string(),
            "Druckschrift (gerade)".to_string(),
            "Füller / Kalligrafie".to_string(),
        ];
        for (_, f) in &fonts {
            labels.push(format!("★ {}", f.name));
        }
        let target_idx = if let Some(name) = select_name {
            fonts
                .iter()
                .position(|(_, f)| f.name == name)
                .map(|i| (3 + i) as u32)
                .unwrap_or(prev_idx.min((labels.len() - 1) as u32))
        } else {
            prev_idx.min((labels.len() - 1) as u32)
        };
        *imp.custom_fonts.borrow_mut() = fonts;
        let str_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        imp.handwriting_style_dropdown
            .set_model(Some(&StringList::new(&str_refs)));
        imp.handwriting_style_dropdown.set_selected(target_idx);
        imp.handwriting_delete_font_button
            .set_visible(target_idx >= 3);
    }

    fn convert_active_text_to_handwriting(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        let Some(canvas) = appwindow.active_tab_canvas() else {
            appwindow
                .overlays()
                .dispatch_toast_error("Kein aktives Dokument gefunden.");
            return;
        };

        let selected = imp.handwriting_style_dropdown.selected() as usize;
        let fonts = imp.custom_fonts.borrow();
        let (hw_style, custom_font_owned) = if selected >= 3 {
            (
                HandwritingStyle::Print,
                fonts.get(selected - 3).map(|(_, f)| f.clone()),
            )
        } else {
            let st = match selected {
                1 => HandwritingStyle::Print,
                2 => HandwritingStyle::Fountain,
                _ => HandwritingStyle::Cursive,
            };
            (st, None)
        };
        drop(fonts);

        let use_active_brush_style = imp.handwriting_use_pen_checkbutton.is_active();
        let res = match canvas.try_engine_mut() {
            Ok(mut engine) => engine.convert_active_text_to_handwriting(
                hw_style,
                custom_font_owned.as_ref(),
                use_active_brush_style,
            ),
            Err(_) => Err(anyhow::anyhow!("Dokument ist gerade beschäftigt.")),
        };
        match res {
            Ok(wf) => {
                appwindow.handle_widget_flags(wf, &canvas);
                appwindow.overlays().dispatch_toast_text(
                    "Text in Handschrift umgewandelt.",
                    crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
                );
            }
            Err(e) => {
                appwindow
                    .overlays()
                    .dispatch_toast_error(&format!("{e}"));
            }
        }
    }

    pub(crate) fn refresh_ui(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        imp.refreshing.set(true);

        let typewriter_config = appwindow
            .engine_config()
            .read()
            .pens_config
            .typewriter_config
            .clone();

        imp.font_size_spinbutton
            .set_value(typewriter_config.text_style.font_size);

        imp.markdown_togglebutton
            .set_active(typewriter_config.text_style.markdown_enabled);

        self.set_alignment(typewriter_config.text_style.alignment);
        imp.refreshing.set(false);
    }
}
