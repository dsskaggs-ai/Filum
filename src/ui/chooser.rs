use super::*;
use crate::desktop::{basename, ChooserOptions, Filter, Mode, Results};
use std::{collections::HashSet, ffi::OsString, path::Path};

type Complete = Box<dyn FnOnce(Option<Results>)>;

pub(super) struct Chooser {
    title: String,
    mode: Mode,
    modal: bool,
    footer: gtk::Box,
    accept: gtk::Button,
    cancel: gtk::Button,
    new_folder: Option<gtk::Button>,
    filename: Option<(gtk::Entry, OsString)>,
    filters: Vec<(Filter, gtk::FileFilter)>,
    filter_picker: gtk::ComboBoxText,
    choices: Vec<(String, ChoiceWidget)>,
    complete: RefCell<Option<Complete>>,
    closing: Cell<bool>,
    confirming: Cell<bool>,
    ready: Cell<bool>,
    group: gtk::WindowGroup,
}

enum ChoiceWidget {
    Check(gtk::CheckButton),
    Select(gtk::ComboBoxText),
}

impl App {
    pub fn new_chooser(
        application: &gtk::Application,
        title: String,
        parent: &str,
        options: ChooserOptions,
        complete: impl FnOnce(Option<Results>) + 'static,
    ) -> Rc<Self> {
        let initial = options.folder.clone();
        let chooser = Chooser::new(title, options, Box::new(complete));
        Self::browser(application, initial, Some(chooser), parent, "")
    }
}

impl Chooser {
    fn new(title: String, options: ChooserOptions, complete: Complete) -> Self {
        let title = if title.trim().is_empty() {
            options.title().into()
        } else {
            title
        };
        let footer = vbox(8);
        style(&footer, "picker-top");
        let fields = vbox(6);
        footer.pack_start(&fields, false, false, 0);
        let filename = if let Mode::Save { name } = &options.mode {
            let input = gtk::Entry::new();
            input.set_text(&name.to_string_lossy());
            field(&fields, "File name", &input);
            Some((input, name.clone()))
        } else {
            None
        };
        let filter_picker = gtk::ComboBoxText::new();
        let filters: Vec<_> = options
            .filters
            .into_iter()
            .map(|spec| {
                let filter = gtk::FileFilter::new();
                for (kind, rule) in &spec.1 {
                    match kind {
                        0 => filter.add_pattern(rule),
                        1 => filter.add_mime_type(rule),
                        _ => {}
                    }
                }
                filter_picker.append_text(&spec.0);
                (spec, filter)
            })
            .collect();
        if !filters.is_empty() {
            filter_picker.set_active(Some(options.filter as u32));
            field(&fields, "File type", &filter_picker);
        }
        let choices = options
            .choices
            .into_iter()
            .map(|(id, caption, options, selected)| {
                let widget = if options.is_empty() {
                    let check = gtk::CheckButton::with_label(&caption);
                    check.set_active(selected == "true");
                    fields.pack_start(&check, false, false, 0);
                    ChoiceWidget::Check(check)
                } else {
                    let select = gtk::ComboBoxText::new();
                    for (id, title) in options {
                        select.append(Some(&id), &title);
                    }
                    if !select.set_active_id(Some(&selected)) {
                        select.set_active(Some(0));
                    }
                    field(&fields, &caption, &select);
                    ChoiceWidget::Select(select)
                };
                (id, widget)
            })
            .collect();
        let actions = hbox(6);
        let new_folder = matches!(options.mode, Mode::Open { directories: true, .. }).then(|| {
            let button = action("folder-new-symbolic", "New Folder", "outlined");
            button.set_tooltip_text(Some("Create and enter a folder (Ctrl+Shift+N)"));
            button.set_sensitive(false);
            actions.pack_start(&button, false, false, 0);
            button
        });
        let accept = gtk::Button::with_mnemonic(&options.accept_label);
        accept.set_sensitive(false);
        style(&accept, "primary");
        let cancel = gtk::Button::with_mnemonic("_Cancel");
        actions.pack_end(&accept, false, false, 0);
        actions.pack_end(&cancel, false, false, 0);
        footer.pack_end(&actions, false, false, 0);
        Self {
            title,
            mode: options.mode,
            modal: options.modal,
            footer,
            accept,
            cancel,
            new_folder,
            filename,
            filters,
            filter_picker,
            choices,
            complete: RefCell::new(Some(complete)),
            closing: Cell::new(false),
            confirming: Cell::new(false),
            ready: Cell::new(false),
            group: gtk::WindowGroup::new(),
        }
    }

    pub(super) fn title(&self) -> &str {
        &self.title
    }
    pub(super) fn modal(&self) -> bool {
        self.modal
    }
    pub(super) fn footer(&self) -> &gtk::Box {
        &self.footer
    }
    pub(super) fn multiple(&self) -> bool {
        matches!(self.mode, Mode::Open { multiple: true, .. })
    }

