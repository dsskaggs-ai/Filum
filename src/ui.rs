use crate::{
    cloud,
    files::{self, Entry, Kind, Sort},
    preview,
};
use gtk::{gdk, gdk_pixbuf::Pixbuf, gio, glib, pango, prelude::*};
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    rc::Rc,
};

mod chooser;
mod cloud_drives;
mod dialogs;
mod shelf;
use shelf::{Shelf, ShelfWindow};

const SPACING: i32 = 8;
const NAME: u32 = 0;
const ICON: u32 = 1;
const MODIFIED: u32 = 2;
const TYPE: u32 = 3;
const SIZE: u32 = 4;
const INDEX: u32 = 5;

#[derive(Default, Serialize, Deserialize)]
struct Preferences {
    shelf: Vec<String>,
    favorites: Vec<String>,
    show_hidden: bool,
    mix_folders: bool,
    sort: usize,
    descending: bool,
}

impl Preferences {
    fn path() -> PathBuf {
        glib::user_config_dir()
            .join("filum")
            .join("preferences.json")
    }

    fn read() -> (Self, Option<String>) {
        let contents = fs::read(Self::path()).or_else(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                fs::read(
                    glib::user_config_dir()
                        .join("stow")
                        .join("preferences.json"),
                )
            } else {
                Err(error)
            }
        });
        match contents {
            Ok(contents) => match serde_json::from_slice(&contents) {
                Ok(settings) => (settings, None),
                Err(error) => (
                    Self::default(),
                    Some(format!("Could not read preferences. {error}")),
                ),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => (Self::default(), None),
            Err(error) => (
                Self::default(),
                Some(format!("Could not read preferences. {error}")),
            ),
        }
    }

    fn save(&self) -> io::Result<()> {
        let path = Self::path();
        let directory = path.parent().expect("preferences have a parent");
        fs::create_dir_all(directory)?;
        let mut temp = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer_pretty(&mut temp, self)?;
        temp.flush()?;
        temp.persist(path)?;
        Ok(())
    }
}

struct Navigation {
    current: PathBuf,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
}

#[derive(Clone, Copy)]
enum Visit {
    New,
    Back,
    Forward,
    Refresh,
}

pub struct App {
    window: gtk::ApplicationWindow,
    chooser: Option<chooser::Chooser>,
    revealed: RefCell<Vec<PathBuf>>,
    navigation: RefCell<Navigation>,
    generation: Cell<u64>,
    preview_generation: Cell<u64>,
    preferences: RefCell<Preferences>,
    entries: RefCell<Vec<Entry>>,
    icons: HashMap<&'static str, Pixbuf>,
    remotes: RefCell<Vec<cloud::Remote>>,
    cloud_busy: Cell<bool>,
    transfer_busy: Cell<bool>,
    detachable: RefCell<Option<ShelfWindow>>,
    back: gtk::Button,
    forward: gtk::Button,
    up: gtk::Button,
    crumbs: gtk::Box,
    location: gtk::Entry,
    location_stack: gtk::Stack,
    search: gtk::SearchEntry,
    sort: gtk::ComboBoxText,
    direction: gtk::Button,
    places: gtk::Box,
    drives: gtk::Box,
    title: gtk::Label,
    count: gtk::Label,
    preview_name: gtk::Label,
    preview_caption: gtk::Label,
    preview_content: gtk::Box,
    preview_open: gtk::Button,
    model: gtk::ListStore,
    tree: gtk::TreeView,
    files_stack: gtk::Stack,
    empty: gtk::Label,
    shelf: Shelf,
    status: gtk::Label,
    status_icon: gtk::Image,
}

fn style(widget: &impl IsA<gtk::Widget>, name: &str) {
    widget.style_context().add_class(name);
}

fn hbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}
fn vbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

fn label(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    style(&label, class);
    label
}

fn truncate(label: &gtk::Label, limit: i32) {
    label.set_ellipsize(pango::EllipsizeMode::End);
    label.set_max_width_chars(limit);
}

fn image(name: &str, pixels: i32) -> gtk::Image {
    let image = gtk::Image::from_icon_name(Some(name), gtk::IconSize::Button);
    image.set_pixel_size(pixels);
    image
}

fn icon_button(icon: &str, tip: &str) -> gtk::Button {
    let button = gtk::Button::new();
    button.add(&image(icon, 16));
    button.set_tooltip_text(Some(tip));
    if let Some(accessible) = button.accessible() {
        accessible.set_name(tip);
    }
    style(&button, "icon-button");
    button
}

fn action(icon: &str, text: &str, class: &str) -> gtk::Button {
    let button = gtk::Button::new();
    let line = hbox(SPACING);
    line.pack_start(&image(icon, 16), false, false, 0);
    let text_label = label(text, "button-label");
    truncate(&text_label, 28);
    line.pack_start(&text_label, true, true, 0);
    button.add(&line);
    style(&button, class);
    button
}

fn scroll(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.add(child);
    scroll
}

fn bg<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(T) + 'static,
) {
    let (send, receive) = futures_channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = send.send(work());
    });
    glib::MainContext::default().spawn_local(async move {
        if let Ok(result) = receive.await {
            done(result);
        }
    });
}

fn uri(path: &Path) -> String {
    gio::File::for_path(path).uri().to_string()
}
fn path_from_uri(uri: &str) -> Option<PathBuf> {
    gio::File::for_uri(uri).path()
}

fn places() -> Vec<(&'static str, &'static str, PathBuf)> {
    use glib::UserDirectory::*;
    let home = glib::home_dir();
    let mut places = vec![("Home", "user-home-symbolic", home.clone())];
    for (title, icon, dir) in [
        ("Desktop", "user-desktop-symbolic", Desktop),
        ("Documents", "folder-documents-symbolic", Documents),
        ("Downloads", "folder-download-symbolic", Downloads),
        ("Pictures", "folder-pictures-symbolic", Pictures),
        ("Music", "folder-music-symbolic", Music),
        ("Videos", "folder-videos-symbolic", Videos),
    ] {
        let path = glib::user_special_dir(dir).unwrap_or_else(|| home.join(title));
        if path != home && path.is_dir() {
            places.push((title, icon, path));
        }
    }
    places.push(("Filesystem", "drive-harddisk-symbolic", PathBuf::from("/")));
    places
}

impl App {
    pub fn open_folder(self: &Rc<Self>, path: PathBuf) {
        self.navigate(path, Visit::New);
    }

    pub fn present(&self) {
        self.window.present();
    }

    pub fn new(application: &gtk::Application, initial: PathBuf) -> Rc<Self> {
        Self::browser(application, initial, None, "", "")
    }

    pub fn new_manager(
        application: &gtk::Application,
        initial: PathBuf,
        startup: &str,
    ) -> Rc<Self> {
        Self::browser(application, initial, None, "", startup)
    }

    pub fn window(&self) -> &gtk::ApplicationWindow {
        &self.window
    }

    pub fn close_window(&self) {
        if let Some(chooser) = &self.chooser {
            chooser.allow_close();
        }
        self.window.close();
    }

