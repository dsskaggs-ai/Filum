use super::invalid;
use crate::ui::App;
use glib::{thread_guard::ThreadGuard, variant::ObjectPath};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::OsString,
    os::unix::ffi::OsStringExt,
    path::{Component, Path, PathBuf},
    rc::Rc,
};

pub const NAME: &str = "org.freedesktop.impl.portal.desktop.filum";
const REQUEST: &str = "org.freedesktop.impl.portal.Request";

const CHOOSER_XML: &str = r#"<node><interface name="org.freedesktop.impl.portal.FileChooser">
  <method name="OpenFile"><arg type="o"/><arg type="s"/><arg type="s"/><arg type="s"/><arg type="a{sv}"/>
    <arg type="u" direction="out"/><arg type="a{sv}" direction="out"/></method>
  <method name="SaveFile"><arg type="o"/><arg type="s"/><arg type="s"/><arg type="s"/><arg type="a{sv}"/>
    <arg type="u" direction="out"/><arg type="a{sv}" direction="out"/></method>
  <method name="SaveFiles"><arg type="o"/><arg type="s"/><arg type="s"/><arg type="s"/><arg type="a{sv}"/>
    <arg type="u" direction="out"/><arg type="a{sv}" direction="out"/></method>
</interface></node>"#;
const REQUEST_XML: &str = r#"<node><interface name="org.freedesktop.impl.portal.Request">
  <method name="Close"/><signal name="Created"/><property name="version" type="u" access="read"/>
</interface></node>"#;

pub type Filter = (String, Vec<(u32, String)>);
type Choice = (String, String, Vec<(String, String)>, String);

pub enum Mode {
    Open { directories: bool, multiple: bool },
    Save { name: OsString },
    SaveMany { names: Vec<OsString> },
}

pub struct ChooserOptions {
    pub mode: Mode,
    pub folder: PathBuf,
    pub accept_label: String,
    pub modal: bool,
    pub filters: Vec<Filter>,
    pub filter: usize,
    pub choices: Vec<Choice>,
}

pub struct Results {
    pub paths: Vec<PathBuf>,
    pub choices: Vec<(String, String)>,
    pub filter: Option<Filter>,
}

fn option<T: glib::variant::FromVariant>(dict: &glib::VariantDict, key: &str) -> Option<T> {
    dict.lookup(key).ok().flatten()
}

fn bytes_path(mut bytes: Vec<u8>) -> Option<PathBuf> {
    if bytes.last() == Some(&0) {
        bytes.pop();
    }
    if bytes.is_empty() || bytes.contains(&0) {
        return None;
    }
    Some(PathBuf::from(OsString::from_vec(bytes)))
}

pub fn basename(path: &Path) -> bool {
    matches!(path.components().next(), Some(Component::Normal(name)) if path.as_os_str() == name)
}