    pub(super) fn folders_only(&self) -> bool {
        matches!(self.mode, Mode::Open { directories: true, .. })
    }

    pub(super) fn is_save(&self) -> bool {
        !matches!(self.mode, Mode::Open { .. })
    }
    pub(super) fn allow_close(&self) {
        self.closing.set(true);
    }

    pub(super) fn set_ready(&self, ready: bool) {
        self.ready.set(ready);
        self.accept.set_sensitive(ready);
        if let Some(button) = &self.new_folder {
            button.set_sensitive(ready);
        }
    }

    pub(super) fn can_create(&self) -> bool {
        self.ready.get() && (self.folders_only() || self.is_save())
    }

    pub(super) fn uses_mime(&self) -> bool {
        self.filters
            .iter()
            .any(|((_, rules), _)| rules.iter().any(|(kind, _)| *kind == 1))
    }

    pub(super) fn connect(&self, app: &Rc<App>) {
        self.group.add_window(&app.window);
        if let Some(button) = &self.new_folder {
            let weak = Rc::downgrade(app);
            button.connect_clicked(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.create_folder();
                }
            });
        }
        let weak = Rc::downgrade(app);
        self.cancel.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                app.chooser.as_ref().unwrap().complete(None);
            }
        });
        let weak = Rc::downgrade(app);
        app.window.connect_delete_event(move |_, _| {
            let Some(app) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let chooser = app.chooser.as_ref().unwrap();
            if chooser.closing.get() {
                return glib::Propagation::Proceed;
            }
            // Complete after GTK finishes dispatching the window manager's close event.
            glib::idle_add_local_once(move || app.chooser.as_ref().unwrap().complete(None));
            glib::Propagation::Stop
        });
        let weak = Rc::downgrade(app);
        self.accept.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                app.chooser.as_ref().unwrap().accept(&app, None);
            }
        });
        let weak = Rc::downgrade(app);
        self.filter_picker.connect_changed(move |_| {
            if let Some(app) = weak.upgrade() {
                app.render_files();
            }
        });
        if let Some((filename, _)) = &self.filename {
            let weak = Rc::downgrade(app);
            filename.connect_activate(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.chooser.as_ref().unwrap().accept(&app, None);
                }
            });
        }
    }

    fn filter(&self) -> Option<&(Filter, gtk::FileFilter)> {
        self.filter_picker
            .active()
            .and_then(|index| self.filters.get(index as usize))
    }

    pub(super) fn visible(&self, entry: &Entry) -> bool {
        if entry.kind == Kind::Folder {
            return true;
        }
        if matches!(
            self.mode,
            Mode::Open {
                directories: true,
                ..
            } | Mode::SaveMany { .. }
        ) {
            return false;
        }
        if let Some((_, filter)) = self.filter() {
            let guessed;
            let mime = if let Some(mime) = &entry.mime {
                Some(mime.as_str())
            } else {
                let (content, _) = gio::content_type_guess(Some(&entry.path), &[]);
                guessed = gio::content_type_get_mime_type(&content);
                guessed.as_deref()
            };
            return filter.filter(&gtk::FileFilterInfo::new(
                None,
                None,
                Some(&entry.name),
                mime,
            ));
        }
        true
    }

    pub(super) fn activate(&self, app: &Rc<App>, entry: &Entry) {
        match &self.mode {
            Mode::Open {
                directories: false, ..
            } => self.accept(app, Some(entry.path.clone())),
            Mode::Save { .. } => {
                if let Some((filename, _)) = &self.filename {
                    filename.set_text(&entry.name);
                    filename.grab_focus();
                }
            }
            _ => {}
        }
    }

    pub(super) fn accept(&self, app: &Rc<App>, activated: Option<PathBuf>) {
        if !self.ready.get() || self.confirming.get() {
            return;
        }
        let folder = app.navigation.borrow().current.clone();
        let selected = app.selection();
        let paths = match &self.mode {
            Mode::Open { directories, .. } => {
                let mut paths: Vec<_> = selected
                    .into_iter()
                    .filter(|entry| (entry.kind == Kind::Folder) == *directories)
                    .map(|entry| entry.path)
                    .collect();
                if *directories && paths.is_empty() {
                    paths.push(folder);
                } else if let Some(path) = activated {
                    if !paths.contains(&path) || !self.multiple() {
                        paths = vec![path];
                    }
                }
                if paths.is_empty()
                    || paths.iter().any(|path| {
                        !fs::metadata(path).is_ok_and(|meta| {
                            if *directories {
                                meta.is_dir()
                            } else {
                                meta.is_file()
                            }
                        })
                    })
                {
                    app.message(
                        if *directories {
                            "Choose an existing folder."
                        } else {
                            "Choose an existing file."
                        },
                        true,
                    );
                    return;
                }
                paths
            }
            Mode::Save { .. } => {
                let (input, suggested) = self.filename.as_ref().unwrap();
                let text = input.text();
                let name = if text.as_str() == suggested.to_string_lossy() {
                    suggested.clone()
                } else {
                    text.as_str().into()
                };
                if !basename(Path::new(&name)) || !folder.is_dir() {
                    app.message("Choose a folder and enter a file name.", true);
                    return;
                }
                let path = folder.join(name);
                match fs::symlink_metadata(&path) {
                    Ok(_) if path.is_dir() => {
                        app.message("A folder already has that name.", true);
                        return;
                    }
                    Ok(_) => {
                        self.confirm_overwrite(app, path);
                        return;
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => {
                        app.message(&error.to_string(), true);
                        return;
                    }
                }
                vec![path]
            }
            Mode::SaveMany { names } => {
                let folder = selected.first().map_or(folder, |entry| entry.path.clone());
                if !folder.is_dir() {
                    app.message("Choose an existing folder.", true);
                    return;
                }
                match unique_paths(&folder, names) {
                    Ok(paths) => paths,
                    Err(error) => {
                        app.message(&error.to_string(), true);
                        return;
                    }
                }
            }
        };
        self.choose(paths);
    }

    fn confirm_overwrite(&self, app: &Rc<App>, path: PathBuf) {
        self.confirming.set(true);
        let dialog = gtk::MessageDialog::new(
            Some(&app.window),
            gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
            gtk::MessageType::Question,
            gtk::ButtonsType::None,
            &format!("Replace “{}”?", files::name(&path)),
        );
        style(&dialog, "filum");
        dialog.set_secondary_text(Some("A file with this name already exists."));
        dialog.add_button("_Cancel", gtk::ResponseType::Cancel);
        dialog.add_button("_Replace", gtk::ResponseType::Accept);
        dialog.set_default_response(gtk::ResponseType::Cancel);
        let weak = Rc::downgrade(app);
        dialog.connect_response(move |dialog, response| {
            // Destroy before completing the parent request. Window::close would
            // emit a second dialog response, and completing may destroy the parent.
            unsafe { dialog.destroy() };
            if let Some(app) = weak.upgrade() {
                let chooser = app.chooser.as_ref().unwrap();
                chooser.confirming.set(false);
                if response == gtk::ResponseType::Accept {
                    chooser.choose(vec![path.clone()]);
                }
            }
        });
        dialog.show();
    }

    fn choose(&self, paths: Vec<PathBuf>) {
        let choices = self
            .choices
            .iter()
            .map(|(id, widget)| {
                let value = match widget {
                    ChoiceWidget::Check(check) => check.is_active().to_string(),
                    ChoiceWidget::Select(select) => {
                        select.active_id().unwrap_or_default().to_string()
                    }
                };
                (id.clone(), value)
            })
            .collect();
        self.complete(Some(Results {
            paths,
            choices,
            filter: self.filter().map(|(spec, _)| spec.clone()),
        }));
    }

    pub(super) fn complete(&self, results: Option<Results>) {
        let callback = self.complete.borrow_mut().take();
        if let Some(callback) = callback {
            callback(results);
        }
    }
}

