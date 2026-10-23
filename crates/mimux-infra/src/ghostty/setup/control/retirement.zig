const std = @import("std");
const adw = @import("adw");
const glib = @import("glib");
const gobject = @import("gobject");
const CoreSurface = @import("../../../Surface.zig");
const Application = @import("../class/application.zig").Application;
const Tab = @import("../class/tab.zig").Tab;
const surfaces_max = @import("request.zig").surfaces_max;

const allocator = std.heap.c_allocator;
const log = std.log.scoped(.mimux_control);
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

var retiring: std.ArrayList(RetiringTab) = .empty;
var retirement_timer: c_uint = 0;

pub fn count() usize {
    return retiring.items.len;
}

pub fn deinit() void {
    if (retirement_timer != 0) _ = glib.Source.remove(retirement_timer);
    retirement_timer = 0;
    for (retiring.items) |entry| entry.tab.unref();
    retiring.deinit(allocator);
    retiring = .empty;
}

pub fn prepare(page: *adw.TabPage) void {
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
