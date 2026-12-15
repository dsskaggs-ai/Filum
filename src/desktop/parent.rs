use glib::translate::{from_glib, from_glib_full, IntoGlib, ToGlibPtr};
use gtk::{gdk, glib, prelude::*};
use std::ffi::CString;

// GTK 3 exposes these native parent import functions through libgdk-3.
extern "C" {
    fn gdk_wayland_display_get_type() -> glib::ffi::GType;
    fn gdk_wayland_window_set_transient_for_exported(
        window: *mut gdk::ffi::GdkWindow,
        handle: *const libc::c_char,
    ) -> glib::ffi::gboolean;
    fn gdk_x11_display_get_type() -> glib::ffi::GType;
    fn gdk_x11_window_foreign_new_for_display(
        display: *mut gdk::ffi::GdkDisplay,
        window: libc::c_ulong,
    ) -> *mut gdk::ffi::GdkWindow;
}

pub fn set_parent(window: &gtk::ApplicationWindow, parent: &str, modal: bool) {
    window.set_modal(modal);
    window.set_type_hint(gdk::WindowTypeHint::Dialog);
    if parent.is_empty() {
        return;
    }
    window.realize();
    let Some(native) = window.window() else {
        return;
    };
    let display = native.display();
    // GDK's backend-specific functions require a window from the corresponding backend.
    unsafe {
        if let Some(handle) = parent.strip_prefix("wayland:") {
            if glib::gobject_ffi::g_type_is_a(
                display.type_().into_glib(),
                gdk_wayland_display_get_type(),
            ) != 0
            {
                if let Ok(handle) = CString::new(handle) {
                    gdk_wayland_window_set_transient_for_exported(
                        native.to_glib_none().0,
                        handle.as_ptr(),
                    );
                }
            }
        } else if let Some(handle) = parent.strip_prefix("x11:") {
            if from_glib(glib::gobject_ffi::g_type_is_a(
                display.type_().into_glib(),
                gdk_x11_display_get_type(),
            )) {
                if let Ok(id) = libc::c_ulong::from_str_radix(handle.trim_start_matches("0x"), 16) {
                    let foreign: Option<gdk::Window> = from_glib_full(
                        gdk_x11_window_foreign_new_for_display(display.to_glib_none().0, id),
                    );
                    if let Some(foreign) = foreign {
                        native.set_transient_for(&foreign);
                    }
                }
            }
        }
    }
}