    pub fn reveal(&self, paths: Vec<PathBuf>) {
        self.revealed.replace(paths);
    }

    fn browser(
        application: &gtk::Application,
        initial: PathBuf,
        chooser: Option<chooser::Chooser>,
        parent: &str,
        startup: &str,
    ) -> Rc<Self> {
        static STYLESHEET: std::sync::Once = std::sync::Once::new();
        STYLESHEET.call_once(|| {
            let css = gtk::CssProvider::new();
            css.load_from_data(include_bytes!("../assets/filum.css"))
                .expect("valid application stylesheet");
            if let Some(screen) = gdk::Screen::default() {
                gtk::StyleContext::add_provider_for_screen(
                    &screen,
                    &css,
                    gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
                );
            }
        });

        let window = gtk::ApplicationWindow::new(application);
        if !startup.is_empty() {
            window.set_startup_id(startup);
        }
        window.set_icon_name(Some("system-file-manager"));
        window.set_default_size(
            if chooser.is_some() { 1000 } else { 1250 },
            if chooser.is_some() { 650 } else { 800 },
        );
        let folders_only = chooser.as_ref().is_some_and(|c| c.folders_only());
        if folders_only {
            window.set_size_request(420, 300);
        } else {
            window.set_size_request(860, 500);
        }
        style(&window, "filum");

        let header = gtk::HeaderBar::new();
        header.set_show_close_button(true);
        header.set_decoration_layout(Some(if chooser.is_some() {
            ":close"
        } else {
            ":minimize,maximize,close"
        }));
        style(&header, "app-header");
        let brand = hbox(10);
        let mark = image("folder-symbolic", 19);
        style(&mark, "brand-mark");
        brand.pack_start(&mark, false, false, 0);
        let caption = label(chooser.as_ref().map_or("Filum", |c| c.title()), "brand-name");
        if folders_only {
            truncate(&caption, 28);
            caption.set_single_line_mode(true);
        }
        brand.pack_start(&caption, false, false, 0);
        header.pack_start(&brand);
        header.set_custom_title(Some(&hbox(0)));
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some(if folders_only { "Filter" } else { "Filter this folder" }));
        search.set_width_chars(if folders_only { 10 } else { 22 });
        style(&search, "search");
        header.pack_end(&search);
        window.set_titlebar(Some(&header));
        window.set_title(chooser.as_ref().map_or("Filum", |chooser| chooser.title()));

        let layout = vbox(0);
        window.add(&layout);
        let body = hbox(0);
        layout.pack_start(&body, true, true, 0);

        let sidebar = vbox(10);
        style(&sidebar, "sidebar");
        sidebar.set_size_request(190, -1);
        let places = vbox(2);
        let drives = vbox(2);
        sidebar.pack_start(&label("PLACES", "section-label"), false, false, 0);
        sidebar.pack_start(&places, false, false, 0);
        let divider = gtk::Separator::new(gtk::Orientation::Horizontal);
        sidebar.pack_start(&divider, false, false, 3);
        let cloud_header = hbox(0);
        let cloud_title = label("CLOUD DRIVES", "section-label");
        let cloud_refresh = icon_button("view-refresh-symbolic", "Refresh cloud drives");
        style(&cloud_refresh, "mini");
        cloud_header.pack_start(&cloud_title, true, true, 0);
        cloud_header.pack_end(&cloud_refresh, false, false, 0);
        sidebar.pack_start(&cloud_header, false, false, 0);
        sidebar.pack_start(&drives, false, false, 0);
        let add_drive = action("list-add-symbolic", "Add cloud drive", "sidebar-add");
        if chooser.is_none() {
            sidebar.pack_start(&add_drive, false, false, 0);
        }
        let sidebar_scroll = scroll(&sidebar);
        body.pack_start(&sidebar_scroll, false, false, 0);
        if folders_only {
            sidebar_scroll.show_all();
            sidebar_scroll.set_no_show_all(true);
            window.connect_size_allocate(move |_, rect| {
                sidebar_scroll.set_visible(rect.width() >= 720);
            });
        }

        let workspace = vbox(0);
        style(&workspace, "workspace");
        body.pack_start(&workspace, true, true, 0);
        let toolbar = hbox(6);
        style(&toolbar, "toolbar");
        workspace.pack_start(&toolbar, false, false, 0);
        let back = icon_button("go-previous-symbolic", "Back (Alt+Left)");
        let forward = icon_button("go-next-symbolic", "Forward (Alt+Right)");
        let up = icon_button("go-up-symbolic", "Parent folder (Alt+Up)");
        let reload = icon_button("view-refresh-symbolic", "Refresh folder (F5)");
        for button in [&back, &forward, &up, &reload] {
            toolbar.pack_start(button, false, false, 0);
        }

        let location_stack = gtk::Stack::new();
        let path_bar = hbox(4);
        style(&path_bar, "path-bar");
        path_bar.pack_start(&image("folder-symbolic", 15), false, false, 6);
        let crumbs = hbox(2);
        let crumbs_scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        crumbs_scroll.set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
        crumbs_scroll.add(&crumbs);
        path_bar.pack_start(&crumbs_scroll, true, true, 0);
        let edit = icon_button("document-edit-symbolic", "Enter a folder path (Ctrl+L)");
        style(&edit, "mini");
        path_bar.pack_end(&edit, false, false, 2);
        let location = gtk::Entry::new();
        if folders_only {
            location.set_width_chars(6);
        }
        location.set_placeholder_text(Some("Enter a folder path"));
        location_stack.add_named(&path_bar, "crumbs");
        location_stack.add_named(&location, "edit");
        toolbar.pack_start(&location_stack, true, true, 7);

        let settings = gtk::MenuButton::new();
        settings.add(&image("open-menu-symbolic", 17));
        settings.set_tooltip_text(Some("View options"));
        if let Some(accessible) = settings.accessible() {
            accessible.set_name("View options");
        }
        style(&settings, "icon-button");
        let settings_menu = gtk::Menu::new();
        let hidden = gtk::CheckMenuItem::with_label("Show hidden files");
        let folders = gtk::CheckMenuItem::with_label("Folders first");
        settings_menu.append(&hidden);
        settings_menu.append(&folders);
        settings_menu.show_all();
        settings.set_popup(Some(&settings_menu));
        toolbar.pack_end(&settings, false, false, 0);
        let create_folder = icon_button("folder-new-symbolic", "New folder");
        if chooser.as_ref().is_none_or(|chooser| chooser.is_save()) {
            toolbar.pack_end(&create_folder, false, false, 0);
        }

        let heading = hbox(8);
        style(&heading, "folder-heading");
        let heading_text = vbox(4);
        let title = label("", "folder-title");
        truncate(&title, 40);
        let count = label("", "muted");
        heading_text.pack_start(&title, false, false, 0);
        heading_text.pack_start(&count, false, false, 0);
        heading.pack_start(&heading_text, true, true, 0);
        let sort = gtk::ComboBoxText::new();
        sort.set_tooltip_text(Some("Sort files by"));
        if let Some(accessible) = sort.accessible() {
            accessible.set_name("Sort files by");
        }
        for key in Sort::ALL {
            sort.append_text(key.label());
        }
        sort.set_valign(gtk::Align::Center);
        style(&sort, "sort");
        let direction = icon_button("view-sort-ascending-symbolic", "Reverse sort order");
        direction.set_valign(gtk::Align::Center);
        style(&direction, "outlined");
        heading.pack_end(&direction, false, false, 0);
        heading.pack_end(&sort, false, false, 0);
        if !folders_only {
            workspace.pack_start(&heading, false, false, 0);
        }

