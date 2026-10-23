const std = @import("std");
const adw = @import("adw");
const gio = @import("gio");
const glib = @import("glib");
const gobject = @import("gobject");
const gtk = @import("gtk");
const Application = @import("class/application.zig").Application;
const Window = @import("class/window.zig").Window;
const protocol = @import("control/protocol.zig");
const retirement = @import("control/retirement.zig");
const tabs = @import("control/tabs.zig");
const window_control = @import("control/window.zig");
const tuple = protocol.tuple;

const allocator = std.heap.c_allocator;
var connection: ?*gio.DBusConnection = null;
var registration: c_uint = 0;
var owner_watch: c_uint = 0;
var closing = false;
const vtable: gio.DBusInterfaceVTable = .{
    .f_method_call = methodCall,
    .f_get_property = null,
    .f_set_property = null,
    .f_padding = undefined,
};

pub fn start(app: *Application) void {
    const flag = std.posix.getenv("GHOSTTY_CONTROL") orelse return;
    if (!std.mem.eql(u8, flag, "1")) return;
    const bus = app.as(gio.Application).getDbusConnection() orelse return;
    const node = gio.DBusNodeInfo.newForXml(@embedFile("control.xml"), null) orelse return;
    defer node.unref();
    const info = node.lookupInterface(protocol.interface) orelse return;
    registration = bus.registerObject(protocol.object_path, info, &vtable, app, userDataFree, null);
    if (registration != 0) {
        connection = bus;
        tabs.init(tabEvent);
        // libadwaita can free a tab-list link while finishing a reorder inside
        // page_detached_cb. Managed updates must finish without animations.
        if (gtk.Settings.getDefault()) |settings| {
            var value = gobject.ext.Value.newFrom(false);
            defer value.unset();
            settings.as(gobject.Object).setProperty("gtk-enable-animations", &value);
        }
        if (std.posix.getenv("GHOSTTY_CONTROL_OWNER")) |owner| {
            owner_watch = gio.busWatchNameOnConnection(bus, owner, .{}, null, ownerVanished, app, null);
        }
    }
}

pub fn enabled() bool {
    return connection != null;
}

fn ownerVanished(_: *gio.DBusConnection, _: [*:0]const u8, data: ?*anyopaque) callconv(.c) void {
    const app: *Application = @ptrCast(@alignCast(data orelse return));
    windowClosing();
    app.core().performAction(app.rt(), .quit) catch {};
}

fn userDataFree(_: ?*anyopaque) callconv(.c) void {}

pub fn stop() void {
    if (owner_watch != 0) gio.busUnwatchName(owner_watch);
    owner_watch = 0;
    if (connection) |bus| _ = bus.unregisterObject(registration);
    connection = null;
    tabs.deinit();
}

pub fn windowClosing() void {
    if (connection == null or closing) return;
    closing = true;
    emit("WindowClosing", null);
}

pub fn newTabRequested() bool {
    if (connection == null) return false;
    emit("NewTabRequested", null);
    return true;
}

pub fn emptyWindow() bool {
    if (connection == null or closing) return false;
    return if (tabs.needsReplacement()) newTabRequested() else false;
}

pub fn attached(window: *Window, page: *adw.TabPage) void {
    if (connection == null or closing) return;
    tabs.attached(window, page);
}

pub fn processEnded(page: *adw.TabPage) void {
    tabs.processEnded(page);
}

pub fn detached(page: *adw.TabPage) void {
    tabs.detached(page, closing);
}

pub fn prepareClose(page: *adw.TabPage) void {
    if (!enabled() or closing) return;
    retirement.prepare(page);
}

fn tabEvent(event: tabs.Event) void {
    switch (event) {
        .changed => emit("TabsChanged", null),
        .closed => |tab| emit("TabClosed", tuple(&.{
            glib.Variant.newUint64(tab.id),
            glib.Variant.newString(tab.key orelse ""),
            glib.Variant.newString(@tagName(tab.reason)),
        })),
    }
}

