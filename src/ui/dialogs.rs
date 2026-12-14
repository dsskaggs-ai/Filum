use super::*;

pub fn notice(parent: &impl IsA<gtk::Window>, title: &str, details: &str, error: bool) {
    let dialog = gtk::MessageDialog::new(
        Some(parent),
        gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
        if error {
            gtk::MessageType::Warning
        } else {
            gtk::MessageType::Info
        },
        gtk::ButtonsType::Close,
        title,
    );
    style(&dialog, "filum");
    if !details.is_empty() {
        dialog.set_secondary_text(Some(details));
    }
    dialog.connect_response(|dialog, _| dialog.close());
    dialog.show();
}

pub fn new_folder(parent: &impl IsA<gtk::Window>, base: PathBuf, done: impl Fn(PathBuf) + 'static) {
    let dialog = gtk::Dialog::with_buttons(
        Some("New folder"),
        Some(parent),
        gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
        &[
            ("Cancel", gtk::ResponseType::Cancel),
            ("Create", gtk::ResponseType::Accept),
        ],
    );
    style(&dialog, "filum");
    dialog.set_default_response(gtk::ResponseType::Accept);
    let area = dialog.content_area();
    area.set_border_width(16);
    area.set_spacing(8);
    let input = gtk::Entry::new();
    input.set_placeholder_text(Some("Folder name"));
    input.set_activates_default(true);
    let error = label("", "error");
    area.pack_start(&input, false, false, 0);
    area.pack_start(&error, false, false, 0);
    dialog.connect_response(move |dialog, response| {
        if response != gtk::ResponseType::Accept {
            dialog.close();
            return;
        }
        let text = input.text();
        if text.trim().is_empty()
            || text.as_str() == "."
            || text.as_str() == ".."
            || text.contains('/')
        {
            error.set_text("Enter a single folder name.");
            return;
        }
        let path = base.join(text.as_str());
        match fs::create_dir(&path) {
            Ok(()) => {
                dialog.close();
                done(path);
            }
            Err(failure) => error.set_text(&failure.to_string()),
        }
    });
    dialog.show_all();
}

impl App {
    pub(super) fn picker(self: &Rc<Self>, paths: Vec<PathBuf>, moving: bool) {
        if paths.is_empty() {
            return;
        }
        if self.transfer_busy.get() {
            self.message("A file transfer is already running.", true);
            return;
        }
        let mut shortcuts = places()
            .into_iter()
            .map(|(name, icon, path)| (name.to_string(), icon, path))
            .collect::<Vec<_>>();
        let preferences = self.preferences.borrow();
        for path in preferences
            .favorites
            .iter()
            .filter_map(|value| path_from_uri(value))
        {
            if !shortcuts.iter().any(|(_, _, shortcut)| shortcut == &path) {
                shortcuts.push((files::name(&path), "starred-symbolic", path));
            }
        }
        for drive in self
            .remotes
            .borrow()
            .iter()
            .filter(|remote| remote.mounted())
        {
            shortcuts.push((drive.name.clone(), "drive-remote-symbolic", drive.path()));
        }
        let weak = Rc::downgrade(self);
        let sources = paths.clone();
        Picker::show(
            &self.window,
            &sources,
            self.navigation.borrow().current.clone(),
            shortcuts,
            preferences.show_hidden,
            moving,
            move |target| {
                if let Some(app) = weak.upgrade() {
                    app.transfer(paths.clone(), target, moving);
                }
            },
        );
    }