        let files_stack = gtk::Stack::new();
        let model = gtk::ListStore::new(&[
            String::static_type(),
            Pixbuf::static_type(),
            String::static_type(),
            String::static_type(),
            String::static_type(),
            u32::static_type(),
        ]);
        let tree = gtk::TreeView::with_model(&model);
        tree.set_headers_visible(true);
        tree.set_enable_search(false);

        tree.selection().set_mode(
            if chooser.as_ref().is_none_or(|chooser| chooser.multiple()) {
                gtk::SelectionMode::Multiple
            } else {
                gtk::SelectionMode::Single
            },
        );
        style(&tree, "file-list");
        let name_col = gtk::TreeViewColumn::new();
        name_col.set_title("Name");
        name_col.set_expand(true);
        name_col.set_min_width(145);
        name_col.set_resizable(true);
        name_col.set_clickable(true);
        let icon_cell = gtk::CellRendererPixbuf::new();
        icon_cell.set_padding(10, 7);
        TreeViewColumnExt::pack_start(&name_col, &icon_cell, false);
        TreeViewColumnExt::add_attribute(&name_col, &icon_cell, "pixbuf", ICON as i32);
        let name_cell = gtk::CellRendererText::new();
        name_cell.set_ellipsize(pango::EllipsizeMode::End);
        TreeViewColumnExt::pack_start(&name_col, &name_cell, true);
        TreeViewColumnExt::add_attribute(&name_col, &name_cell, "text", NAME as i32);
        tree.append_column(&name_col);
        let date_col = text_column(&tree, "Date modified", MODIFIED, 133);
        let type_col = text_column(&tree, "Type", TYPE, 89);
        let size_col = text_column(&tree, "Size", SIZE, 85);
        if folders_only {
            type_col.set_visible(false);
            size_col.set_visible(false);
        }
        let table_scroll = scroll(&tree);
        table_scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
        files_stack.add_named(&table_scroll, "files");
        let empty_panel = vbox(12);
        empty_panel.set_halign(gtk::Align::Center);
        empty_panel.set_valign(gtk::Align::Center);
        let empty_icon = image("folder-open-symbolic", 38);
        style(&empty_icon, "empty-icon");
        empty_panel.pack_start(&empty_icon, false, false, 0);
        let empty = label("Loading folder…", "empty-label");
        empty.set_xalign(0.5);
        empty.set_line_wrap(true);
        empty.set_max_width_chars(45);
        empty_panel.pack_start(&empty, false, false, 0);
        files_stack.add_named(&empty_panel, "empty");
        workspace.pack_start(&files_stack, true, true, 0);

        let inspector = vbox(14);
        style(&inspector, "inspector");
        inspector.set_size_request(260, -1);
        let inspector_header = hbox(0);
        inspector_header.pack_start(&label("PREVIEW", "section-label"), true, true, 0);
        inspector.pack_start(&inspector_header, false, false, 0);
        let preview_content = vbox(0);
        style(&preview_content, "preview-content");
        inspector.pack_start(&preview_content, true, true, 0);

        let preview_name = label("", "preview-name");
        truncate(&preview_name, 28);
        let preview_caption = label("", "muted");
        preview_caption.set_line_wrap(true);
        preview_caption.set_max_width_chars(25);
        let preview_open = action("document-open-symbolic", "Open", "outlined");
        inspector.pack_start(&preview_name, false, false, 0);
        inspector.pack_start(&preview_caption, false, false, 0);
        if chooser.is_none() {
            inspector.pack_end(&preview_open, false, false, 0);
        }
        if !folders_only {
            let pane = gtk::Paned::new(gtk::Orientation::Horizontal);
            pane.set_wide_handle(false);
            body.remove(&workspace);
            pane.pack1(&workspace, true, false);
            pane.pack2(&inspector, false, false);
            pane.set_position(790);
            body.pack_start(&pane, true, true, 0);
        }
        let shelf = Shelf::new(true);
        if chooser.is_none() {
            layout.pack_start(&shelf.root, false, false, 0);
        }
        let status_line = hbox(7);
        style(&status_line, "status-bar");
        let status_icon = image("emblem-ok-symbolic", 13);
        let status = label("", "status-text");
        truncate(&status, 115);
        status.set_single_line_mode(true);
        status_line.pack_start(&status_icon, false, false, 0);
        status_line.pack_start(&status, true, true, 0);
        let keys = label(
            "Ctrl+Shift+S  Add to shelf     ·     F6  Move to folder",
            "shortcut",
        );
        if chooser.is_none() {
            status_line.pack_end(&keys, false, false, 0);
        }
        layout.pack_start(&status_line, false, false, 0);
        if let Some(chooser) = &chooser {
            layout.pack_end(chooser.footer(), false, false, 0);
        }

        let (preferences, warning) = Preferences::read();
        hidden.set_active(preferences.show_hidden);
        folders.set_active(!preferences.mix_folders);
        sort.set_active(Some(preferences.sort.min(Sort::ALL.len() - 1) as u32));
        let app = Rc::new(Self {
            window,
            chooser,
            revealed: RefCell::new(Vec::new()),
            navigation: RefCell::new(Navigation {
                current: initial.clone(),
                back: vec![],
                forward: vec![],
            }),
            generation: Cell::new(0),
            preview_generation: Cell::new(0),
            preferences: RefCell::new(preferences),
            entries: RefCell::new(Vec::new()),
            icons: file_icons(),
            remotes: RefCell::new(Vec::new()),
            cloud_busy: Cell::new(false),
            transfer_busy: Cell::new(false),
            detachable: RefCell::new(None),
            back,
            forward,
            up,
            crumbs,
            location,
            location_stack,
            search,
            sort,
            direction,
            places,
            drives,
            title,
            count,
            preview_name,
            preview_caption,
            preview_content,
            preview_open,
            model,
            tree,
            files_stack,
            empty,
            shelf,
            status,
            status_icon,
        });
        app.connect(reload, edit, hidden, folders);
        let weak = Rc::downgrade(&app);
        create_folder.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                app.create_folder();
            }
        });
        if let Some(chooser) = &app.chooser {
            chooser.connect(&app);
            crate::desktop::set_parent(&app.window, parent, chooser.modal());
        } else {
            app.shelf.connect(&app);
        }
        for (column, key) in [
            (name_col, Sort::Name),
            (date_col, Sort::Modified),
            (type_col, Sort::Type),
            (size_col, Sort::Size),
        ] {
            let weak = Rc::downgrade(&app);
            column.connect_clicked(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.sort_column(key);
                }
            });
        }

        let weak = Rc::downgrade(&app);
        add_drive.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                app.cloud_dialog();
            }
        });
        let weak = Rc::downgrade(&app);
        cloud_refresh.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                app.refresh_cloud();
            }
        });
        app.window.show_all();
        if app.chooser.is_none() {
            app.render_shelf();
        }
        app.preview_selection();
        app.render_cloud();
        app.refresh_cloud();
        app.navigate(initial, Visit::Refresh);
        if let Some(warning) = warning {
            app.message(&warning, true);
        }
        app
    }
}

