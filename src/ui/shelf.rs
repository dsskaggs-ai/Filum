use super::*;

#[derive(Clone)]
pub(super) struct Shelf {
    pub(super) root: gtk::Box,
    content: gtk::Box,
    count: gtk::Label,
    drag: gtk::Button,
    more: gtk::MenuButton,
    detach: Option<gtk::Button>,
}

pub(super) struct ShelfWindow {
    pub(super) window: gtk::Window,
    shelf: Shelf,
}

impl Shelf {
    pub(super) fn new(embedded: bool) -> Self {
        let root = vbox(8);
        style(&root, "shelf");
        let toolbar = hbox(8);
        let emblem = image("mail-attachment-symbolic", 17);
        style(&emblem, "shelf-icon");
        toolbar.pack_start(&emblem, false, false, 0);
        toolbar.pack_start(&label("Drop Shelf", "shelf-title"), false, false, 0);
        let count = label("0 items", "shelf-count");
        toolbar.pack_start(&count, false, false, 3);
        let more = gtk::MenuButton::new();
        more.add(&image("view-more-symbolic", 16));
        more.set_tooltip_text(Some("Shelf actions"));
        if let Some(accessible) = more.accessible() {
            accessible.set_name("Shelf actions");
        }
        style(&more, "icon-button");
        toolbar.pack_end(&more, false, false, 0);
        let detach = embedded.then(|| {
            let button = icon_button("window-new-symbolic", "Open floating shelf (Ctrl+S)");
            style(&button, "outlined");
            toolbar.pack_end(&button, false, false, 0);
            button
        });
        let drag = action("edit-copy-symbolic", "Drag all", "outlined");
        drag.set_tooltip_text(Some("Drag all shelved items into a folder or another app"));
        toolbar.pack_end(&drag, false, false, 0);
        root.pack_start(&toolbar, false, false, 0);
        let content = hbox(7);
        style(&content, "shelf-content");
        let shelf_scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        shelf_scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
        shelf_scroll.add(&content);
        root.pack_start(&shelf_scroll, true, true, 0);
        Self {
            root,
            content,
            count,
            drag,
            more,
            detach,
        }
    }

    pub(super) fn connect(&self, app: &Rc<App>) {
        self.root.drag_dest_set(
            gtk::DestDefaults::ALL,
            &uri_targets(),
            gdk::DragAction::COPY,
        );
        let weak = Rc::downgrade(app);
        self.root
            .connect_drag_data_received(move |_, context, _, _, data, _, time| {
                let paths = dropped_paths(data);
                let accepted = !paths.is_empty() && weak.upgrade().is_some();
                context.drag_finish(accepted, false, time);
                if let Some(app) = weak.upgrade() {
                    if accepted {
                        app.add_to_shelf(paths);
                    } else {
                        app.message("Drop local or mounted files onto the shelf.", true);
                    }
                }
            });
        self.drag.drag_source_set(
            gdk::ModifierType::BUTTON1_MASK,
            &uri_targets(),
            gdk::DragAction::COPY,
        );
        let weak = Rc::downgrade(app);
        self.drag.connect_drag_data_get(move |_, _, data, _, _| {
            if let Some(app) = weak.upgrade() {
                set_uris(data, &app.shelf_paths());
            }
        });
        self.drag.connect_drag_begin(|_, context| {
            context.drag_set_icon_name("edit-copy-symbolic", 0, 0)
        });
        let menu = gtk::Menu::new();
        let weak = Rc::downgrade(app);
        menu_item(&menu, "Move all to folder…", move || {
            if let Some(app) = weak.upgrade() {
                app.picker(app.shelf_paths(), true);
            }
        });
        let weak = Rc::downgrade(app);
        menu_item(&menu, "Copy all to folder…", move || {
            if let Some(app) = weak.upgrade() {
                app.picker(app.shelf_paths(), false);
            }
        });
        let weak = Rc::downgrade(app);
        menu_item(&menu, "Clear shelf", move || {
            if let Some(app) = weak.upgrade() {
                app.preferences.borrow_mut().shelf.clear();
                app.render_shelf();
                app.save();
            }
        });
        menu.show_all();
        self.more.set_popup(Some(&menu));
        if let Some(button) = &self.detach {
            let weak = Rc::downgrade(app);
            button.connect_clicked(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.detach_shelf();
                }
            });
        }
    }

    fn render(&self, app: &Rc<App>, paths: &[PathBuf]) {
        clear(&self.content);
        self.count.set_text(&format!(
            "{} {}",
            paths.len(),
            if paths.len() == 1 { "item" } else { "items" }
        ));
        self.drag.set_sensitive(!paths.is_empty());
        self.more.set_sensitive(!paths.is_empty());
        if paths.is_empty() {
            let prompt = hbox(8);
            prompt.pack_start(&image("list-add-symbolic", 16), false, false, 0);
            prompt.pack_start(
                &label("Drop files here to collect them for later", "muted"),
                false,
                false,
                0,
            );
            style(&prompt, "shelf-prompt");
            self.content.pack_start(&prompt, false, false, 0);
        }
        for path in paths {
            let name = files::name(path);
            let chip = hbox(5);
            style(&chip, "chip");
            let handle = action("text-x-generic-symbolic", &name, "chip-handle");
            handle.set_tooltip_text(Some(&path.to_string_lossy()));
            chip.pack_start(&handle, false, false, 0);
            let remove = icon_button("window-close-symbolic", "Remove from shelf");
            style(&remove, "mini");
            chip.pack_start(&remove, false, false, 0);

            handle.drag_source_set(
                gdk::ModifierType::BUTTON1_MASK,
                &uri_targets(),
                gdk::DragAction::COPY,
            );
            let source = path.clone();
            handle.connect_drag_data_get(move |_, _, data, _, _| {
                set_uris(data, std::slice::from_ref(&source))
            });
            handle.connect_drag_begin(|_, context| {
                context.drag_set_icon_name("text-x-generic-symbolic", 0, 0)
            });
            let weak = Rc::downgrade(app);
            let source = path.clone();
            remove.connect_clicked(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.remove_from_shelf(&source);
                }
            });
            let weak = Rc::downgrade(app);
            let source = path.clone();
            handle.connect_clicked(move |_| {
                if let Some(app) = weak.upgrade() {
                    let menu = gtk::Menu::new();
                    let weak = Rc::downgrade(&app);
                    let path = source.clone();
                    menu_item(&menu, "Move to folder…", move || {
                        if let Some(app) = weak.upgrade() {
                            app.picker(vec![path.clone()], true);
                        }
                    });
                    let weak = Rc::downgrade(&app);
                    let path = source.clone();
                    menu_item(&menu, "Copy to folder…", move || {
                        if let Some(app) = weak.upgrade() {
                            app.picker(vec![path.clone()], false);
                        }
                    });
                    menu.show_all();
                    menu.popup_at_pointer(None);
                }
            });
            self.content.pack_start(&chip, false, false, 0);
        }
        self.content.show_all();
    }
}

