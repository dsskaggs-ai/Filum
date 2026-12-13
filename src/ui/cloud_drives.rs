use super::*;

impl App {
    pub(super) fn refresh_cloud(self: &Rc<Self>) {
        if !cloud::installed() || self.cloud_busy.get() {
            return;
        }
        let weak = Rc::downgrade(self);
        bg(cloud::remotes, move |result| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            match result {
                Ok(remotes) => {
                    app.remotes.replace(remotes);
                    app.render_cloud();
                }
                Err(error) => app.message(&format!("Could not load rclone drives. {error}"), true),
            }
        });
    }

    pub(super) fn watch_cloud(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let initial = self.remotes.borrow().len();
        let mut ticks = 30;
        glib::timeout_add_local(std::time::Duration::from_secs(4), move || {
            let Some(app) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if ticks == 0 || app.remotes.borrow().len() > initial {
                return glib::ControlFlow::Break;
            }
            ticks -= 1;
            app.refresh_cloud();
            glib::ControlFlow::Continue
        });
    }

    pub(super) fn render_cloud(self: &Rc<Self>) {
        clear(&self.drives);
        let remotes = self.remotes.borrow();
        if remotes.is_empty() {
            let help = label("No drives connected", "cloud-empty");
            self.drives.pack_start(&help, false, false, 0);
        }
        let current = self.navigation.borrow().current.clone();
        for remote in remotes.iter() {
            let mounted = remote.mounted();
            let button = action("drive-remote-symbolic", &remote.name, "place");
            if mounted && current.starts_with(remote.path()) {
                style(&button, "active-place");
            }
            button.set_sensitive(!self.cloud_busy.get());
            button.set_tooltip_text(Some(&format!(
                "{} · {}",
                remote.provider_name(),
                if mounted {
                    "Open mounted drive"
                } else {
                    "Mount drive"
                }
            )));
            let line = hbox(1);
            line.pack_start(&button, true, true, 0);
            let weak = Rc::downgrade(self);
            let drive = remote.clone();
            button.connect_clicked(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.mount_drive(drive.clone());
                }
            });
            if mounted {
                let eject = icon_button("media-eject-symbolic", "Unmount cloud drive");
                style(&eject, "mini");
                eject.set_sensitive(!self.cloud_busy.get());
                let weak = Rc::downgrade(self);
                let drive = remote.clone();
                eject.connect_clicked(move |_| {
                    if let Some(app) = weak.upgrade() {
                        app.unmount_drive(drive.clone());
                    }
                });
                line.pack_end(&eject, false, false, 0);
            }
            self.drives.pack_start(&line, false, false, 0);
        }
        self.drives.show_all();
    }

    fn mount_drive(self: &Rc<Self>, remote: cloud::Remote) {
        if remote.mounted() {
            self.navigate(remote.path(), Visit::New);
            return;
        }
        if self.cloud_busy.replace(true) {
            return;
        }
        self.render_cloud();
        self.message(&format!("Connecting {}…", remote.name), false);
        let weak = Rc::downgrade(self);
        bg(
            move || cloud::mount(&remote),
            move |result| {
                let Some(app) = weak.upgrade() else {
                    return;
                };
                app.cloud_busy.set(false);
                app.render_cloud();
                match result {
                    Ok(path) => app.navigate(path, Visit::New),
                    Err(error) => {
                        dialogs::notice(&app.window, "Could not connect cloud drive", &error, true)
                    }
                }
            },
        );
    }

    fn unmount_drive(self: &Rc<Self>, remote: cloud::Remote) {
        if self.transfer_busy.get() {
            self.message(
                "Wait for the active transfer before disconnecting the drive.",
                true,
            );
            return;
        }
        if self.cloud_busy.replace(true) {
            return;
        }
        self.render_cloud();
        let path = remote.path();
        let weak = Rc::downgrade(self);
        bg(
            move || cloud::unmount(&remote),
            move |result| {
                let Some(app) = weak.upgrade() else {
                    return;
                };
                app.cloud_busy.set(false);
                app.render_cloud();
                match result {
                    Ok(()) => {
                        let on_drive = app.navigation.borrow().current.starts_with(&path);
                        if on_drive {
                            app.navigate(glib::home_dir(), Visit::New);
                        } else {
                            app.message("Cloud drive disconnected.", false);
                        }
                    }
                    Err(error) => dialogs::notice(
                        &app.window,
                        "Could not disconnect cloud drive",
                        &error,
                        true,
                    ),
                }
            },
        );
    }
}