fn text_column(tree: &gtk::TreeView, title: &str, column: u32, width: i32) -> gtk::TreeViewColumn {
    let result = gtk::TreeViewColumn::new();
    result.set_title(title);
    result.set_sizing(gtk::TreeViewColumnSizing::Fixed);
    result.set_fixed_width(width);
    result.set_min_width(66);
    result.set_resizable(true);
    result.set_clickable(true);
    let cell = gtk::CellRendererText::new();
    cell.set_foreground(Some("#abb0c0"));
    cell.set_padding(8, 0);
    cell.set_ellipsize(pango::EllipsizeMode::End);
    TreeViewColumnExt::pack_start(&result, &cell, true);
    TreeViewColumnExt::add_attribute(&result, &cell, "text", column as i32);
    tree.append_column(&result);
    result
}

fn file_icons() -> HashMap<&'static str, Pixbuf> {
    let Some(theme) = gtk::IconTheme::default() else {
        return HashMap::new();
    };
    let tint = |red, green, blue| gdk::RGBA::new(red, green, blue, 1.0);
    [
        (Kind::Folder, tint(0.73, 0.65, 1.0)),
        (Kind::Image, tint(0.44, 0.83, 0.68)),
        (Kind::Document, tint(0.55, 0.72, 1.0)),
        (Kind::Code, tint(0.53, 0.76, 1.0)),
        (Kind::Audio, tint(0.96, 0.64, 0.81)),
        (Kind::Video, tint(0.96, 0.64, 0.81)),
        (Kind::Archive, tint(0.98, 0.76, 0.48)),
        (Kind::File, tint(0.68, 0.70, 0.77)),
    ]
    .into_iter()
    .filter_map(|(kind, color)| {
        let info = theme.lookup_icon(kind.icon(), 18, gtk::IconLookupFlags::FORCE_SIZE)?;
        let (pixbuf, _) = info.load_symbolic(&color, None, None, None).ok()?;
        Some((kind.icon(), pixbuf))
    })
    .collect()
}