    pub(super) fn cloud_dialog(self: &Rc<Self>) {
        if !cloud::installed() {
            notice(
                &self.window,
                "Install rclone to connect a drive",
                "On Omarchy, run sudo pacman -S rclone fuse3, then come back to Add cloud drive.",
                false,
            );
            return;
        }
        let dialog = gtk::Dialog::with_buttons(
            Some("Add cloud drive"),
            Some(&self.window),
            gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
            &[
                ("Cancel", gtk::ResponseType::Cancel),
                ("Connect", gtk::ResponseType::Accept),
            ],
        );
        style(&dialog, "filum");
        dialog.set_default_size(400, -1);
        dialog.set_default_response(gtk::ResponseType::Accept);
        let area = dialog.content_area();
        area.set_border_width(20);
        area.set_spacing(10);
        let choices = gtk::ComboBoxText::new();
        choices.append(Some("drive"), "Google Drive");
        choices.append(Some("onedrive"), "OneDrive");
        choices.set_active_id(Some("drive"));
        let name = gtk::Entry::new();
        name.set_placeholder_text(Some("Connection name"));
        name.set_text("google-drive");
        name.set_activates_default(true);
        let description = label(
            "Filum opens rclone in a terminal to guide you through signing in.",
            "muted",
        );
        description.set_line_wrap(true);
        description.set_max_width_chars(43);
        let status = label("", "error");
        status.set_line_wrap(true);
        status.set_max_width_chars(43);
        area.pack_start(&choices, false, false, 0);
        area.pack_start(&name, false, false, 0);
        area.pack_start(&description, false, false, 0);
        area.pack_start(&status, false, false, 0);
        let name_entry = name.clone();
        choices.connect_changed(move |choices| {
            name_entry.set_text(if choices.active_id().as_deref() == Some("onedrive") {
                "onedrive"
            } else {
                "google-drive"
            });
        });
        let weak = Rc::downgrade(self);
        dialog.connect_response(move |dialog, response| {
            if response != gtk::ResponseType::Accept {
                dialog.close();
                return;
            }
            let name = name.text().trim().to_string();
            let provider = choices
                .active_id()
                .unwrap_or_else(|| "drive".into())
                .to_string();
            dialog.set_response_sensitive(gtk::ResponseType::Accept, false);
            status.set_text("");
            let dialog = dialog.downgrade();
            let weak = weak.clone();
            let status = status.clone();
            bg(
                move || cloud::configure(&provider, &name),
                move |result| {
                    let Some(dialog) = dialog.upgrade() else {
                        return;
                    };
                    match result {
                        Ok(()) => {
                            dialog.close();
                            if let Some(app) = weak.upgrade() {
                                app.message(
                                    "Finish signing in, then click Refresh cloud drives.",
                                    false,
                                );
                                app.watch_cloud();
                            }
                        }
                        Err(error) => {
                            status.set_text(&error);
                            dialog.set_response_sensitive(gtk::ResponseType::Accept, true);
                        }
                    }
                },
            );
        });
        dialog.show_all();
    }
}

struct Picker {
    dialog: glib::WeakRef<gtk::Dialog>,
    current: RefCell<PathBuf>,
    directories: RefCell<Vec<PathBuf>>,
    generation: Cell<u64>,
    ready: Cell<bool>,
    path: gtk::Entry,
    rows: gtk::ListBox,
    status: gtk::Label,
    destination: gtk::Label,
    up: gtk::Button,
    create: gtk::Button,
    hidden: bool,
}

