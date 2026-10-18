const std = @import("std");
const build_options = @import("build_options");
const adw = @import("adw");
const gdk = @import("gdk");
const gdk_wayland = @import("gdk_wayland");
const gdk_x11 = @import("gdk_x11");
const gio = @import("gio");
const glib = @import("glib");
const gobject = @import("gobject");
const gtk = @import("gtk");
const CoreSurface = @import("../../Surface.zig");
const Application = @import("class/application.zig").Application;
const Tab = @import("class/tab.zig").Tab;
const Window = @import("class/window.zig").Window;

const interface = "io.github.mimux.Ghostty1";
const object_path = "/io/github/mimux/Ghostty";
const protocol_version = 7;
const allocator = std.heap.c_allocator;
const log = std.log.scoped(.mimux_control);
const tabs_max = 64;
const surfaces_max = tabs_max * 2;
const activation_token_bytes_max = 4096;
const Record = struct {
    id: u64,
    page: *adw.TabPage,
    window: *Window,
    key: ?[:0]u8 = null,
    reason: [:0]const u8 = "user",
};
const RetiringTab = struct {
    tab: *Tab,
    core: *CoreSurface,
    renderer_stopping: bool = false,

    fn poll(self: *RetiringTab) bool {
        const core = self.core;
        if (!core.io_thread.exited.load(.acquire)) return false;
        if (core.search) |*search| if (!search.state.exited.load(.acquire)) return false;
        // Search and terminal shutdown can still write to the renderer's
        // bounded mailbox. Keep its consumer running until both producers exit.
        if (!self.renderer_stopping) {
            if (core.renderer_thread.exited.load(.acquire)) return true;
            // Let the renderer consume owned messages before stopping it.
            // Never wait for its mailbox lock on the GTK thread.
            const mailbox = core.renderer_thread.mailbox;
            if (!mailbox.mutex.tryLock()) return false;
            const empty = mailbox.len == 0;
            mailbox.mutex.unlock();
            if (!empty) {
                core.renderer_thread.wakeup.notify() catch |err|
                    log.warn("draining renderer shutdown messages failed: {}", .{err});
                return false;
            }
            core.renderer_thread.stop.notify() catch |err| {
                log.warn("preparing renderer shutdown failed: {}", .{err});
                return false;
            };
            self.renderer_stopping = true;
        }
        return core.renderer_thread.exited.load(.acquire);
    }
};
var records: std.ArrayList(Record) = .empty;
var retiring: std.ArrayList(RetiringTab) = .empty;
var retirement_timer: c_uint = 0;
var connection: ?*gio.DBusConnection = null;
var registration: c_uint = 0;
var owner_watch: c_uint = 0;
var next_id: u64 = 1;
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
    const info = node.lookupInterface(interface) orelse return;
    registration = bus.registerObject(object_path, info, &vtable, app, userDataFree, null);
    if (registration != 0) {
        connection = bus;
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
    if (retirement_timer != 0) _ = glib.Source.remove(retirement_timer);
    retirement_timer = 0;
    for (retiring.items) |entry| entry.tab.unref();
    retiring.deinit(allocator);
    retiring = .empty;
    for (records.items) |record| if (record.key) |key| allocator.free(key);
    records.deinit(allocator);
    records = .empty;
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
    // GTK notifies zero pages before page-detached. Keep the window for the
    // companion's replacement picker unless a picker exited by itself.
    for (records.items) |record| {
        const picker = if (record.key) |key| std.mem.eql(u8, key, "settings") else true;
        if (!picker or std.mem.eql(u8, record.reason, "user")) return newTabRequested();
    }
    return false;
}

pub fn attached(window: *Window, page: *adw.TabPage) void {
    if (connection == null or closing or records.items.len >= tabs_max) return;
    records.append(allocator, .{ .id = next_id, .page = page, .window = window }) catch return;
    next_id += 1;
    emit("TabsChanged", null);
}

pub fn processEnded(page: *adw.TabPage) void {
    for (records.items) |*record| {
        if (record.page == page) record.reason = "process";
    }
}

