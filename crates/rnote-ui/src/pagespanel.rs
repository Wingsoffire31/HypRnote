use crate::appwindow::RnAppWindow;
use adw::prelude::*;
use gettextrs::gettext;
use gtk4::{
    Box as GtkBox, Button, ContentFit, DropDown, Entry, Label, Orientation, Picture, PolicyType,
    Revealer, RevealerTransitionType, ScrolledWindow, Separator, StringList, ToggleButton, gdk,
    glib, glib::clone, subclass::prelude::*,
};
use rnote_engine::document::PageBookmark;
use std::cell::{Cell, RefCell};

const BOOKMARK_COLORS: &[(&str, Option<&str>)] = &[
    ("Standard", None),
    ("Rot", Some("#e01b24")),
    ("Blau", Some("#3584e4")),
    ("Grün", Some("#2ec27e")),
    ("Gelb", Some("#f5c211")),
    ("Lila", Some("#9141ac")),
];

mod imp {
    use super::*;

    #[derive(Debug)]
    pub(crate) struct RnPagesPanel {
        pub(crate) appwindow: glib::WeakRef<RnAppWindow>,
        pub(crate) generation: Cell<u64>,
        pub(crate) only_bookmarks: Cell<bool>,
        pub(crate) page_labels: RefCell<Vec<(usize, Label)>>,

        pub(crate) bookmark_revealer: Revealer,
        pub(crate) bookmark_title_entry: Entry,
        pub(crate) bookmark_color_dropdown: DropDown,
        pub(crate) only_bookmarks_btn: ToggleButton,
        pub(crate) refresh_btn: Button,
        pub(crate) bookmarks_header: Label,
        pub(crate) bookmarks_box: GtkBox,
        pub(crate) pages_box: GtkBox,
        pub(crate) pages_scroller: ScrolledWindow,
    }

