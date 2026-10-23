const std = @import("std");

pub const tabs_max = 64;
pub const surfaces_max = tabs_max * 2;
pub const arguments_count_max = 128;
pub const arguments_bytes_max = 65536;

pub const Tab = struct {
    key: [:0]const u8,
    arguments: []const [:0]const u8,
    title: [:0]const u8,
    select: bool,

    pub fn validate(self: Tab) !void {
        try validateKey(self.key);
        if (self.arguments.len == 0 or self.arguments.len > arguments_count_max) return error.InvalidArguments;
        if (self.arguments[0].len == 0) return error.InvalidArguments;
        var bytes: usize = 0;
        for (self.arguments) |argument| {
            if (argument.len > arguments_bytes_max - bytes) return error.ArgumentsTooLarge;
            bytes += argument.len;
        }
        try validateTitle(self.title);
    }
};

pub const Identity = struct {
    id: u64,
    key: ?[:0]const u8,
};

pub const Update = struct {
    close: []const u64,
    create: []const Tab,
    order: []const [:0]const u8,

    pub fn validate(self: Update) !void {
        if (self.close.len > tabs_max or self.create.len > tabs_max or self.order.len > tabs_max) return error.TabCapacity;
        for (self.create, 0..) |tab, index| {
            try tab.validate();
            for (self.create[0..index]) |previous| {
                if (std.mem.eql(u8, tab.key, previous.key)) return error.DuplicateKey;
            }
        }
        for (self.order, 0..) |key, index| {
            try validateKey(key);
            for (self.order[0..index]) |previous| {
                if (std.mem.eql(u8, key, previous)) return error.DuplicateKey;
            }
        }
    }

    pub fn checkCapacity(self: Update, inventory: []const Identity, retiring: usize) !void {
        var retained: usize = 0;
        var departing: usize = 0;
        for (inventory) |tab| {
            if (std.mem.indexOfScalar(u64, self.close, tab.id) == null) {
                retained += 1;
            } else {
                departing += 1;
            }
        }
        for (self.create) |creation| {
            const exists = for (inventory) |tab| {
                if (tab.key) |key| {
                    if (std.mem.eql(u8, creation.key, key) and std.mem.indexOfScalar(u64, self.close, tab.id) == null) break true;
                }
            } else false;
            if (!exists) retained += 1;
        }
        if (retained > tabs_max or retained + retiring + departing > surfaces_max) return error.TabCapacity;
    }
};

pub fn validateKey(key: []const u8) !void {
    if (key.len == 0 or key.len > 512) return error.InvalidKey;
}

pub fn validateTitle(title: []const u8) !void {
    if (title.len > 1024) return error.TitleTooLarge;
}

pub fn validateActivationToken(token: []const u8) !void {
    if (token.len > 4096) return error.TokenTooLarge;
}

test "tab arguments keep their vector boundaries and bound retained bytes" {
    var tab: Tab = .{ .key = "session", .arguments = &.{ "/bin/cat", "", "a b" }, .title = "", .select = false };
    try tab.validate();
    tab.arguments = &.{};
    try std.testing.expectError(error.InvalidArguments, tab.validate());
    tab.arguments = &.{""};
    try std.testing.expectError(error.InvalidArguments, tab.validate());
    const oversized = [_:0]u8{'a'} ** (arguments_bytes_max + 1);
    tab.arguments = &.{&oversized};
    try std.testing.expectError(error.ArgumentsTooLarge, tab.validate());
    const maximum = [_:0]u8{'a'} ** arguments_bytes_max;
    tab.arguments = &.{&maximum};
    try tab.validate();
    tab.arguments = &.{ &maximum, "a" };
    try std.testing.expectError(error.ArgumentsTooLarge, tab.validate());
}

test "updates reject duplicate identities before applying native effects" {
    const tab: Tab = .{ .key = "session", .arguments = &.{"/bin/cat"}, .title = "Session", .select = false };
    var update: Update = .{ .close = &.{}, .create = &.{ tab, tab }, .order = &.{} };
    try std.testing.expectError(error.DuplicateKey, update.validate());
    update.create = &.{tab};
    update.order = &.{ "session", "session" };
    try std.testing.expectError(error.DuplicateKey, update.validate());
    update.order = &.{ "session", "" };
    try std.testing.expectError(error.InvalidKey, update.validate());
}

test "replayed creation retains its identity while replacements reserve retiring surfaces" {
    const tab: Tab = .{ .key = "session", .arguments = &.{"/bin/cat"}, .title = "Session", .select = false };
    const inventory: []const Identity = &.{.{ .id = 7, .key = "session" }};
    var update: Update = .{ .close = &.{}, .create = &.{tab}, .order = &.{"session"} };
    try update.validate();
    try update.checkCapacity(inventory, surfaces_max - 1);
    update.close = &.{7};
    try std.testing.expectError(error.TabCapacity, update.checkCapacity(inventory, surfaces_max - 1));
    try update.checkCapacity(inventory, surfaces_max - 2);
}

test "a full inventory can be replaced without exceeding the combined surface bound" {
    var inventory: [tabs_max]Identity = undefined;
    var close: [tabs_max]u64 = undefined;
    for (&inventory, &close, 0..) |*tab, *id, index| {
        tab.* = .{ .id = index + 1, .key = null };
        id.* = tab.id;
    }
    const creation: Tab = .{ .key = "replacement", .arguments = &.{"/bin/cat"}, .title = "", .select = false };
    var update: Update = .{ .close = &.{}, .create = &.{creation}, .order = &.{} };
    try std.testing.expectError(error.TabCapacity, update.checkCapacity(&inventory, 0));
    update.close = &close;
    try update.checkCapacity(&inventory, tabs_max - 1);
    try std.testing.expectError(error.TabCapacity, update.checkCapacity(&inventory, tabs_max));
}