impl Picker {
    fn show(
        parent: &gtk::ApplicationWindow,
        paths: &[PathBuf],
        initial: PathBuf,
        shortcuts: Vec<(String, &'static str, PathBuf)>,
        hidden: bool,
        moving: bool,
        confirm: impl Fn(PathBuf) + 'static,
    ) {
        let operation = if moving { "Move" } else { "Copy" };
        let dialog = gtk::Dialog::with_buttons(
            Some(&format!("{operation} to folder")),
            Some(parent),
            gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
            &[
                ("Cancel", gtk::ResponseType::Cancel),
                (
                    if moving { "Move here" } else { "Copy here" },
                    gtk::ResponseType::Accept,
                ),
            ],
        );
        style(&dialog, "filum");
        style(&dialog, "picker");
        dialog.set_default_size(695, 480);
        if let Some(button) = dialog.widget_for_response(gtk::ResponseType::Accept) {
            style(&button, "primary");
        }
        let area = dialog.content_area();
        let top = vbox(12);
        style(&top, "picker-top");
        let title = label(&format!("{operation} to folder"), "picker-title");
        top.pack_start(&title, false, false, 0);
        let source = if let [path] = paths {
            files::name(path)
        } else {
            format!("{} items", paths.len())
        };
        let source_label = label(&source, "muted");
        truncate(&source_label, 61);
        top.pack_start(&source_label, false, false, 0);
        let toolbar = hbox(6);
        let up = icon_button("go-up-symbolic", "Parent folder");
        style(&up, "outlined");
        toolbar.pack_start(&up, false, false, 0);
        let path = gtk::Entry::new();
        path.set_placeholder_text(Some("Type a folder path and press Enter"));
        toolbar.pack_start(&path, true, true, 0);
        let create = action("folder-new-symbolic", "New folder", "outlined");
        toolbar.pack_end(&create, false, false, 0);
        top.pack_start(&toolbar, false, false, 0);
        area.pack_start(&top, false, false, 0);

        let split = hbox(0);
        let sidebar = vbox(2);
        style(&sidebar, "picker-sidebar");
        sidebar.set_size_request(155, -1);
        sidebar.pack_start(&label("LOCATIONS", "section-label"), false, false, 8);
        let rows = gtk::ListBox::new();
        rows.set_selection_mode(gtk::SelectionMode::Single);
        rows.set_activate_on_single_click(false);
        style(&rows, "picker-rows");
        let placeholder = label("No subfolders here", "muted");
        placeholder.set_xalign(0.5);
        rows.set_placeholder(Some(&placeholder));
        let right = vbox(0);
        let status = label("", "picker-status");
        status.set_line_wrap(true);
        status.set_max_width_chars(54);
        right.pack_start(&status, false, false, 0);
        right.pack_start(&scroll(&rows), true, true, 0);
        split.pack_start(&scroll(&sidebar), false, false, 0);
        split.pack_start(&right, true, true, 0);
        area.pack_start(&split, true, true, 0);
        let destination = label("", "picker-destination");
        truncate(&destination, 72);
        area.pack_end(&destination, false, false, 0);

        let picker = Rc::new(Self {
            dialog: dialog.downgrade(),
            current: RefCell::new(initial.clone()),
            directories: RefCell::new(Vec::new()),
            generation: Cell::new(0),
            ready: Cell::new(false),
            path,
            rows,
            status,
            destination,
            up,
            create,
            hidden,
        });
        for (title, icon, target) in shortcuts {
            let button = action(icon, &title, "place");
            button.set_tooltip_text(Some(&target.to_string_lossy()));
            let weak = Rc::downgrade(&picker);
            button.connect_clicked(move |_| {
                if let Some(picker) = weak.upgrade() {
                    picker.load(target.clone());
                }
            });
            sidebar.pack_start(&button, false, false, 0);
        }
        let weak = Rc::downgrade(&picker);
        picker.path.connect_changed(move |input| {
            if let Some(picker) = weak.upgrade() {
                if let Some(dialog) = picker.dialog.upgrade() {
                    let current = picker.current.borrow();
                    dialog.set_response_sensitive(
                        gtk::ResponseType::Accept,
                        picker.ready.get() && input.text().as_str() == current.to_string_lossy(),
                    );
                }
            }
        });
        let weak = Rc::downgrade(&picker);
        picker.path.connect_activate(move |input| {
            if let Some(picker) = weak.upgrade() {
                let target = entered_path(&input.text(), &picker.current.borrow());
                picker.load(target);
            }
        });
        let weak = Rc::downgrade(&picker);
        picker.up.connect_clicked(move |_| {
            if let Some(picker) = weak.upgrade() {
                let parent = picker.current.borrow().parent().map(Path::to_path_buf);
                if let Some(parent) = parent {
                    picker.load(parent);
                }
            }
        });
        let weak = Rc::downgrade(&picker);
        picker.create.connect_clicked(move |_| {
            if let Some(picker) = weak.upgrade() {
                if let Some(dialog) = picker.dialog.upgrade() {
                    let folder = picker.current.borrow().clone();
                    let weak = Rc::downgrade(&picker);
                    new_folder(&dialog, folder, move |path| {
                        if let Some(picker) = weak.upgrade() {
                            picker.load(path);
                        }
                    });
                }
            }
        });
        let weak = Rc::downgrade(&picker);
        picker.rows.connect_row_activated(move |_, row| {
            if let Some(picker) = weak.upgrade() {
                if let Some(path) = picker.folder_at(row.index()) {
                    picker.load(path);
                }
            }
        });
        let weak = Rc::downgrade(&picker);
        picker.rows.connect_row_selected(move |_, _| {
            if let Some(picker) = weak.upgrade() {
                picker.show_destination();
            }
        });
        let state = picker.clone();
        dialog.connect_response(move |dialog, response| {
            let target = if response == gtk::ResponseType::Accept {
                Some(state.destination())
            } else {
                None
            };
            dialog.close();
            if let Some(target) = target {
                confirm(target);
            }
        });
        dialog.show_all();
        picker.load(initial);
    }

    fn folder_at(&self, index: i32) -> Option<PathBuf> {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.directories.borrow().get(index).cloned())
    }

