const std = @import("std");
const glib = @import("glib");
const request = @import("request.zig");

pub const interface = "io.github.mimux.Ghostty1";
pub const object_path = "/io/github/mimux/Ghostty";
pub const version = 7;

pub fn tuple(children: []const *glib.Variant) *glib.Variant {
    return glib.Variant.newTuple(children.ptr, children.len);
}

pub fn parseTab(parameters: *glib.Variant, alloc: std.mem.Allocator) !request.Tab {
    const key_value = parameters.getChildValue(0);
    defer key_value.unref();
    const key = std.mem.span(key_value.getString(null));
    try request.validateKey(key);
    const args_value = parameters.getChildValue(1);
    defer args_value.unref();
    const count = args_value.nChildren();
    if (count == 0 or count > request.arguments_count_max) return error.InvalidArguments;
    const arguments = try alloc.alloc([:0]const u8, count);
    var bytes: usize = 0;
    for (arguments, 0..) |*argument, index| {
        const value = args_value.getChildValue(index);
        defer value.unref();
        const value_text = std.mem.span(value.getString(null));
        if (value_text.len > request.arguments_bytes_max - bytes) return error.ArgumentsTooLarge;
        bytes += value_text.len;
        argument.* = try alloc.dupeZ(u8, value_text);
    }
    const title_value = parameters.getChildValue(2);
    defer title_value.unref();
    const title = std.mem.span(title_value.getString(null));
    try request.validateTitle(title);
    const select_value = parameters.getChildValue(3);
    defer select_value.unref();
    const tab: request.Tab = .{
        .key = try alloc.dupeZ(u8, key),
        .arguments = arguments,
        .title = try alloc.dupeZ(u8, title),
        .select = select_value.getBoolean() != 0,
    };
    try tab.validate();
    return tab;
}

pub fn parseUpdate(parameters: *glib.Variant, alloc: std.mem.Allocator) !request.Update {
    const close_value = parameters.getChildValue(0);
    defer close_value.unref();
    const create_value = parameters.getChildValue(1);
    defer create_value.unref();
    const order_value = parameters.getChildValue(2);
    defer order_value.unref();
    if (close_value.nChildren() > request.tabs_max or create_value.nChildren() > request.tabs_max or order_value.nChildren() > request.tabs_max) return error.TabCapacity;
    const close = try alloc.alloc(u64, close_value.nChildren());
    for (close, 0..) |*id, index| {
        const value = close_value.getChildValue(index);
        defer value.unref();
        id.* = value.getUint64();
    }
    const create = try alloc.alloc(request.Tab, create_value.nChildren());
    for (create, 0..) |*tab, index| {
        const value = create_value.getChildValue(index);
        defer value.unref();
        tab.* = try parseTab(value, alloc);
    }
    const order = try alloc.alloc([:0]const u8, order_value.nChildren());
    for (order, 0..) |*key, index| {
        const value = order_value.getChildValue(index);
        defer value.unref();
        const value_text = std.mem.span(value.getString(null));
        try request.validateKey(value_text);
        key.* = try alloc.dupeZ(u8, value_text);
    }
    const update: request.Update = .{ .close = close, .create = create, .order = order };
    try update.validate();
    return update;
}
