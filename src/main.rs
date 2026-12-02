// SPDX-License-Identifier: GPL-3.0-or-later

use adw::prelude::*;
use gtk::prelude::*;

fn main() -> gtk::glib::ExitCode {
    let app = adw::Application::builder()
        .application_id(tikk::APP_ID)
        .build();
    app.connect_activate(|app| {
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Tikk")
            .default_width(360)
            .default_height(720)
            .build();
        window.present();
    });
    app.run()
}