fn emit(name: [:0]const u8, parameters: ?*glib.Variant) void {
    const bus = connection orelse return;
    _ = bus.emitSignal(null, protocol.object_path, protocol.interface, name, parameters, null);
}

fn methodCall(
    _: *gio.DBusConnection,
    _: ?[*:0]const u8,
    _: [*:0]const u8,
    _: ?[*:0]const u8,
    method: [*:0]const u8,
    parameters: *glib.Variant,
    invocation: *gio.DBusMethodInvocation,
    data: ?*anyopaque,
) callconv(.c) void {
    const app: *Application = @ptrCast(@alignCast(data orelse return));
    dispatch(app, std.mem.span(method), parameters, invocation) catch |err| {
        invocation.returnDbusError("io.github.mimux.Ghostty1.Failed", @errorName(err));
    };
}

fn dispatch(app: *Application, method: []const u8, parameters: *glib.Variant, invocation: *gio.DBusMethodInvocation) !void {
    if (closing) return error.WindowClosing;
    if (std.mem.eql(u8, method, "ListTabs")) {
        const array_type = glib.VariantType.new("a(tss)");
        defer array_type.free();
        var builder: glib.VariantBuilder = undefined;
        builder.init(array_type);
        for (tabs.list()) |record| builder.addValue(tuple(&.{
            glib.Variant.newUint64(record.id),
            glib.Variant.newString(if (record.key) |key| key else ""),
            glib.Variant.newString(record.page.getTitle()),
        }));
        invocation.returnValue(tuple(&.{ glib.Variant.newUint32(protocol.version), builder.end() }));
    } else if (std.mem.eql(u8, method, "UpdateTabs")) {
        var arena: std.heap.ArenaAllocator = .init(allocator);
        defer arena.deinit();
        try tabs.update(app, try protocol.parseUpdate(parameters, arena.allocator()));
        invocation.returnValue(null);
    } else if (std.mem.eql(u8, method, "CreateTab")) {
        var arena: std.heap.ArenaAllocator = .init(allocator);
        defer arena.deinit();
        const id = try tabs.create(app, try protocol.parseTab(parameters, arena.allocator()));
        invocation.returnValue(tuple(&.{glib.Variant.newUint64(id)}));
    } else if (std.mem.eql(u8, method, "CloseTab") or std.mem.eql(u8, method, "FocusTab")) {
        const value = parameters.getChildValue(0);
        defer value.unref();
        const changed = if (std.mem.eql(u8, method, "CloseTab")) tabs.close(value.getUint64()) else tabs.focus(value.getUint64());
        invocation.returnValue(tuple(&.{glib.Variant.newBoolean(@intFromBool(changed))}));
    } else if (std.mem.eql(u8, method, "Present")) {
        const token = parameters.getChildValue(0);
        defer token.unref();
        try window_control.present(app, std.mem.span(token.getString(null)));
        invocation.returnValue(null);
    } else if (std.mem.eql(u8, method, "MoveTab")) {
        const id = parameters.getChildValue(0);
        defer id.unref();
        const position = parameters.getChildValue(1);
        defer position.unref();
        const moved = tabs.move(id.getUint64(), position.getUint32());
        invocation.returnValue(tuple(&.{glib.Variant.newBoolean(@intFromBool(moved))}));
    } else if (std.mem.eql(u8, method, "SetTabTitle")) {
        const id = parameters.getChildValue(0);
        defer id.unref();
        const title = parameters.getChildValue(1);
        defer title.unref();
        const changed = try tabs.setTitle(id.getUint64(), std.mem.span(title.getString(null)));
        invocation.returnValue(tuple(&.{glib.Variant.newBoolean(@intFromBool(changed))}));
    } else if (std.mem.eql(u8, method, "Reload")) {
        try app.core().performAction(app.rt(), .reload_config);
        invocation.returnValue(null);
    } else if (std.mem.eql(u8, method, "Quit")) {
        invocation.returnValue(null);
        windowClosing();
        try app.core().performAction(app.rt(), .quit);
    } else return error.UnknownMethod;
}