fn field(row: &gtk::Box, caption: &str, widget: &impl IsA<gtk::Widget>) {
    let line = hbox(8);
    let caption = label(caption, "muted");
    caption.set_mnemonic_widget(Some(widget));
    line.pack_start(&caption, false, false, 0);
    line.pack_start(widget, true, true, 0);
    row.pack_start(&line, false, false, 0);
}

fn unique_paths(folder: &Path, names: &[OsString]) -> io::Result<Vec<PathBuf>> {
    let mut paths = HashSet::new();
    names
        .iter()
        .map(|name| {
            let original = Path::new(name);
            let mut candidate = folder.join(original);
            for suffix in 1.. {
                match fs::symlink_metadata(&candidate) {
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        if paths.insert(candidate.clone()) {
                            return Ok(candidate);
                        }
                    }
                    Err(error) => return Err(error),
                    Ok(_) => {}
                }
                let mut name = original
                    .file_stem()
                    .unwrap_or(original.as_os_str())
                    .to_os_string();
                name.push(format!(" ({suffix})"));
                if let Some(extension) = original.extension() {
                    name.push(".");
                    name.push(extension);
                }
                candidate = folder.join(name);
            }
            unreachable!()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_save_keeps_order_and_skips_existing_entries_and_duplicates() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("draft.txt"), "original")?;
        std::os::unix::fs::symlink("missing", dir.path().join("draft (1).txt"))?;
        let names = ["draft.txt", "other.txt", "draft.txt"].map(OsString::from);
        assert_eq!(
            unique_paths(dir.path(), &names)?,
            [
                dir.path().join("draft (2).txt"),
                dir.path().join("other.txt"),
                dir.path().join("draft (3).txt"),
            ]
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("draft.txt"))?,
            "original"
        );
        Ok(())
    }
}