impl ChooserOptions {
    fn parse(method: &str, dict: &glib::VariantDict) -> Result<Self, &'static str> {
        let folder = option(dict, "current_folder")
            .and_then(bytes_path)
            .filter(|p| p.is_absolute());
        let current_file = option(dict, "current_file")
            .and_then(bytes_path)
            .filter(|p| p.is_absolute());
        let (mode, default_label) = match method {
            "OpenFile" => {
                let directories = option(dict, "directory").unwrap_or(false);
                (
                    Mode::Open {
                        directories,
                        multiple: option(dict, "multiple").unwrap_or(false),
                    },
                    if directories { "_Select" } else { "_Open" },
                )
            }
            "SaveFile" => {
                let name = option::<String>(dict, "current_name")
                    .map(OsString::from)
                    .or_else(|| current_file.as_ref()?.file_name().map(ToOwned::to_owned))
                    .unwrap_or_default();
                (Mode::Save { name }, "_Save")
            }
            "SaveFiles" => {
                let files: Vec<Vec<u8>> = option(dict, "files").unwrap_or_default();
                let names: Option<Vec<_>> = files
                    .into_iter()
                    .map(|name| {
                        bytes_path(name)
                            .filter(|path| basename(path))
                            .map(PathBuf::into_os_string)
                    })
                    .collect();
                let Some(names) = names.filter(|names| !names.is_empty()) else {
                    return Err("SaveFiles requires valid, single-component file names.");
                };
                (Mode::SaveMany { names }, "_Save Here")
            }
            _ => return Err("Unsupported FileChooser method."),
        };
        let mut filters: Vec<Filter> = option(dict, "filters").unwrap_or_default();
        let mut filter = 0;
        if let Some(current) = option(dict, "current_filter") {
            filter = filters
                .iter()
                .position(|entry| entry == &current)
                .unwrap_or_else(|| {
                    filters.push(current);
                    filters.len() - 1
                });
        }
        let folder = folder
            .or_else(|| current_file.and_then(|path| path.parent().map(Path::to_path_buf)))
            .filter(|path| path.is_dir())
            .unwrap_or_else(glib::home_dir);
        Ok(Self {
            mode,
            folder,
            accept_label: option::<String>(dict, "accept_label")
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| default_label.into()),
            modal: option(dict, "modal").unwrap_or(true),
            filters,
            filter,
            choices: option(dict, "choices").unwrap_or_default(),
        })
    }

    pub fn title(&self) -> &'static str {
        match self.mode {
            Mode::Open {
                directories: true, ..
            } => "Select Folder",
            Mode::Open { .. } => "Open File",
            Mode::Save { .. } => "Save File",
            Mode::SaveMany { .. } => "Save Files",
        }
    }
}

struct Request {
    sender: String,
    registration: gio::RegistrationId,
    browser: Rc<App>,
    reply: gio::DBusMethodInvocation,
}

struct Portal {
    app: gtk::Application,
    request_info: gio::DBusInterfaceInfo,
    requests: RefCell<HashMap<String, Request>>,
}

impl Portal {
    fn finish(&self, bus: &gio::DBusConnection, path: &str, selection: Option<Results>) {
        let Some(request) = self.requests.borrow_mut().remove(path) else {
            return;
        };
        let _ = bus.unregister_object(request.registration);
        let values = glib::VariantDict::new(None);
        let response = if let Some(result) = selection {
            let uris: Vec<String> = result
                .paths
                .iter()
                .map(|path| gio::File::for_path(path).uri().to_string())
                .collect();
            values.insert("uris", uris);
            if !result.choices.is_empty() {
                values.insert("choices", result.choices);
            }
            if let Some(filter) = result.filter {
                values.insert("current_filter", filter);
            }
            0u32
        } else {
            1u32
        };
        request
            .reply
            .return_value(Some(&glib::Variant::tuple_from_iter([
                response.to_variant(),
                values.end(),
            ])));
        request.browser.close_window();
    }