    fn destination(&self) -> PathBuf {
        self.rows
            .selected_row()
            .and_then(|row| self.folder_at(row.index()))
            .unwrap_or_else(|| self.current.borrow().clone())
    }

    fn show_destination(&self) {
        let path = self.destination();
        self.destination
            .set_text(&format!("Destination  {}", path.display()));
        self.destination
            .set_tooltip_text(Some(&path.to_string_lossy()));
    }

    fn load(self: &Rc<Self>, target: PathBuf) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        self.ready.set(false);
        self.status.set_text("Loading folders…");
        self.status.show();
        self.rows.set_sensitive(false);
        self.up.set_sensitive(false);
        self.create.set_sensitive(false);
        if let Some(dialog) = self.dialog.upgrade() {
            dialog.set_response_sensitive(gtk::ResponseType::Accept, false);
        }
        let weak = Rc::downgrade(self);
        let hidden = self.hidden;
        bg(
            move || {
                let path = target.canonicalize()?;
                let (mut entries, skipped) = files::list(&path)?;
                entries.retain(|entry| entry.kind == Kind::Folder && (hidden || !entry.hidden));
                files::sort(&mut entries, Sort::Name, false, false);
                Ok::<_, io::Error>((path, entries, skipped))
            },
            move |result| {
                let Some(picker) = weak.upgrade() else {
                    return;
                };
                if generation != picker.generation.get() {
                    return;
                }
                let Some(dialog) = picker.dialog.upgrade() else {
                    return;
                };
                let (path, entries, skipped) = match result {
                    Ok(result) => result,
                    Err(error) => {
                        picker
                            .status
                            .set_text(&format!("Could not open this folder. {error}"));
                        picker.rows.set_sensitive(true);
                        picker
                            .up
                            .set_sensitive(picker.current.borrow().parent().is_some());
                        picker.create.set_sensitive(true);
                        dialog.set_response_sensitive(gtk::ResponseType::Accept, false);
                        return;
                    }
                };
                if skipped > 0 {
                    picker
                        .status
                        .set_text(&format!("Could not read {skipped} items."));
                } else {
                    picker.status.hide();
                }
                picker.ready.set(true);
                picker.current.replace(path.clone());
                picker.path.set_text(&path.to_string_lossy());
                picker.rows.unselect_all();
                for child in picker.rows.children() {
                    picker.rows.remove(&child);
                }
                picker
                    .directories
                    .replace(entries.iter().map(|entry| entry.path.clone()).collect());
                for entry in entries {
                    let line = hbox(9);
                    style(&line, "picker-row");
                    line.pack_start(&image("folder-symbolic", 17), false, false, 0);
                    let name = label(&entry.name, "picker-folder");
                    truncate(&name, 49);
                    line.pack_start(&name, true, true, 0);
                    line.pack_end(&image("go-next-symbolic", 13), false, false, 0);
                    picker.rows.add(&line);
                }
                picker.rows.show_all();
                picker.rows.set_sensitive(true);
                picker.up.set_sensitive(path.parent().is_some());
                picker.create.set_sensitive(true);
                picker.show_destination();
                dialog.set_response_sensitive(gtk::ResponseType::Accept, true);
            },
        );
    }
}
