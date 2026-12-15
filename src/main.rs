mod cloud;
mod desktop;
mod files;
mod preview;
mod ui;

use gtk::{gio, glib, prelude::*};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

fn main() -> glib::ExitCode {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    let location = match arguments.as_slice() {
        [] => None,
        [option] if option == "--file-chooser-service" => {
            return desktop::run(desktop::Service::Chooser)
        }
        [option] if option == "--file-manager-service" => {
            return desktop::run(desktop::Service::Manager)
        }
        [path] if path == "--help" || path == "-h" => {
            println!("Usage: filum [DIRECTORY | --file-chooser-service | --file-manager-service]");
            return glib::ExitCode::SUCCESS;
        }
        [path] => match PathBuf::from(path).canonicalize() {
            Ok(path) if path.is_dir() => Some(gio::File::for_path(path).uri()),
            _ => {
                eprintln!("Choose an existing directory.");
                return glib::ExitCode::FAILURE;
            }
        },
        _ => {
            eprintln!("Usage: filum [DIRECTORY]");
            return glib::ExitCode::FAILURE;
        }
    };

    let application = gtk::Application::new(
        Some("io.github.filum.Filum"),
        gio::ApplicationFlags::HANDLES_OPEN,
    );
    let instance = Rc::new(RefCell::new(None::<Rc<ui::App>>));
    let on_activate = instance.clone();
    application.connect_activate(move |application| {
        if let Some(app) = on_activate.borrow().as_ref() {
            app.present();
            return;
        }
        let app = ui::App::new(application, glib::home_dir());
        app.present();
        on_activate.replace(Some(app));
    });
    application.connect_open(move |application, locations, _| {
        let Some(path) = locations.first().and_then(|file| file.path()) else {
            application.activate();
            return;
        };
        if let Some(app) = instance.borrow().as_ref() {
            app.open_folder(path);
            app.present();
            return;
        }
        let app = ui::App::new(application, path);
        app.present();
        instance.replace(Some(app));
    });
    if let Some(location) = location {
        application.run_with_args(&["filum", location.as_str()])
    } else {
        application.run_with_args(&["filum"])
    }
}
