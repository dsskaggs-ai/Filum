use super::invalid;
use crate::{files, ui::App};
use glib::thread_guard::ThreadGuard;
use gtk::{gio, glib, prelude::*};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    rc::Rc,
};

pub const NAME: &str = "org.freedesktop.FileManager1";
const XML: &str = r#"<node><interface name="org.freedesktop.FileManager1">
  <method name="ShowFolders"><arg type="as" name="URIs"/><arg type="s" name="StartupId"/></method>
  <method name="ShowItems"><arg type="as" name="URIs"/><arg type="s" name="StartupId"/></method>
  <method name="ShowItemProperties"><arg type="as" name="URIs"/><arg type="s" name="StartupId"/></method>
</interface></node>"#;

struct Manager {
    app: gtk::Application,
    windows: RefCell<HashMap<gtk::ApplicationWindow, Rc<App>>>,
}

impl Manager {
    fn open(self: &Rc<Self>, folder: PathBuf, items: Vec<PathBuf>, startup: &str) {
        let window = App::new_manager(&self.app, folder, startup);
        window.reveal(items);
        let manager = Rc::downgrade(self);
        window.window().connect_destroy(move |window| {
            if let Some(manager) = manager.upgrade() {
                manager.windows.borrow_mut().remove(window);
            }
        });
        self.windows
            .borrow_mut()
            .insert(window.window().clone(), window.clone());
        window.present();
    }

    fn dispatch(
        self: &Rc<Self>,
        method: &str,
        paths: Vec<PathBuf>,
        startup: &str,
    ) -> std::io::Result<()> {
        match method {
            "ShowFolders" => {
                let folders: std::collections::BTreeSet<_> = paths
                    .into_iter()
                    .map(|path| {
                        let path = path.canonicalize()?;
                        if !path.is_dir() {
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::NotADirectory,
                                "Expected a folder.",
                            ));
                        }
                        Ok(path)
                    })
                    .collect::<Result<_, _>>()?;
                for path in folders {
                    self.open(path, Vec::new(), startup);
                }
            }
            "ShowItems" => {
                let mut groups = BTreeMap::<PathBuf, Vec<PathBuf>>::new();
                for path in paths {
                    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
                        let parent = parent.canonicalize()?;
                        let item = parent.join(name);
                        item.symlink_metadata()?;
                        groups.entry(parent).or_default().push(item);
                    } else {
                        groups.entry(path).or_default();
                    }
                }
                for (parent, items) in groups {
                    self.open(parent, items, startup);
                }
            }
            "ShowItemProperties" => {
                let details: Vec<_> = paths
                    .iter()
                    .map(|path| properties(path))
                    .collect::<Result<_, _>>()?;
                for (path, details) in paths.iter().zip(details) {
                    let dialog = gtk::MessageDialog::new(
                        gtk::Window::NONE,
                        gtk::DialogFlags::empty(),
                        gtk::MessageType::Info,
                        gtk::ButtonsType::Close,
                        &files::name(path),
                    );
                    dialog.set_application(Some(&self.app));
                    dialog.set_title("File Properties");
                    if !startup.is_empty() {
                        dialog.set_startup_id(startup);
                    }
                    dialog.set_secondary_text(Some(&details));
                    // The response handler owns the dialog's lifetime.
                    dialog.connect_response(|dialog, _| unsafe { dialog.destroy() });
                    dialog.present();
                }
            }
            _ => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    "Unknown FileManager1 method.",
                ))
            }
        }
        Ok(())
    }
}

fn properties(path: &Path) -> std::io::Result<String> {
    let meta = path.symlink_metadata()?;
    let entry = files::Entry::read(path.to_path_buf())?;
    let kind = if meta.is_symlink() {
        "Symbolic link"
    } else {
        entry.kind.name()
    };
    let mut fields = vec![
        format!("Type    {kind}"),
        format!("Path    {}", path.display()),
        format!("Modified    {}", files::date(meta.modified().ok())),
        format!("Permissions    {:04o}", meta.permissions().mode() & 0o7777),
    ];
    if meta.is_file() {
        fields.push(format!("Size    {}", files::size(meta.len())));
    }
    if meta.is_symlink() {
        fields.push(format!("Target    {}", path.read_link()?.display()));
    }
    Ok(fields.join("\n"))
}

pub fn export(
    bus: &gio::DBusConnection,
    app: gtk::Application,
) -> Result<gio::RegistrationId, glib::Error> {
    let state = std::sync::Mutex::new(ThreadGuard::new(Rc::new(Manager {
        app,
        windows: RefCell::default(),
    })));
    let info = gio::DBusNodeInfo::for_xml(XML)?
        .lookup_interface(NAME)
        .unwrap();
    bus.register_object(
        "/org/freedesktop/FileManager1",
        &info,
        move |_, _, _, _, method, parameters, reply| {
            let Some((uris, startup)) = parameters.get::<(Vec<String>, String)>() else {
                invalid(reply, "Expected a list of file URIs and a startup ID.");
                return;
            };
            let paths: Option<Vec<_>> = uris
                .iter()
                .map(|uri| {
                    if !uri.starts_with("file://") {
                        return None;
                    }
                    gio::File::for_uri(uri)
                        .path()
                        .filter(|path| path.is_absolute())
                })
                .collect();
            let Some(paths) = paths else {
                invalid(reply, "Filum requires local file:// URIs.");
                return;
            };
            let manager = state.lock().unwrap().get_ref().clone();
            match manager.dispatch(method, paths, &startup) {
                Ok(()) => reply.return_value(None),
                Err(error) => {
                    reply.return_dbus_error("org.freedesktop.DBus.Error.Failed", &error.to_string())
                }
            }
        },
        |_, _, _, _, _| 0u32.to_variant(),
        |_, _, _, _, _, _| false,
    )
}