impl App {
    fn connect(
        self: &Rc<Self>,
        reload: gtk::Button,
        edit: gtk::Button,
        hidden: gtk::CheckMenuItem,
        folders: gtk::CheckMenuItem,
    ) {
        let weak = Rc::downgrade(self);
        self.window.connect_delete_event(move |_, _| {
            if let Some(app) = weak.upgrade() {
                if app.transfer_busy.get() {
                    app.message(
                        "Wait for the file transfer to finish before closing Filum.",
                        true,
                    );
                    return glib::Propagation::Stop;
                }
                let shelf = app.detachable.borrow_mut().take();
                if let Some(shelf) = shelf {
                    shelf.window.close();
                }
            }
            glib::Propagation::Proceed
        });
        let weak = Rc::downgrade(self);
        self.back.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                app.history(Visit::Back);
            }
        });
        let weak = Rc::downgrade(self);
        self.forward.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                app.history(Visit::Forward);
            }
        });
        let weak = Rc::downgrade(self);
        self.up.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                app.parent();
            }
        });
        let weak = Rc::downgrade(self);
        reload.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                app.refresh();
            }
        });
        let weak = Rc::downgrade(self);
        edit.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                app.edit_location();
            }
        });
        let weak = Rc::downgrade(self);
        self.location.connect_activate(move |input| {
            if let Some(app) = weak.upgrade() {
                let current = app.navigation.borrow().current.clone();
                app.navigate(entered_path(&input.text(), &current), Visit::New);
            }
        });
        let weak = Rc::downgrade(self);
        self.search.connect_search_changed(move |_| {
            if let Some(app) = weak.upgrade() {
                app.render_files();
            }
        });
        let weak = Rc::downgrade(self);
        self.sort.connect_changed(move |combo| {
            if let Some(app) = weak.upgrade() {
                app.preferences.borrow_mut().sort = combo.active().unwrap_or(0) as usize;
                app.render_files();
                app.save();
            }
        });
        let weak = Rc::downgrade(self);
        self.direction.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                app.reverse_sort();
            }
        });
        let weak = Rc::downgrade(self);
        hidden.connect_toggled(move |item| {
            if let Some(app) = weak.upgrade() {
                app.preferences.borrow_mut().show_hidden = item.is_active();
                app.render_files();
                app.save();
            }
        });
        let weak = Rc::downgrade(self);
        folders.connect_toggled(move |item| {
            if let Some(app) = weak.upgrade() {
                app.preferences.borrow_mut().mix_folders = !item.is_active();
                app.render_files();
                app.save();
            }
        });
        let weak = Rc::downgrade(self);
        self.tree.selection().connect_changed(move |_| {
            if let Some(app) = weak.upgrade() {
                app.preview_selection();
            }
        });
        let weak = Rc::downgrade(self);
        self.tree.connect_row_activated(move |_, row, _| {
            if let Some(app) = weak.upgrade() {
                if let Some(entry) = app.row_entry(row) {
                    app.open(&entry);
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.preview_open.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                if let Some(entry) = app.selection().first() {
                    app.open(entry);
                }
            }
        });

        let weak = Rc::downgrade(self);
        self.tree.connect_button_press_event(move |tree, event| {
            if weak.upgrade().is_some_and(|app| app.chooser.is_some()) || event.button() != 3 {
                return glib::Propagation::Proceed;
            }
            if let Some(app) = weak.upgrade() {
                let (x, y) = event.position();
                if let Some((Some(row), _, _, _)) = tree.path_at_pos(x as i32, y as i32) {
                    let selection = tree.selection();
                    if !selection.path_is_selected(&row) {
                        tree.set_cursor(&row, None::<&gtk::TreeViewColumn>, false);
                    }
                } else {
                    tree.selection().unselect_all();
                }
                app.context_menu(Some(event));
            }
            glib::Propagation::Stop
        });
        let weak = Rc::downgrade(self);
        self.tree.connect_popup_menu(move |_| {
            if let Some(app) = weak.upgrade() {
                if app.chooser.is_none() {
                    app.context_menu(None);
                    return true;
                }
            }
            false
        });
        let weak = Rc::downgrade(self);
        self.window.connect_key_press_event(move |_, event| {
            let Some(app) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            use gdk::keys::constants as key;
            let modifiers = event.state();
            let control = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
            let alt = modifiers.contains(gdk::ModifierType::MOD1_MASK);
            let shift = modifiers.contains(gdk::ModifierType::SHIFT_MASK);
            match (event.keyval(), control, alt, shift) {
                (key::N, true, false, true)
                    if app.chooser.as_ref().is_none_or(|c| c.can_create()) =>
                {
                    app.create_folder()
                }
                (key::l, true, false, false) => app.edit_location(),
                (key::Return, true, false, false) if app.chooser.is_some() => {
                    app.chooser.as_ref().unwrap().accept(&app, None);
                }
                (key::f, true, false, false) => {
                    app.search.grab_focus();
                }
                (key::h, true, false, false) => hidden.set_active(!hidden.is_active()),
                (key::S, true, false, true) if app.chooser.is_none() => {
                    app.add_to_shelf(app.selection().into_iter().map(|entry| entry.path))
                }
                (key::s, true, false, false) if app.chooser.is_none() => app.detach_shelf(),
                (key::F5, false, false, false) => app.refresh(),
                (key::F6, false, false, false) if app.chooser.is_none() => app.picker(
                    app.selection()
                        .into_iter()
                        .map(|entry| entry.path)
                        .collect(),
                    true,
                ),
                (key::Left, false, true, false) => app.history(Visit::Back),
                (key::Right, false, true, false) => app.history(Visit::Forward),
                (key::Up, false, true, false) => app.parent(),
                (key::Escape, false, false, false)
                    if app.location_stack.visible_child_name().as_deref() == Some("edit") =>
                {
                    app.location_stack.set_visible_child_name("crumbs");
                    app.tree.grab_focus();
                }
                (key::Escape, false, false, false) if app.chooser.is_some() => {
                    app.chooser.as_ref().unwrap().complete(None);
                }
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });

        if self.chooser.is_some() {
            return;
        }
        self.tree.drag_source_set(
            gdk::ModifierType::BUTTON1_MASK,
            &uri_targets(),
            gdk::DragAction::COPY,
        );
        let weak = Rc::downgrade(self);
        self.tree.connect_drag_data_get(move |_, _, data, _, _| {
            if let Some(app) = weak.upgrade() {
                let paths: Vec<_> = app
                    .selection()
                    .into_iter()
                    .map(|entry| entry.path)
                    .collect();
                set_uris(data, &paths);
            }
        });
        let weak = Rc::downgrade(self);
        self.tree.connect_drag_begin(move |_, context| {
            if let Some(app) = weak.upgrade() {
                if let Some(entry) = app.selection().first() {
                    context.drag_set_icon_name(entry.kind.icon(), 0, 0);
                }
            }
        });
        self.tree.drag_dest_set(
            gtk::DestDefaults::ALL,
            &uri_targets(),
            gdk::DragAction::COPY,
        );
        let weak = Rc::downgrade(self);
        self.tree
            .connect_drag_data_received(move |tree, context, x, y, data, _, time| {
                let Some(app) = weak.upgrade() else {
                    context.drag_finish(false, false, time);
                    return;
                };
                let (x, y) = tree.convert_widget_to_bin_window_coords(x, y);
                let target = match tree.path_at_pos(x, y) {
                    Some((Some(row), _, _, _)) => app
                        .row_entry(&row)
                        .filter(|entry| entry.kind == Kind::Folder)
                        .map(|entry| entry.path),
                    _ => Some(app.navigation.borrow().current.clone()),
                };
                let paths = dropped_paths(data);
                let accepted = !paths.is_empty() && target.is_some() && !app.transfer_busy.get();
                context.drag_finish(accepted, false, time);
                if accepted {
                    app.transfer(paths, target.unwrap(), false);
                }
            });
    }

    fn edit_location(&self) {
        self.location
            .set_text(&self.navigation.borrow().current.to_string_lossy());
        self.location_stack.set_visible_child_name("edit");
        self.location.grab_focus();
        self.location.select_region(0, -1);
    }

    fn parent(self: &Rc<Self>) {
        let parent = self
            .navigation
            .borrow()
            .current
            .parent()
            .map(Path::to_path_buf);
        if let Some(parent) = parent {
            self.navigate(parent, Visit::New);
        }
    }

    fn history(self: &Rc<Self>, visit: Visit) {
        let path = {
            let nav = self.navigation.borrow();
            match visit {
                Visit::Back => nav.back.last().cloned(),
                Visit::Forward => nav.forward.last().cloned(),
                _ => None,
            }
        };
        if let Some(path) = path {
            self.navigate(path, visit);
        }
    }

    fn refresh(self: &Rc<Self>) {
        let current = self.navigation.borrow().current.clone();
        self.navigate(current, Visit::Refresh);
    }

    fn navigate(self: &Rc<Self>, target: PathBuf, visit: Visit) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        if let Some(chooser) = &self.chooser {
            chooser.set_ready(false);
        }
        if !matches!(visit, Visit::Refresh) {
            self.message(&format!("Opening {}…", target.display()), false);
        }
        let weak = Rc::downgrade(self);
        let chooser_mime = self
            .chooser
            .as_ref()
            .is_some_and(|chooser| chooser.uses_mime());
        bg(
            move || {
                let result = target.canonicalize().and_then(|path| {
                    let (mut entries, skipped) = files::list(&path)?;
                    if chooser_mime {
                        for entry in entries.iter_mut().filter(|entry| entry.regular) {
                            entry.mime = gio::File::for_path(&entry.path)
                                .query_info(
                                    "standard::content-type",
                                    gio::FileQueryInfoFlags::NONE,
                                    gio::Cancellable::NONE,
                                )
                                .ok()
                                .and_then(|info| info.content_type())
                                .and_then(|content| gio::content_type_get_mime_type(&content))
                                .map(|mime| mime.to_string());
                        }
                    }
                    Ok((path, entries, skipped))
                });
                (target, result)
            },
            move |(target, result)| {
                let Some(app) = weak.upgrade() else {
                    return;
                };
                if app.generation.get() != generation {
                    return;
                }
                if let Some(chooser) = &app.chooser {
                    chooser.set_ready(result.is_ok() || !app.title.text().is_empty());
                }
                let (path, entries, skipped) = match result {
                    Ok(listing) => listing,
                    Err(error) => {
                        if app.entries.borrow().is_empty() && app.title.text().is_empty() {
                            app.empty.set_text("This folder could not be opened.");
                            app.files_stack.set_visible_child_name("empty");
                        }
                        app.message(
                            &format!("Could not open {}. {error}", target.display()),
                            true,
                        );
                        return;
                    }
                };
                let changed = {
                    let mut nav = app.navigation.borrow_mut();
                    let changed = nav.current != path;
                    let previous = std::mem::replace(&mut nav.current, path);
                    match visit {
                        Visit::New if changed => {
                            nav.back.push(previous);
                            nav.forward.clear();
                        }
                        Visit::Back => {
                            nav.back.pop();
                            nav.forward.push(previous);
                        }
                        Visit::Forward => {
                            nav.forward.pop();
                            nav.back.push(previous);
                        }
                        _ => {}
                    }
                    changed
                };
                if changed {
                    app.tree.selection().unselect_all();
                    app.search.set_text("");
                }
                // Row indices refer to the old listing until render_files rebuilds the model.
                if !changed && app.chooser.as_ref().is_some_and(|c| c.folders_only()) {
                    let paths = app.selection().into_iter().map(|e| e.path).collect();
                    app.tree.selection().unselect_all();
                    app.revealed.replace(paths);
                }
                app.entries.replace(entries);
                app.render_navigation();
                app.render_files();
                if skipped == 0 && app.chooser.as_ref().is_some_and(|c| c.folders_only()) {
                    return;
                }
                app.message(
                    &if skipped > 0 {
                        format!("Could not read {skipped} items in this folder.")
                    } else {
                        app.navigation.borrow().current.display().to_string()
                    },
                    skipped > 0,
                );
            },
        );
    }

    fn render_navigation(self: &Rc<Self>) {
        let nav = self.navigation.borrow();
        let current = &nav.current;
        self.back.set_sensitive(!nav.back.is_empty());
        self.forward.set_sensitive(!nav.forward.is_empty());
        self.up.set_sensitive(current.parent().is_some());
        let home = glib::home_dir();
        let title = if current == &home {
            "Home".into()
        } else if current == Path::new("/") {
            "Filesystem".into()
        } else {
            files::name(current)
        };
        self.title.set_text(&title);
        if self.chooser.is_none() {
            self.window
                .set_title(&format!("{} · Filum", self.title.text()));
        }
        self.location_stack.set_visible_child_name("crumbs");
        clear(&self.crumbs);
        let mut ancestry: Vec<_> = current
            .ancestors()
            .take_while(|path| !current.starts_with(&home) || path.starts_with(&home))
            .collect();
        ancestry.reverse();
        let truncated = ancestry.len() > 4;
        if truncated {
            ancestry.drain(..ancestry.len() - 4);
        }
        for (index, path) in ancestry.iter().enumerate() {
            if index > 0 || truncated {
                self.crumbs
                    .pack_start(&image("go-next-symbolic", 11), false, false, 0);
            }
            let path = path.to_path_buf();
            let title = if path == home {
                "Home".into()
            } else {
                files::name(&path)
            };
            let button = gtk::Button::new();
            let crumb = label(&title, "breadcrumb-label");
            truncate(&crumb, 18);
            button.add(&crumb);
            style(
                &button,
                if &path == current {
                    "crumb-current"
                } else {
                    "crumb"
                },
            );
            button.set_tooltip_text(Some(&path.to_string_lossy()));
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.navigate(path.clone(), Visit::New);
                }
            });
            self.crumbs.pack_start(&button, false, false, 0);
        }
        self.crumbs.show_all();
        drop(nav);
        self.render_places();
        self.render_cloud();
    }

    fn render_places(self: &Rc<Self>) {
        clear(&self.places);
        let current = self.navigation.borrow().current.clone();
        let mut locations = places()
            .into_iter()
            .map(|(title, icon, path)| (title.to_string(), icon, path, false))
            .collect::<Vec<_>>();
        for path in self
            .preferences
            .borrow()
            .favorites
            .iter()
            .filter_map(|value| path_from_uri(value))
        {
            if !locations.iter().any(|(_, _, known, _)| known == &path) {
                locations.push((files::name(&path), "starred-symbolic", path, true));
            }
        }
        for (title, icon, path, pinned) in locations {
            let button = action(icon, &title, "place");
            if path == current {
                style(&button, "active-place");
            }
            button.set_tooltip_text(Some(&path.to_string_lossy()));
            let weak = Rc::downgrade(self);
            let target = path.clone();
            button.connect_clicked(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.navigate(target.clone(), Visit::New);
                }
            });
            let line = hbox(0);
            line.pack_start(&button, true, true, 0);
            if pinned {
                let remove = icon_button("window-close-symbolic", "Remove pinned folder");
                style(&remove, "mini");
                let weak = Rc::downgrade(self);
                remove.connect_clicked(move |_| {
                    if let Some(app) = weak.upgrade() {
                        app.toggle_favorite(&path);
                    }
                });
                line.pack_end(&remove, false, false, 0);
            }
            self.places.pack_start(&line, false, false, 0);
        }
        self.places.show_all();
    }

    fn toggle_favorite(self: &Rc<Self>, path: &Path) {
        let key = uri(path);
        let mut preferences = self.preferences.borrow_mut();
        if let Some(index) = preferences.favorites.iter().position(|value| value == &key) {
            preferences.favorites.remove(index);
        } else {
            preferences.favorites.push(key);
        }
        drop(preferences);
        self.save();
        self.render_places();
    }

    fn render_files(self: &Rc<Self>) {
        let mut selected = self
            .selection()
            .into_iter()
            .map(|entry| entry.path)
            .collect::<std::collections::HashSet<_>>();
        let revealed = self.revealed.take();
        if !revealed.is_empty() {
            selected.extend(revealed.iter().cloned());
        }
        self.model.clear();
        let prefs = self.preferences.borrow();
        let query = self.search.text().trim().to_lowercase();
        let mut entries = self.entries.borrow_mut();
        let sort = Sort::ALL[prefs.sort.min(Sort::ALL.len() - 1)];
        files::sort(&mut entries, sort, prefs.descending, !prefs.mix_folders);
        let columns = self.tree.columns();
        for (index, key) in [Sort::Name, Sort::Modified, Sort::Type, Sort::Size]
            .into_iter()
            .enumerate()
        {
            columns[index].set_sort_indicator(key == sort);
            columns[index].set_sort_order(if prefs.descending {
                gtk::SortType::Descending
            } else {
                gtk::SortType::Ascending
            });
        }
        let image = image(
            if prefs.descending {
                "view-sort-descending-symbolic"
            } else {
                "view-sort-ascending-symbolic"
            },
            16,
        );
        self.direction.set_image(Some(&image));
        self.direction.set_tooltip_text(Some(if prefs.descending {
            "Descending. Click for ascending."
        } else {
            "Ascending. Click for descending."
        }));
        let mut count = 0;
        let mut selected_rows = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            if (!prefs.show_hidden && entry.hidden && !selected.contains(&entry.path))
                || !entry.name.to_lowercase().contains(&query)
                || self
                    .chooser
                    .as_ref()
                    .is_some_and(|chooser| !chooser.visible(entry))
            {
                continue;
            }
            let size = if entry.regular {
                files::size(entry.size)
            } else {
                "—".into()
            };
            let iter = self.model.insert_with_values(
                None,
                &[
                    (NAME, &entry.name),
                    (ICON, &self.icons.get(entry.kind.icon())),
                    (MODIFIED, &files::date(entry.modified)),
                    (TYPE, &entry.kind.name()),
                    (SIZE, &size),
                    (INDEX, &(index as u32)),
                ],
            );
            if selected.contains(&entry.path) {
                selected_rows.push(iter);
            }
            count += 1;
        }
        drop(entries);
        drop(prefs);
        self.count.set_text(&if query.is_empty() {
            format!("{count} {}", if count == 1 { "item" } else { "items" })
        } else {
            format!("{count} {}", if count == 1 { "match" } else { "matches" })
        });
        if count == 0 {
            self.empty.set_text(if query.is_empty() {
                "This folder is empty."
            } else {
                "No files match your filter."
            });
            self.files_stack.set_visible_child_name("empty");
        } else {
            self.files_stack.set_visible_child_name("files");
        }
        if !revealed.is_empty() {
            if let Some(iter) = selected_rows.first() {
                if let Some(path) = self.model.path(iter) {
                    self.tree
                        .set_cursor(&path, None::<&gtk::TreeViewColumn>, false);
                    self.tree.scroll_to_cell(
                        Some(&path),
                        None::<&gtk::TreeViewColumn>,
                        true,
                        0.5,
                        0.0,
                    );
                }
            }
        }
        for iter in selected_rows {
            self.tree.selection().select_iter(&iter);
        }
        self.preview_selection();
    }

    fn sort_column(self: &Rc<Self>, key: Sort) {
        let index = Sort::ALL.iter().position(|value| *value == key).unwrap() as u32;
        if self.sort.active() == Some(index) {
            self.reverse_sort();
        } else {
            self.preferences.borrow_mut().descending = matches!(key, Sort::Modified | Sort::Size);
            self.sort.set_active(Some(index));
        }
    }

    fn reverse_sort(self: &Rc<Self>) {
        let mut prefs = self.preferences.borrow_mut();
        prefs.descending = !prefs.descending;
        drop(prefs);
        self.render_files();
        self.save();
    }

    fn row_entry(&self, row: &gtk::TreePath) -> Option<Entry> {
        let iter = self.model.iter(row)?;
        let index: u32 = self.model.value(&iter, INDEX as i32).get().ok()?;
        self.entries.borrow().get(index as usize).cloned()
    }

    fn selection(&self) -> Vec<Entry> {
        let (rows, _) = self.tree.selection().selected_rows();
        rows.iter().filter_map(|row| self.row_entry(row)).collect()
    }

    fn open(self: &Rc<Self>, entry: &Entry) {
        if entry.kind == Kind::Folder {
            self.navigate(entry.path.clone(), Visit::New);
        } else if let Some(chooser) = &self.chooser {
            chooser.activate(self, entry);
        } else if let Err(error) =
            gio::AppInfo::launch_default_for_uri(&uri(&entry.path), gio::AppLaunchContext::NONE)
        {
            self.message(&format!("Could not open {}. {error}", entry.name), true);
        }
    }

    fn preview_selection(self: &Rc<Self>) {
        let sequence = self.preview_generation.get() + 1;
        self.preview_generation.set(sequence);
        let selection = self.selection();
        if self.chooser.as_ref().is_some_and(|c| c.folders_only()) {
            let target = match selection.as_slice() {
                [] => format!("Current folder: {}", self.navigation.borrow().current.display()),
                [entry] => format!("Selected folder: {}", entry.path.display()),
                many => format!("{} folders selected", many.len()),
            };
            self.status.set_ellipsize(pango::EllipsizeMode::Middle);
            self.message(&target, false);
            return;
        }
        self.preview_open.set_sensitive(selection.len() == 1);
        if selection.is_empty() {
            self.preview_name.set_text("");
            self.preview_caption.set_text("");
            self.preview_message(
                "text-x-preview-symbolic",
                "Select a file",
                "Its preview will appear here.",
            );
            return;
        }
        if selection.len() > 1 {
            self.preview_name
                .set_text(&format!("{} items selected", selection.len()));
            self.preview_caption.set_text("");
            self.preview_message(
                "edit-copy-symbolic",
                "Multiple selection",
                "Use the context menu to move, copy, or shelve these items.",
            );
            return;
        }
        let entry = selection.into_iter().next().unwrap();
        self.preview_name.set_text(&entry.name);
        self.preview_name.set_tooltip_text(Some(&entry.name));
        self.preview_caption.set_text(&format!(
            "{}{}\nModified {}",
            entry.kind.name(),
            if entry.regular {
                format!("  ·  {}", files::size(entry.size))
            } else {
                String::new()
            },
            files::date(entry.modified)
        ));
        self.preview_message(
            entry.kind.icon(),
            &entry.name,
            if entry.kind == Kind::Folder {
                "Open this folder to see its contents."
            } else {
                "Loading preview…"
            },
        );
        if entry.kind == Kind::Folder {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(140), move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            if app.preview_generation.get() != sequence {
                return;
            }
            let kind = entry.kind;
            let weak = Rc::downgrade(&app);
            bg(
                move || preview::read(&entry),
                move |content| {
                    let Some(app) = weak.upgrade() else {
                        return;
                    };
                    if app.preview_generation.get() == sequence {
                        app.render_preview(kind, content.decode());
                    }
                },
            );
        });
    }

    fn preview_message(&self, icon: &str, title: &str, details: &str) {
        clear(&self.preview_content);
        let box_ = vbox(9);
        box_.set_halign(gtk::Align::Center);
        box_.set_valign(gtk::Align::Center);
        let icon = image(icon, 32);
        style(&icon, "preview-icon");
        box_.pack_start(&icon, false, false, 0);
        let title = label(title, "preview-prompt");
        title.set_xalign(0.5);
        truncate(&title, 23);
        box_.pack_start(&title, false, false, 0);
        let detail = label(details, "muted");
        detail.set_xalign(0.5);
        detail.set_justify(gtk::Justification::Center);
        detail.set_line_wrap(true);
        detail.set_max_width_chars(24);
        box_.pack_start(&detail, false, false, 0);
        self.preview_content.pack_start(&box_, true, true, 12);
        self.preview_content.show_all();
    }

    fn render_preview(&self, kind: Kind, preview: preview::Preview) {
        clear(&self.preview_content);
        match preview {
            preview::Preview::Message(message) => {
                self.preview_message(kind.icon(), kind.name(), &message)
            }
            preview::Preview::Text(text) => {
                let view = gtk::TextView::new();
                view.set_editable(false);
                view.set_cursor_visible(false);
                view.set_monospace(true);
                view.set_wrap_mode(gtk::WrapMode::WordChar);
                view.set_left_margin(10);
                view.set_right_margin(10);
                view.set_top_margin(11);
                if let Some(buffer) = view.buffer() {
                    buffer.set_text(&text);
                }
                style(&view, "text-preview");
                self.preview_content
                    .pack_start(&scroll(&view), true, true, 0);
            }
            preview::Preview::Image(pixbuf) => {
                let picture = gtk::DrawingArea::new();
                picture.connect_draw(move |area, canvas| {
                    let width = (area.allocated_width() - 14).max(1) as f64;
                    let height = (area.allocated_height() - 14).max(1) as f64;
                    let scale = (width / pixbuf.width() as f64)
                        .min(height / pixbuf.height() as f64)
                        .min(1.0);
                    canvas.translate(
                        (area.allocated_width() as f64 - pixbuf.width() as f64 * scale) / 2.0,
                        (area.allocated_height() as f64 - pixbuf.height() as f64 * scale) / 2.0,
                    );
                    canvas.scale(scale, scale);
                    canvas.set_source_pixbuf(&pixbuf, 0.0, 0.0);
                    let _ = canvas.paint();
                    glib::Propagation::Proceed
                });
                self.preview_content.pack_start(&picture, true, true, 0);
            }
        }
        self.preview_content.show_all();
    }

    fn message(&self, text: &str, error: bool) {
        self.status.set_text(text);
        self.status.set_tooltip_text(Some(text));
        self.status_icon.set_from_icon_name(
            Some(if error {
                "dialog-warning-symbolic"
            } else {
                "emblem-ok-symbolic"
            }),
            gtk::IconSize::Menu,
        );
        self.status_icon.set_pixel_size(13);
        if error {
            style(&self.status, "error");
        } else {
            self.status.style_context().remove_class("error");
        }
    }

    fn save(&self) {
        if self.chooser.is_some() {
            return;
        }
        if let Err(error) = self.preferences.borrow().save() {
            self.message(&format!("Could not save preferences. {error}"), true);
        }
    }
}

