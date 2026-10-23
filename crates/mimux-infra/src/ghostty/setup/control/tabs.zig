const std = @import("std");
const adw = @import("adw");
const gobject = @import("gobject");
const gtk = @import("gtk");
const Application = @import("../class/application.zig").Application;
const Tab = @import("../class/tab.zig").Tab;
const Window = @import("../class/window.zig").Window;
const request = @import("request.zig");
const retirement = @import("retirement.zig");
const window_control = @import("window.zig");

const allocator = std.heap.c_allocator;
const tabs_max = request.tabs_max;
pub const CloseReason = enum { user, controller, process };
pub const Event = union(enum) {
    changed,
    closed: struct { id: u64, key: ?[:0]const u8, reason: CloseReason },
};
pub const Record = struct {
    id: u64,
    page: *adw.TabPage,
    window: *Window,
    key: ?[:0]u8 = null,
    reason: CloseReason = .user,
};

var records: std.ArrayList(Record) = .empty;
var next_id: u64 = 1;
var events: *const fn (Event) void = undefined;

pub fn init(on_event: *const fn (Event) void) void {
    events = on_event;
}

pub fn deinit() void {
    retirement.deinit();
    for (records.items) |record| if (record.key) |key| allocator.free(key);
    records.deinit(allocator);
    records = .empty;
}

pub fn list() []const Record {
    std.mem.sort(Record, records.items, {}, struct {
        fn lessThan(_: void, left: Record, right: Record) bool {
            return left.window.controlTabs().getPagePosition(left.page) < right.window.controlTabs().getPagePosition(right.page);
        }
    }.lessThan);
    return records.items;
}

pub fn needsReplacement() bool {
    // GTK notifies zero pages before page-detached. Preserve the closing
    // tab's reason until that callback decides whether to keep the window.
    for (records.items) |record| {
        const picker = if (record.key) |key| std.mem.eql(u8, key, "settings") else true;
        if (!picker or record.reason == .user) return true;
    }
    return false;
}

pub fn attached(window: *Window, page: *adw.TabPage) void {
    if (records.items.len >= tabs_max) return;
    records.append(allocator, .{ .id = next_id, .page = page, .window = window }) catch return;
    next_id += 1;
    events(.changed);
}

pub fn processEnded(page: *adw.TabPage) void {
    for (records.items) |*record| {
        if (record.page == page) record.reason = .process;
    }
}

pub fn detached(page: *adw.TabPage, closing: bool) void {
    for (records.items, 0..) |record, index| {
        if (record.page != page) continue;
        if (!closing) events(.{ .closed = .{ .id = record.id, .key = record.key, .reason = record.reason } });
        if (record.key) |key| allocator.free(key);
        _ = records.orderedRemove(index);
        events(.changed);
        return;
    }
}

pub fn create(app: *Application, requested: request.Tab) !u64 {
    for (records.items) |record| {
        if (record.key) |existing| {
            if (std.mem.eql(u8, requested.key, existing)) return record.id;
        }
    }
    if (records.items.len >= tabs_max or records.items.len + retirement.count() >= request.surfaces_max) return error.TabCapacity;
    const window = window_control.activeWindow(app) orelse return error.NoWindow;
    const saved_key = try allocator.dupeZ(u8, requested.key);
    errdefer allocator.free(saved_key);
    const page = window.controlNewTab(requested.arguments, requested.title, requested.select);
    for (records.items) |*record| {
        if (record.page != page) continue;
        record.key = saved_key;
        events(.changed);
        return record.id;
    }
    return error.TabCreationFailed;
}

pub fn update(app: *Application, requested: request.Update) !void {
    var inventory: [tabs_max]request.Identity = undefined;
    for (records.items, 0..) |record, index| inventory[index] = .{ .id = record.id, .key = record.key };
    try requested.checkCapacity(inventory[0..records.items.len], retirement.count());
    _ = window_control.activeWindow(app) orelse return error.NoWindow;
    for (records.items) |record| {
        if (std.mem.indexOfScalar(u64, requested.close, record.id) != null) retirement.prepare(record.page);
    }
    for (requested.close) |id| _ = close(id);
    for (requested.create) |creation| _ = try create(app, creation);
    var position: c_int = 0;
    for (requested.order) |key| {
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

/// Overrides the tab's title, so the program's own title changes cannot replace it.
pub fn setTitle(id: u64, title: [:0]const u8) !bool {
    try request.validateTitle(title);
    for (records.items) |record| {
        if (record.id != id) continue;
        const tab = gobject.ext.cast(Tab, record.page.getChild()) orelse return false;
        tab.setTitleOverride(title);
        return true;
    }
    return false;
}

pub fn close(id: u64) bool {
    for (records.items) |*record| {
        if (record.id != id) continue;
        const window = record.window;
        const page = record.page;
        record.reason = .controller;
        window.controlTabs().closePage(page);
        return true;
    }
    return false;
}

pub fn focus(id: u64) bool {
    for (records.items) |record| {
        if (record.id != id) continue;
        record.window.controlTabs().setSelectedPage(record.page);
        if (record.window.getActiveSurface()) |surface| surface.grabFocus();
        record.window.as(gtk.Window).present();
        return true;
    }
    return false;
}

pub fn move(id: u64, position: u32) bool {
    for (records.items) |record| {
        if (record.id != id) continue;
        const native_tabs = record.window.controlTabs();
        if (position >= @as(u32, @intCast(native_tabs.getNPages()))) return false;
        return native_tabs.reorderPage(record.page, @intCast(position)) != 0;
    }
    return false;
}