impl App {
    fn shelf_paths(&self) -> Vec<PathBuf> {
        self.preferences
            .borrow()
            .shelf
            .iter()
            .filter_map(|value| path_from_uri(value))
            .collect()
    }

    pub(super) fn render_shelf(self: &Rc<Self>) {
        let paths = self.shelf_paths();
        self.shelf.render(self, &paths);
        if let Some(window) = self.detachable.borrow().as_ref() {
            window.shelf.render(self, &paths);
        }
    }

    pub(super) fn add_to_shelf(self: &Rc<Self>, paths: impl IntoIterator<Item = PathBuf>) {
        let mut prefs = self.preferences.borrow_mut();
        let old_len = prefs.shelf.len();
        for path in paths {
            let value = uri(&path);
            if !prefs.shelf.contains(&value) {
                prefs.shelf.push(value);
            }
        }
        let added = prefs.shelf.len() - old_len;
        drop(prefs);
        if added > 0 {
            self.message(
                &format!(
                    "Added {added} {} to the shelf.",
                    if added == 1 { "item" } else { "items" }
                ),
                false,
            );
            self.render_shelf();
            self.save();
        }
    }

    fn remove_from_shelf(self: &Rc<Self>, path: &Path) {
        let value = uri(path);
        self.preferences
            .borrow_mut()
            .shelf
            .retain(|item| item != &value);
        self.render_shelf();
        self.save();
    }

    pub(super) fn detach_shelf(self: &Rc<Self>) {
        if let Some(shelf) = self.detachable.borrow().as_ref() {
            shelf.window.present();
            return;
        }
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_title("Filum Drop Shelf");
        window.set_role("filum-drop-shelf");
        if let Some(application) = self.window.application() {
            window.set_application(Some(&application));
        }
        window.set_type_hint(gdk::WindowTypeHint::Utility);
        window.set_keep_above(true);
        window.set_default_size(480, 125);
        window.set_resizable(true);
        style(&window, "filum");
        let shelf = Shelf::new(false);
        shelf.connect(self);
        window.add(&shelf.root);
        let weak = Rc::downgrade(self);
        window.connect_delete_event(move |_, _| {
            if let Some(app) = weak.upgrade() {
                app.detachable.replace(None);
            }
            glib::Propagation::Proceed
        });
        window.show_all();
        shelf.render(self, &self.shelf_paths());
        self.detachable.replace(Some(ShelfWindow { window, shelf }));
    }
}
