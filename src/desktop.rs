mod manager;
mod parent;
mod portal;

pub use parent::set_parent;
pub use portal::{basename, ChooserOptions, Filter, Mode, Results};

use gtk::{gio, glib, prelude::*};
use std::error::Error;

pub enum Service {
    Chooser,
    Manager,
}

pub fn run(service: Service) -> glib::ExitCode {
    if let Err(error) = serve(service) {
        eprintln!("Filum: {error}");
        return glib::ExitCode::FAILURE;
    }
    glib::ExitCode::SUCCESS
}

fn serve(service: Service) -> Result<(), Box<dyn Error>> {
    gtk::init()?;
    let (app_id, name) = match service {
        Service::Chooser => ("io.github.filum.Chooser", portal::NAME),
        Service::Manager => ("io.github.filum.FileManager", manager::NAME),
    };
    let app = gtk::Application::new(Some(app_id), gio::ApplicationFlags::NON_UNIQUE);
    app.register(gio::Cancellable::NONE)?;
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
    let (registration, subscription) = match service {
        Service::Chooser => {
            let (registration, subscription) = portal::export(&bus, app)?;
            (registration, Some(subscription))
        }
        Service::Manager => (manager::export(&bus, app)?, None),
    };
    // Export before acquiring the name so activation can deliver its first method immediately.
    let result = bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "RequestName",
        Some(&(name, 4u32).to_variant()), // DBUS_NAME_FLAG_DO_NOT_QUEUE
        None,
        gio::DBusCallFlags::NONE,
        5000,
        gio::Cancellable::NONE,
    )?;
    if result.get::<(u32,)>() != Some((1,)) {
        return Err(format!("The session bus name {name} already has an owner.").into());
    }
    let event_loop = glib::MainLoop::new(None, false);
    let quit = event_loop.clone();
    let _term = glib::unix_signal_add_local(libc::SIGTERM, move || {
        quit.quit();
        glib::ControlFlow::Break
    });
    event_loop.run();
    if let Some(subscription) = subscription {
        bus.signal_unsubscribe(subscription);
    }
    let _ = bus.unregister_object(registration);
    Ok(())
}

fn invalid(call: gio::DBusMethodInvocation, message: &str) {
    call.return_dbus_error("org.freedesktop.DBus.Error.InvalidArgs", message);
}