fn entered_path(text: &str, base: &Path) -> PathBuf {
    if text == "~" {
        return glib::home_dir();
    }
    if let Some(path) = text.strip_prefix("~/") {
        return glib::home_dir().join(path);
    }
    if text.starts_with("file:") {
        if let Some(path) = path_from_uri(text) {
            return path;
        }
    }
    base.join(text)
}

fn clear(container: &gtk::Box) {
    for child in container.children() {
        container.remove(&child);
    }
}

fn uri_targets() -> [gtk::TargetEntry; 1] {
    [gtk::TargetEntry::new(
        "text/uri-list",
        gtk::TargetFlags::empty(),
        0,
    )]
}

fn set_uris(data: &gtk::SelectionData, paths: &[PathBuf]) {
    let uris: Vec<_> = paths.iter().map(|path| uri(path)).collect();
    let values: Vec<_> = uris.iter().map(String::as_str).collect();
    data.set_uris(&values);
}

fn dropped_paths(data: &gtk::SelectionData) -> Vec<PathBuf> {
    data.uris()
        .iter()
        .filter_map(|value| path_from_uri(value))
        .collect()
}

fn menu_item(menu: &gtk::Menu, title: &str, callback: impl Fn() + 'static) {
    let item = gtk::MenuItem::with_label(title);
    item.connect_activate(move |_| callback());
    menu.append(&item);
}