    impl Default for RnPagesPanel {
        fn default() -> Self {
            Self {
                appwindow: glib::WeakRef::new(),
                generation: Cell::new(0),
                only_bookmarks: Cell::new(false),
                page_labels: RefCell::new(Vec::new()),

                bookmark_revealer: Revealer::new(),
                bookmark_title_entry: Entry::new(),
                bookmark_color_dropdown: DropDown::new(
                    None::<StringList>,
                    None::<gtk4::Expression>,
                ),
                only_bookmarks_btn: ToggleButton::new(),
                refresh_btn: Button::from_icon_name("view-refresh-symbolic"),
                bookmarks_header: Label::new(Some(&gettext("Bookmarks"))),
                bookmarks_box: GtkBox::new(Orientation::Vertical, 4),
                pages_box: GtkBox::new(Orientation::Vertical, 10),
                pages_scroller: ScrolledWindow::new(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnPagesPanel {
        const NAME: &'static str = "RnPagesPanel";
        type Type = super::RnPagesPanel;
        type ParentType = GtkBox;
    }

    impl ObjectImpl for RnPagesPanel {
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

    impl WidgetImpl for RnPagesPanel {}
    impl BoxImpl for RnPagesPanel {}
}

glib::wrapper! {
    pub(crate) struct RnPagesPanel(ObjectSubclass<imp::RnPagesPanel>)
        @extends gtk4::Box, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget, gtk4::Orientable;
}

impl Default for RnPagesPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl RnPagesPanel {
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

        let title = Label::new(Some(&gettext("Pages & Bookmarks")));
        title.set_xalign(0.0);
        title.set_hexpand(true);
        title.add_css_class("heading");

        let add_bm_toggle = ToggleButton::new();
        add_bm_toggle.set_icon_name("starred-symbolic");
        add_bm_toggle.set_tooltip_text(Some("Lesezeichen für aktuelle Seite hinzufügen"));
        add_bm_toggle.add_css_class("flat");

        imp.only_bookmarks_btn
            .set_icon_name("workspacelistentryicon-bookmark-symbolic");
        imp.only_bookmarks_btn
            .set_tooltip_text(Some("Nur Seiten mit Lesezeichen anzeigen"));
        imp.only_bookmarks_btn.add_css_class("flat");

        imp.refresh_btn
            .set_tooltip_text(Some("Seitenübersicht aktualisieren"));
        imp.refresh_btn.add_css_class("flat");

        toolbar.append(&title);
        toolbar.append(&add_bm_toggle);
        toolbar.append(&imp.only_bookmarks_btn);
        toolbar.append(&imp.refresh_btn);
        self.append(&toolbar);

        // Collapsible add-bookmark bar
        let bm_form = GtkBox::new(Orientation::Vertical, 6);
        bm_form.set_margin_start(10);
        bm_form.set_margin_end(10);
        bm_form.set_margin_bottom(8);

        imp.bookmark_title_entry
            .set_placeholder_text(Some("Titel für Lesezeichen (z. B. Klausurrelevant)"));
        imp.bookmark_title_entry.set_hexpand(true);

        let color_names: Vec<&str> = BOOKMARK_COLORS.iter().map(|(n, _)| *n).collect();
        imp.bookmark_color_dropdown
            .set_model(Some(&StringList::new(&color_names)));
        imp.bookmark_color_dropdown.set_selected(0);

        let save_bm_btn = Button::with_label("Speichern");
        save_bm_btn.add_css_class("suggested-action");

        let bm_row = GtkBox::new(Orientation::Horizontal, 6);
        bm_row.append(&imp.bookmark_color_dropdown);
        bm_row.append(&save_bm_btn);

        bm_form.append(&imp.bookmark_title_entry);
        bm_form.append(&bm_row);

        imp.bookmark_revealer
            .set_transition_type(RevealerTransitionType::SlideDown);
        imp.bookmark_revealer.set_reveal_child(false);
        imp.bookmark_revealer.set_child(Some(&bm_form));
        self.append(&imp.bookmark_revealer);

        add_bm_toggle
            .bind_property("active", &imp.bookmark_revealer, "reveal-child")
            .bidirectional()
            .sync_create()
            .build();

        self.append(&Separator::new(Orientation::Horizontal));

        // Main scroller
        let content = GtkBox::new(Orientation::Vertical, 8);
        content.set_margin_top(8);
        content.set_margin_bottom(12);
        content.set_margin_start(10);
        content.set_margin_end(10);

        imp.bookmarks_header.set_xalign(0.0);
        imp.bookmarks_header.add_css_class("heading");
        imp.bookmarks_header.set_visible(false);
        imp.bookmarks_box.set_visible(false);

        let thumbs_header = Label::new(Some("Seitenübersicht"));
        thumbs_header.set_xalign(0.0);
        thumbs_header.add_css_class("heading");

        content.append(&imp.bookmarks_header);
        content.append(&imp.bookmarks_box);
        content.append(&thumbs_header);
        content.append(&imp.pages_box);

        imp.pages_scroller.set_vexpand(true);
        imp.pages_scroller
            .set_policy(PolicyType::Never, PolicyType::Automatic);
        imp.pages_scroller.set_child(Some(&content));
        self.append(&imp.pages_scroller);

        // Signal wiring
        imp.refresh_btn.connect_clicked(clone!(
            #[weak(rename_to = panel)]
            self,
            move |_| {
                panel.refresh();
            }
        ));

        imp.only_bookmarks_btn.connect_toggled(clone!(
            #[weak(rename_to = panel)]
            self,
            move |btn| {
                panel.imp().only_bookmarks.set(btn.is_active());
                panel.refresh();
            }
        ));

        let save_handler = clone!(
            #[weak(rename_to = panel)]
            self,
            #[weak]
            add_bm_toggle,
            move || {
                panel.save_current_page_bookmark();
                add_bm_toggle.set_active(false);
            }
        );

        save_bm_btn.connect_clicked({
            let save_handler = save_handler.clone();
            move |_| save_handler()
        });
        imp.bookmark_title_entry.connect_activate(move |_| save_handler());
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        self.imp().appwindow.set(Some(appwindow));
    }

    fn save_current_page_bookmark(&self) {
        let imp = self.imp();
        let Some(appwindow) = imp.appwindow.upgrade() else {
            return;
        };
        let Some(canvas) = appwindow.active_tab_canvas() else {
            return;
        };
        let (current_page, _) = canvas.engine_ref().current_page_info();
        let raw_title = imp.bookmark_title_entry.text().trim().to_string();
        let title = if raw_title.is_empty() {
            format!("Seite {current_page}")
        } else {
            raw_title
        };
        let color_idx = imp.bookmark_color_dropdown.selected() as usize;
        let color = BOOKMARK_COLORS
            .get(color_idx)
            .and_then(|(_, c)| c.map(|s| s.to_string()));

        let widget_flags = canvas.engine_mut().set_bookmark(current_page, title, color);
        canvas.emit_handle_widget_flags(widget_flags);
        imp.bookmark_title_entry.set_text("");
        self.refresh();
    }

    fn update_active_page(&self, active_page: usize) {
        for (page_num, lbl) in self.imp().page_labels.borrow().iter() {
            if *page_num == active_page {
                lbl.remove_css_class("caption");
                lbl.add_css_class("heading");
                lbl.add_css_class("accent");
            } else {
                lbl.remove_css_class("heading");
                lbl.remove_css_class("accent");
                lbl.add_css_class("caption");
            }
        }
    }

    pub(crate) fn refresh(&self) {
        let imp = self.imp();
        let generation = imp.generation.get().wrapping_add(1);
        imp.generation.set(generation);
        imp.page_labels.borrow_mut().clear();

        while let Some(child) = imp.bookmarks_box.first_child() {
            imp.bookmarks_box.remove(&child);
        }
        while let Some(child) = imp.pages_box.first_child() {
            imp.pages_box.remove(&child);
        }

        let Some(appwindow) = imp.appwindow.upgrade() else {
            return;
        };
        let Some(canvas) = appwindow.active_tab_canvas() else {
            imp.bookmarks_header.set_visible(false);
            imp.bookmarks_box.set_visible(false);
            return;
        };

        let (current_page, total_pages, bookmarks): (usize, usize, Vec<PageBookmark>) = {
            let engine = canvas.engine_ref();
            let (c, t) = engine.current_page_info();
            (c, t, engine.bookmarks().to_vec())
        };

        // Bookmarks list
        let has_bookmarks = !bookmarks.is_empty();
        imp.bookmarks_header.set_visible(has_bookmarks);
        imp.bookmarks_box.set_visible(has_bookmarks);

        for bm in &bookmarks {
            let row = GtkBox::new(Orientation::Horizontal, 4);
            let jump_btn = Button::new();
            jump_btn.set_hexpand(true);
            jump_btn.add_css_class("flat");

            let btn_content = GtkBox::new(Orientation::Horizontal, 6);
            if let Some(hex) = &bm.color {
                let dot = Label::new(Some("●"));
                dot.set_markup(&format!(
                    "<span foreground=\"{}\">●</span>",
                    glib::markup_escape_text(hex)
                ));
                btn_content.append(&dot);
            } else {
                let star = Label::new(Some("★"));
                btn_content.append(&star);
            }
            let lbl = Label::new(Some(&format!("S. {}: {}", bm.page, bm.title)));
            lbl.set_xalign(0.0);
            lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            lbl.set_hexpand(true);
            btn_content.append(&lbl);
            jump_btn.set_child(Some(&btn_content));

            let bm_page = bm.page;
            jump_btn.connect_clicked(clone!(
                #[weak(rename_to = panel)]
                self,
                #[weak]
                appwindow,
                move |_| {
                    appwindow.jump_to_page(bm_page);
                    panel.update_active_page(bm_page);
                }
            ));

            let del_btn = Button::from_icon_name("window-close-symbolic");
            del_btn.set_tooltip_text(Some("Lesezeichen entfernen"));
            del_btn.add_css_class("flat");
            del_btn.connect_clicked(clone!(
                #[weak(rename_to = panel)]
                self,
                #[weak]
                appwindow,
                move |_| {
                    if let Some(canvas) = appwindow.active_tab_canvas() {
                        let wf = canvas.engine_mut().remove_bookmark(bm_page);
                        canvas.emit_handle_widget_flags(wf);
                        panel.refresh();
                    }
                }
            ));

            row.append(&jump_btn);
            row.append(&del_btn);
            imp.bookmarks_box.append(&row);
        }

        // Thumbnails
        let only_bm = imp.only_bookmarks.get();
        let mut jobs: Vec<(usize, Picture)> = Vec::new();
        for page_idx in 0..total_pages {
            let page_num = page_idx + 1;
            let bm_opt = bookmarks.iter().find(|b| b.page == page_num);
            if only_bm && bm_opt.is_none() {
                continue;
            }

            let card = GtkBox::new(Orientation::Vertical, 4);
            card.add_css_class("card");
            card.set_margin_bottom(2);

            let top_row = GtkBox::new(Orientation::Horizontal, 4);
            top_row.set_margin_top(6);
            top_row.set_margin_start(8);
            top_row.set_margin_end(6);

            let page_label_text = if let Some(bm) = bm_opt {
                format!("Seite {page_num} • {}", bm.title)
            } else {
                format!("Seite {page_num}")
            };
            let page_lbl = Label::new(Some(&page_label_text));
            page_lbl.set_xalign(0.0);
            page_lbl.set_hexpand(true);
            page_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            if page_num == current_page {
                page_lbl.add_css_class("heading");
                page_lbl.add_css_class("accent");
            } else {
                page_lbl.add_css_class("caption");
            }

            let is_bookmarked = bm_opt.is_some();
            let star_btn = Button::from_icon_name(if is_bookmarked {
                "starred-symbolic"
            } else {
                "non-starred-symbolic"
            });
            star_btn.set_tooltip_text(Some(if is_bookmarked {
                "Lesezeichen entfernen"
            } else {
                "Lesezeichen setzen"
            }));
            star_btn.add_css_class("flat");
            star_btn.connect_clicked(clone!(
                #[weak(rename_to = panel)]
                self,
                #[weak]
                appwindow,
                move |_| {
                    if let Some(canvas) = appwindow.active_tab_canvas() {
                        let wf = if is_bookmarked {
                            canvas.engine_mut().remove_bookmark(page_num)
                        } else {
                            canvas.engine_mut().set_bookmark(
                                page_num,
                                format!("Seite {page_num}"),
                                None,
                            )
                        };
                        canvas.emit_handle_widget_flags(wf);
                        panel.refresh();
                    }
                }
            ));

            top_row.append(&page_lbl);
            top_row.append(&star_btn);

            let picture = Picture::new();
            picture.set_content_fit(ContentFit::Contain);
            picture.set_can_shrink(true);
            picture.set_size_request(180, 140);

            let thumb_btn = Button::new();
            thumb_btn.add_css_class("flat");
            thumb_btn.set_margin_bottom(6);
            thumb_btn.set_margin_start(6);
            thumb_btn.set_margin_end(6);
            thumb_btn.set_child(Some(&picture));
            thumb_btn.set_tooltip_text(Some(&format!("Zu Seite {page_num} springen")));
            thumb_btn.connect_clicked(clone!(
                #[weak(rename_to = panel)]
                self,
                #[weak]
                appwindow,
                move |_| {
                    appwindow.jump_to_page(page_num);
                    panel.update_active_page(page_num);
                }
            ));

            imp.page_labels
                .borrow_mut()
                .push((page_num, page_lbl.clone()));
            card.append(&top_row);
            card.append(&thumb_btn);
            imp.pages_box.append(&card);

            jobs.push((page_idx, picture));
        }

        if jobs.is_empty() {
            let empty_lbl = Label::new(Some(if only_bm {
                "Keine Lesezeichen vorhanden."
            } else {
                "Keine Seiten vorhanden."
            }));
            empty_lbl.add_css_class("dim-label");
            empty_lbl.set_margin_top(16);
            imp.pages_box.append(&empty_lbl);
            return;
        }

        // Load thumbnails sequentially in background for this generation to keep UI snappy.
        let panel_weak = self.downgrade();
        let canvas_weak = canvas.downgrade();
        glib::spawn_future_local(async move {
            for (page_idx, picture) in jobs {
                let Some(panel) = panel_weak.upgrade() else {
                    return;
                };
                if panel.imp().generation.get() != generation {
                    return;
                }
                let Some(canvas) = canvas_weak.upgrade() else {
                    return;
                };
                let rx = canvas
                    .engine_ref()
                    .export_doc_page_thumbnail_png(page_idx, 240.0);
                if let Ok(Ok(bytes)) = rx.await {
                    if panel.imp().generation.get() != generation {
                        return;
                    }
                    if let Ok(texture) = gdk::Texture::from_bytes(&glib::Bytes::from(&bytes)) {
                        picture.set_paintable(Some(&texture));
                    }
                }
            }
        });
    }
}
