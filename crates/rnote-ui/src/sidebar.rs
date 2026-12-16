// Imports
use crate::{
    RnAppMenu, RnAppWindow, RnPagesPanel, RnSettingsPanel, RnTemplatesPanel, RnWorkspaceBrowser,
};
use gettextrs::gettext;
use gtk4::{
    Button, CompositeTemplate, Widget, glib, glib::clone, prelude::*, subclass::prelude::*,
};

mod imp {
    use super::*;

    #[derive(Debug, CompositeTemplate, Default)]
    #[template(resource = "/com/github/flxzt/rnote/ui/sidebar.ui")]
    pub(crate) struct RnSidebar {
        #[template_child]
        pub(crate) headerbar: TemplateChild<adw::HeaderBar>,
        #[template_child]
        pub(crate) left_close_button: TemplateChild<Button>,
        #[template_child]
        pub(crate) right_close_button: TemplateChild<Button>,
        #[template_child]
        pub(crate) appmenu: TemplateChild<RnAppMenu>,
        #[template_child]
        pub(crate) sidebar_stack: TemplateChild<adw::ViewStack>,
        #[template_child]
        pub(crate) workspacebrowser: TemplateChild<RnWorkspaceBrowser>,
        #[template_child]
        pub(crate) settings_panel: TemplateChild<RnSettingsPanel>,
        pub(crate) pages_panel: RnPagesPanel,
        pub(crate) templates_panel: RnTemplatesPanel,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnSidebar {
        const NAME: &'static str = "RnSidebar";
        type Type = super::RnSidebar;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for RnSidebar {
        fn constructed(&self) {
            self.parent_constructed();
            self.sidebar_stack.add_titled_with_icon(
                &self.pages_panel,
                Some("pages_page"),
                &gettext("Pages"),
                "view-paged-symbolic",
            );
            self.sidebar_stack.add_titled_with_icon(
                &self.templates_panel,
                Some("templates_page"),
                "Vorlagen",
                "insert-object-symbolic",
            );
        }

        fn dispose(&self) {
            self.dispose_template();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for RnSidebar {}
}

glib::wrapper! {
    pub(crate) struct RnSidebar(ObjectSubclass<imp::RnSidebar>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnSidebar {
    fn default() -> Self {
        Self::new()
    }
}

impl RnSidebar {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn headerbar(&self) -> adw::HeaderBar {
        self.imp().headerbar.get()
    }

    pub(crate) fn left_close_button(&self) -> Button {
        self.imp().left_close_button.get()
    }

    pub(crate) fn right_close_button(&self) -> Button {
        self.imp().right_close_button.get()
    }

    pub(crate) fn appmenu(&self) -> RnAppMenu {
        self.imp().appmenu.get()
    }

    pub(crate) fn sidebar_stack(&self) -> adw::ViewStack {
        self.imp().sidebar_stack.get()
    }

    pub(crate) fn workspacebrowser(&self) -> RnWorkspaceBrowser {
        self.imp().workspacebrowser.get()
    }

    pub(crate) fn settings_panel(&self) -> RnSettingsPanel {
        self.imp().settings_panel.get()
    }

    pub(crate) fn pages_panel(&self) -> RnPagesPanel {
        self.imp().pages_panel.clone()
    }

    pub(crate) fn templates_panel(&self) -> RnTemplatesPanel {
        self.imp().templates_panel.clone()
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();

        imp.appmenu.get().init(appwindow);
        imp.workspacebrowser.get().init(appwindow);
        imp.settings_panel.get().init(appwindow);
        imp.pages_panel.init(appwindow);
        imp.templates_panel.init(appwindow);

        imp.sidebar_stack.connect_visible_child_name_notify(clone!(
            #[weak(rename_to = sidebar)]
            self,
            move |stack| {
                match stack.visible_child_name().as_deref() {
                    Some("pages_page") => sidebar.pages_panel().refresh(),
                    Some("templates_page") => sidebar.templates_panel().refresh_custom_templates(),
                    _ => {}
                }
            }
        ));

        imp.left_close_button.connect_clicked(clone!(
            #[weak]
            appwindow,
            move |_| {
                appwindow.split_view().set_show_sidebar(false);
            }
        ));
        imp.right_close_button.connect_clicked(clone!(
            #[weak]
            appwindow,
            move |_| {
                appwindow.split_view().set_show_sidebar(false);
            }
        ));
    }
}