impl App {
    fn context_menu(self: &Rc<Self>, event: Option<&gdk::Event>) {
        let selected = self.selection();
        let paths = selected
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>();
        let menu = gtk::Menu::new();
        if selected.len() == 1 {
            let weak = Rc::downgrade(self);
            let entry = selected[0].clone();
            menu_item(&menu, "Open", move || {
                if let Some(app) = weak.upgrade() {
                    app.open(&entry);
                }
            });
            menu.append(&gtk::SeparatorMenuItem::new());
        }
        if !paths.is_empty() {
            for (title, moving) in [("Move to folder…", true), ("Copy to folder…", false)] {
                let weak = Rc::downgrade(self);
                let paths = paths.clone();
                menu_item(&menu, title, move || {
                    if let Some(app) = weak.upgrade() {
                        app.picker(paths.clone(), moving);
                    }
                });
            }
            let weak = Rc::downgrade(self);
            let paths = paths.clone();
            menu_item(&menu, "Add to shelf", move || {
                if let Some(app) = weak.upgrade() {
                    app.add_to_shelf(paths.clone());
                }
            });
            menu.append(&gtk::SeparatorMenuItem::new());
        }
        let folder = match selected.as_slice() {
            [] => Some(self.navigation.borrow().current.clone()),
            [entry] if entry.kind == Kind::Folder => Some(entry.path.clone()),
            _ => None,
        };
        if let Some(folder) = folder {
            let pinned = self.preferences.borrow().favorites.contains(&uri(&folder));
            let built_in = places().iter().any(|(_, _, path)| path == &folder);
            if !built_in {
                let weak = Rc::downgrade(self);
                menu_item(
                    &menu,
                    if pinned {
                        "Unpin folder"
                    } else {
                        "Pin folder to sidebar"
                    },
                    move || {
                        if let Some(app) = weak.upgrade() {
                            app.toggle_favorite(&folder);
                        }
                    },
                );
            }
        }
        if paths.is_empty() {
            let weak = Rc::downgrade(self);
            menu_item(&menu, "New folder…", move || {
                if let Some(app) = weak.upgrade() {
                    app.create_folder();
                }
            });
            let weak = Rc::downgrade(self);
            menu_item(&menu, "Refresh", move || {
                if let Some(app) = weak.upgrade() {
                    app.refresh();
                }
            });
        }
        menu.show_all();
        menu.popup_at_pointer(event);
    }