pub fn detached(page: *adw.TabPage) void {
    for (records.items, 0..) |record, index| {
        if (record.page != page) continue;
        if (!closing) emit("TabClosed", tuple(&.{
            glib.Variant.newUint64(record.id),
            glib.Variant.newString(if (record.key) |key| key else ""),
            glib.Variant.newString(record.reason),
        }));
        if (record.key) |key| allocator.free(key);
        _ = records.orderedRemove(index);
        emit("TabsChanged", null);
        return;
    }
}

fn emit(name: [:0]const u8, parameters: ?*glib.Variant) void {
    const bus = connection orelse return;
    _ = bus.emitSignal(null, object_path, interface, name, parameters, null);
}

fn tuple(children: []const *glib.Variant) *glib.Variant {
    return glib.Variant.newTuple(children.ptr, children.len);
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
        std.mem.sort(Record, records.items, {}, struct {
            fn lessThan(_: void, left: Record, right: Record) bool {
                return left.window.controlTabs().getPagePosition(left.page) < right.window.controlTabs().getPagePosition(right.page);
            }
        }.lessThan);
        for (records.items) |record| builder.addValue(tuple(&.{
            glib.Variant.newUint64(record.id),
            glib.Variant.newString(if (record.key) |key| key else ""),
            glib.Variant.newString(record.page.getTitle()),
        }));
        invocation.returnValue(tuple(&.{ glib.Variant.newUint32(protocol_version), builder.end() }));
    } else if (std.mem.eql(u8, method, "UpdateTabs")) {
        try updateTabs(app, parameters);
        invocation.returnValue(null);
    } else if (std.mem.eql(u8, method, "CreateTab")) {
        const id = try createTab(app, parameters);
        invocation.returnValue(tuple(&.{glib.Variant.newUint64(id)}));
    } else if (std.mem.eql(u8, method, "CloseTab") or std.mem.eql(u8, method, "FocusTab")) {
        const value = parameters.getChildValue(0);
        defer value.unref();
        const changed = changeTab(value.getUint64(), std.mem.eql(u8, method, "CloseTab"));
        invocation.returnValue(tuple(&.{glib.Variant.newBoolean(@intFromBool(changed))}));
    } else if (std.mem.eql(u8, method, "Present")) {
        const token = parameters.getChildValue(0);
        defer token.unref();
        try present(app, std.mem.span(token.getString(null)));
        invocation.returnValue(null);
    } else if (std.mem.eql(u8, method, "MoveTab")) {
        const id = parameters.getChildValue(0);
        defer id.unref();
        const position = parameters.getChildValue(1);
        defer position.unref();
        var moved = false;
        for (records.items) |record| {
            if (record.id != id.getUint64()) continue;
            const tabs = record.window.controlTabs();
            if (position.getUint32() < @as(u32, @intCast(tabs.getNPages()))) {
                moved = tabs.reorderPage(record.page, @intCast(position.getUint32())) != 0;
            }
            break;
        }
        invocation.returnValue(tuple(&.{glib.Variant.newBoolean(@intFromBool(moved))}));
    } else if (std.mem.eql(u8, method, "SetTabTitle")) {
        const id = parameters.getChildValue(0);
        defer id.unref();
        const title = parameters.getChildValue(1);
        defer title.unref();
        const changed = try setTabTitle(id.getUint64(), std.mem.span(title.getString(null)));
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

const TabRequest = struct {
    key: [:0]const u8,
    arguments: []const [:0]const u8,
    title: [:0]const u8,
    select: bool,
};

fn parseTab(parameters: *glib.Variant, alloc: std.mem.Allocator) !TabRequest {
    const key_value = parameters.getChildValue(0);
    defer key_value.unref();
    const key = std.mem.span(key_value.getString(null));
    if (key.len == 0 or key.len > 512) return error.InvalidKey;
    const args_value = parameters.getChildValue(1);
    defer args_value.unref();
    const count = args_value.nChildren();
    if (count == 0 or count > 128) return error.InvalidArguments;
    const arguments = try alloc.alloc([:0]const u8, count);
    var bytes: usize = 0;
    for (arguments, 0..) |*argument, index| {
        const value = args_value.getChildValue(index);
        defer value.unref();
        const value_text = std.mem.span(value.getString(null));
        bytes += value_text.len;
        if (bytes > 65536) return error.ArgumentsTooLarge;
        argument.* = try alloc.dupeZ(u8, value_text);
    }
    if (arguments[0].len == 0) return error.InvalidArguments;
    const title_value = parameters.getChildValue(2);
    defer title_value.unref();
    const title = std.mem.span(title_value.getString(null));
    if (title.len > 1024) return error.TitleTooLarge;
    const select_value = parameters.getChildValue(3);
    defer select_value.unref();
    return .{
        .key = try alloc.dupeZ(u8, key),
        .arguments = arguments,
        .title = try alloc.dupeZ(u8, title),
        .select = select_value.getBoolean() != 0,
    };
}

fn createTab(app: *Application, parameters: *glib.Variant) !u64 {
    var arena: std.heap.ArenaAllocator = .init(allocator);
    defer arena.deinit();
    return createRequestedTab(app, try parseTab(parameters, arena.allocator()));
}

fn createRequestedTab(app: *Application, request: TabRequest) !u64 {
    for (records.items) |record| {
        if (record.key) |existing| {
            if (std.mem.eql(u8, request.key, existing)) return record.id;
        }
    }
    if (records.items.len >= tabs_max or records.items.len + retiring.items.len >= surfaces_max) return error.TabCapacity;
    const window = activeWindow(app) orelse return error.NoWindow;
    const saved_key = try allocator.dupeZ(u8, request.key);
    errdefer allocator.free(saved_key);
    const page = window.controlNewTab(request.arguments, request.title, request.select);
    for (records.items) |*record| {
        if (record.page != page) continue;
        record.key = saved_key;
        emit("TabsChanged", null);
        return record.id;
    }
    return error.TabCreationFailed;
}

fn updateTabs(app: *Application, parameters: *glib.Variant) !void {
    const close_value = parameters.getChildValue(0);
    defer close_value.unref();
    const create_value = parameters.getChildValue(1);
    defer create_value.unref();
    const order_value = parameters.getChildValue(2);
    defer order_value.unref();
    if (close_value.nChildren() > tabs_max or create_value.nChildren() > tabs_max or order_value.nChildren() > tabs_max) return error.TabCapacity;
    var arena: std.heap.ArenaAllocator = .init(allocator);
    defer arena.deinit();
    const alloc = arena.allocator();
    const close = try alloc.alloc(u64, close_value.nChildren());
    for (close, 0..) |*id, index| {
        const value = close_value.getChildValue(index);
        defer value.unref();
        id.* = value.getUint64();
    }
    const create = try alloc.alloc(TabRequest, create_value.nChildren());
    for (create, 0..) |*request, index| {
        const value = create_value.getChildValue(index);
        defer value.unref();
        request.* = try parseTab(value, alloc);
        for (create[0..index]) |previous| {
            if (std.mem.eql(u8, request.key, previous.key)) return error.DuplicateKey;
        }
    }
    const order = try alloc.alloc([:0]const u8, order_value.nChildren());
    for (order, 0..) |*key, index| {
        const value = order_value.getChildValue(index);
        defer value.unref();
        const value_text = std.mem.span(value.getString(null));
        if (value_text.len == 0 or value_text.len > 512) return error.InvalidKey;
        key.* = try alloc.dupeZ(u8, value_text);
        for (order[0..index]) |previous| {
            if (std.mem.eql(u8, key.*, previous)) return error.DuplicateKey;
        }
    }
    var retained: usize = 0;
    var departing: usize = 0;
    for (records.items) |record| {
        if (std.mem.indexOfScalar(u64, close, record.id) == null) {
            retained += 1;
        } else {
            departing += 1;
        }
    }
    for (create) |request| {
        const exists = for (records.items) |record| {
            if (record.key) |key| {
                if (std.mem.eql(u8, request.key, key) and std.mem.indexOfScalar(u64, close, record.id) == null) break true;
            }
        } else false;
        if (!exists) retained += 1;
    }
    if (retained > tabs_max or retained + retiring.items.len + departing > surfaces_max) return error.TabCapacity;
    _ = activeWindow(app) orelse return error.NoWindow;
    for (records.items) |record| {
        if (std.mem.indexOfScalar(u64, close, record.id) != null) prepareClose(record.page);
    }
    for (close) |id| _ = changeTab(id, true);
    for (create) |request| _ = try createRequestedTab(app, request);
    var position: c_int = 0;
    for (order) |key| {
        for (records.items) |record| {
            if (record.key) |existing| {
                if (!std.mem.eql(u8, key, existing)) continue;
                const tabs = record.window.controlTabs();
                if (tabs.getPagePosition(record.page) != position) _ = tabs.reorderPage(record.page, position);
                position += 1;
                break;
            }
        }
    }
}

pub fn prepareClose(page: *adw.TabPage) void {
    if (!enabled() or closing) return;
    const tab = gobject.ext.cast(Tab, page.getChild()) orelse return;
    if (tab.getNeedsConfirmQuit()) return;
    const surface = tab.getActiveSurface() orelse return;
    const core = surface.core() orelse return;
    for (retiring.items) |entry| if (entry.tab == tab) return;
    if (retiring.items.len >= surfaces_max) return;
    retiring.append(allocator, .{ .tab = tab.ref(), .core = core }) catch {
        tab.unref();
        return;
    };
    // Keep the tab tree and its signal owners alive with the surface until its
    // workers finish. Stopped mailboxes must no longer receive application
    // events or configuration reloads.
    surface.controlClose();
    Application.default().core().deleteSurface(surface.rt());
    if (core.search) |*search| search.state.stop.notify() catch |err|
        log.warn("preparing search shutdown failed: {}", .{err});
    core.io_thread.stop.notify() catch |err|
        log.warn("preparing terminal shutdown failed: {}", .{err});
    if (retirement_timer == 0) retirement_timer = glib.timeoutAdd(10, retireTab, null);
}

fn retireTab(_: ?*anyopaque) callconv(.c) c_int {
    for (retiring.items, 0..) |*entry, index| {
        if (!entry.poll()) continue;
        const finished = retiring.orderedRemove(index);
        // Release one tab per tick to spread terminal and font cleanup
        // across frames. GObject and OpenGL destruction stay on the GTK thread.
        finished.tab.unref();
        break;
    }
    if (retiring.items.len != 0) return 1;
    retirement_timer = 0;
    return 0;
}

/// Raises the window on its selected tab. A launcher's token lets the
/// compositor move focus to it instead of only marking it urgent.
fn present(app: *Application, token: [:0]const u8) !void {
    if (token.len > activation_token_bytes_max) return error.TokenTooLarge;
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

fn activeWindow(app: *Application) ?*Window {
    const window = app.as(gtk.Application).getActiveWindow() orelse return null;
    return gobject.ext.cast(Window, window);
}

/// Overrides the tab's title, so the program's own title changes cannot replace it.
fn setTabTitle(id: u64, title: [:0]const u8) !bool {
    if (title.len > 1024) return error.TitleTooLarge;
    for (records.items) |record| {
        if (record.id != id) continue;
        const tab = gobject.ext.cast(Tab, record.page.getChild()) orelse return false;
        tab.setTitleOverride(title);
        return true;
    }
    return false;
}

fn changeTab(id: u64, close: bool) bool {
    for (records.items) |*record| {
        if (record.id != id) continue;
        const window = record.window;
        const page = record.page;
        if (close) {
            record.reason = "controller";
            window.controlTabs().closePage(page);
        } else {
            window.controlTabs().setSelectedPage(page);
            if (window.getActiveSurface()) |surface| surface.grabFocus();
            window.as(gtk.Window).present();
        }
        return true;
    }
    return false;
}
