// Another application's window for the headless shell checks, which focus moves to.

import Gtk from "gi://Gtk?version=4.0";

const application = new Gtk.Application({
  application_id: "io.github.mimux.Check.Other",
});
application.connect("activate", () => {
  new Gtk.ApplicationWindow({
    application,
    title: "Other window",
    default_width: 500,
    default_height: 400,
  }).present();
});
application.run([]);