    fn begin(
        self: &Rc<Self>,
        bus: gio::DBusConnection,
        sender: &str,
        method: &str,
        parameters: glib::Variant,
        reply: gio::DBusMethodInvocation,
    ) {
        let Some((handle, _, parent, title, options)) =
            parameters.get::<(ObjectPath, String, String, String, glib::VariantDict)>()
        else {
            invalid(reply, "Invalid chooser arguments.");
            return;
        };
        let path = handle.as_str();
        if !path.starts_with("/org/freedesktop/portal/desktop/request/")
            || self.requests.borrow().contains_key(path)
        {
            invalid(reply, "The request handle is invalid or already active.");
            return;
        }
        let options = match ChooserOptions::parse(method, &options) {
            Ok(options) => options,
            Err(error) => {
                invalid(reply, error);
                return;
            }
        };

        let owner = sender.to_string();
        let portal = std::sync::Mutex::new(ThreadGuard::new(Rc::downgrade(self)));
        let registration = bus.register_object(
            path,
            &self.request_info,
            move |bus, sender, path, _, _, _, close| {
                if sender != owner {
                    close.return_dbus_error(
                        "org.freedesktop.DBus.Error.AccessDenied",
                        "Only the caller can cancel this request.",
                    );
                    return;
                }
                close.return_value(None);
                let portal = portal.lock().unwrap().get_ref().upgrade();
                if let Some(portal) = portal {
                    portal.finish(&bus, path, None);
                }
            },
            |_, _, _, _, _| 2u32.to_variant(),
            |_, _, _, _, _, _| false,
        );
        let registration = match registration {
            Ok(registration) => registration,
            Err(error) => {
                reply.return_dbus_error("org.freedesktop.DBus.Error.Failed", &error.to_string());
                return;
            }
        };
        let callback_bus = bus.clone();
        let callback_path = path.to_string();
        let portal = Rc::downgrade(self);
        let browser = App::new_chooser(&self.app, title, &parent, options, move |selection| {
            if let Some(portal) = portal.upgrade() {
                portal.finish(&callback_bus, &callback_path, selection);
            }
        });
        self.requests.borrow_mut().insert(
            path.to_string(),
            Request {
                sender: sender.into(),
                registration,
                browser,
                reply,
            },
        );
        let _ = bus.emit_signal(Some(sender), path, REQUEST, "Created", None);
    }
}

pub fn export(
    bus: &gio::DBusConnection,
    app: gtk::Application,
) -> Result<(gio::RegistrationId, gio::SignalSubscriptionId), glib::Error> {
    let portal = Rc::new(Portal {
        app,
        request_info: gio::DBusNodeInfo::for_xml(REQUEST_XML)?
            .lookup_interface(REQUEST)
            .unwrap(),
        requests: RefCell::new(HashMap::new()),
    });
    let interface = gio::DBusNodeInfo::for_xml(CHOOSER_XML)?
        .lookup_interface("org.freedesktop.impl.portal.FileChooser")
        .unwrap();
    let state = std::sync::Mutex::new(ThreadGuard::new(portal.clone()));
    let registration = bus.register_object(
        "/org/freedesktop/portal/desktop",
        &interface,
        move |bus, sender, _, _, method, options, reply| {
            let portal = state.lock().unwrap().get_ref().clone();
            portal.begin(bus, sender, method, options, reply);
        },
        |_, _, _, _, _| 0u32.to_variant(),
        |_, _, _, _, _, _| false,
    )?;
    let subscription = bus.signal_subscribe(
        Some("org.freedesktop.DBus"),
        Some("org.freedesktop.DBus"),
        Some("NameOwnerChanged"),
        Some("/org/freedesktop/DBus"),
        None,
        gio::DBusSignalFlags::NONE,
        move |bus, _, _, _, _, parameters| {
            let Some((name, _, owner)) = parameters.get::<(String, String, String)>() else {
                return;
            };
            if !name.starts_with(':') || !owner.is_empty() {
                return;
            }
            let paths: Vec<_> = portal
                .requests
                .borrow()
                .iter()
                .filter(|(_, request)| request.sender == name)
                .map(|(path, _)| path.clone())
                .collect();
            for path in paths {
                portal.finish(bus, &path, None);
            }
        },
    );
    Ok((registration, subscription))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn save_files_preserves_non_utf8_names_and_rejects_path_components() {
        let options = glib::VariantDict::new(None);
        options.insert("files", vec![b"image-\xff.png\0".to_vec()]);
        let chooser = ChooserOptions::parse("SaveFiles", &options).unwrap();
        let Mode::SaveMany { names } = chooser.mode else {
            panic!("expected SaveFiles")
        };
        assert_eq!(names[0].as_bytes(), b"image-\xff.png");
        for invalid in [
            b"../other\0".as_slice(),
            b"/etc/hosts\0",
            b"child/\0",
            b"x\0y\0",
        ] {
            options.insert("files", vec![invalid.to_vec()]);
            assert!(ChooserOptions::parse("SaveFiles", &options).is_err());
        }
    }
}
