const build_options = @import("build_options");
const gdk = @import("gdk");
const gdk_wayland = @import("gdk_wayland");
const gdk_x11 = @import("gdk_x11");
const gobject = @import("gobject");
const gtk = @import("gtk");
const Application = @import("../class/application.zig").Application;
const Window = @import("../class/window.zig").Window;
const request = @import("request.zig");

/// Raises the window on its selected tab. A launcher's token lets the
/// compositor move focus to it instead of only marking it urgent.
pub fn present(app: *Application, token: [:0]const u8) !void {
    try request.validateActivationToken(token);
    const window = activeWindow(app) orelse return error.NoWindow;
    if (token.len > 0) useActivationToken(token);
    window.as(gtk.Window).present();
}

fn useActivationToken(token: [:0]const u8) void {
    const display = gdk.Display.getDefault() orelse return;
    if (comptime build_options.wayland) {
        if (gobject.ext.cast(gdk_wayland.WaylandDisplay, display)) |wayland| {
            return wayland.setStartupNotificationId(token);
        }
    }
    if (comptime build_options.x11) {
        if (gobject.ext.cast(gdk_x11.X11Display, display)) |x11| x11.setStartupNotificationId(token);
    }
}

pub fn activeWindow(app: *Application) ?*Window {
    const window = app.as(gtk.Application).getActiveWindow() orelse return null;
    return gobject.ext.cast(Window, window);
}