    fn create_folder(self: &Rc<Self>) {
        let folder = self.navigation.borrow().current.clone();
        let weak = Rc::downgrade(self);
        dialogs::new_folder(&self.window, folder, move |path| {
            if let Some(app) = weak.upgrade() {
                if app.chooser.as_ref().is_some_and(|c| c.folders_only()) {
                    app.navigate(path, Visit::New);
                } else {
                    app.refresh();
                }
            }
        });
    }

    fn transfer(self: &Rc<Self>, paths: Vec<PathBuf>, destination: PathBuf, moving: bool) {
        if paths.is_empty() {
            return;
        }
        if self.transfer_busy.replace(true) {
            self.message("A file transfer is already running.", true);
            return;
        }
        self.message(
            &format!(
                "{} {} {}…",
                if moving { "Moving" } else { "Copying" },
                paths.len(),
                if paths.len() == 1 { "item" } else { "items" }
            ),
            false,
        );
        let weak = Rc::downgrade(self);
        let target_name = destination.display().to_string();
        bg(
            move || {
                let mut completed = Vec::new();
                let mut errors = Vec::new();
                for path in paths {
                    match files::transfer(&path, &destination, moving) {
                        Ok(target) => completed.push((path, target)),
                        Err(error) => errors.push(format!("{} — {error}", files::name(&path))),
                    }
                }
                (completed, errors)
            },
            move |(completed, errors)| {
                let Some(app) = weak.upgrade() else {
                    return;
                };
                app.transfer_busy.set(false);
                if moving && !completed.is_empty() {
                    let mut prefs = app.preferences.borrow_mut();
                    for (source, target) in &completed {
                        for slot in &mut prefs.shelf {
                            if let Some(path) = path_from_uri(slot) {
                                if path == *source {
                                    *slot = uri(target);
                                } else if let Ok(relative) = path.strip_prefix(source) {
                                    *slot = uri(&target.join(relative));
                                }
                            }
                        }
                    }
                    let mut seen = std::collections::HashSet::new();
                    prefs.shelf.retain(|slot| seen.insert(slot.clone()));
                    drop(prefs);
                    app.render_shelf();
                    app.save();
                }
                let verb = if moving { "Moved" } else { "Copied" };
                let summary = format!(
                    "{verb} {} {} to {target_name}",
                    completed.len(),
                    if completed.len() == 1 {
                        "item"
                    } else {
                        "items"
                    }
                );
                app.refresh();
                if !errors.is_empty() {
                    dialogs::notice(
                        &app.window,
                        &format!("{summary}. {} failed.", errors.len()),
                        &errors.join("\n"),
                        true,
                    );
                } else {
                    app.message(&summary, false);
                }
            },
        );
    }
}
