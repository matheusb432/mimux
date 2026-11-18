local M = {}

local function notify_error(err)
  vim.notify("pwf: " .. err, vim.log.levels.ERROR)
end

local function task_id_search(items)
  local query = items[1] or ""
  local project, number = vim.trim(query):match("^([A-Za-z]+)%-?(%d+)$")
  if project and #project >= 2 and #project <= 4 and #number <= 4 then
    -- The exact term also finds a member ID among a folded row's IDs.
    local id = ("%s-%04d"):format(project:upper(), tonumber(number))
    return ("^%s$ | '%s | %s"):format(id, id, query)
  end
  return query
end

--- Task rows and folded rows; note names only appear as content rows.
local function task_row(entry)
  return entry:match("^[A-Z]+%-%d+\t") ~= nil or entry:match("^fold:") ~= nil or entry:match("^group:") ~= nil
end

local function previewer(resolve)
  local base = require("fzf-lua.previewer.builtin").buffer_or_file
  local class = base:extend()
  function class:parse_entry(entry)
    local match = resolve(entry)
    local file = base.parse_entry(self, match and match.path or "")
    if match then file.line, file.col = match.line, match.col end
    return file
  end
  return class
end

local function open(fzf, state, listing)
  local records = require("pwf.records")
  local closed, cancel, write_rows, window, options = false, nil, nil, nil, nil
  local content_mode = state.mode == "contents"
  local function fold()
    return listing and state.fold and listing.folds[state.fold]
  end
  local function title()
    local scope = listing and (listing.project or "all projects")
      or (state.scope == "project" and "current project" or "all projects")
    local progress = not listing and " · loading" or ""
    if listing and listing.hidden > 0 then
      progress = (" · %d hidden · narrow project/status"):format(listing.hidden)
    end
    local folded = not content_mode and fold() and (" · %s"):format(fold().label) or ""
    return (" pwf · %s · %s tasks%s%s · %s%s "):format(scope, state.status,
      content_mode and " + notes" or "", folded, content_mode and "contents" or "IDs", progress)
  end
  local function publish()
    if closed or not listing then return end
    options.winopts.title = title()
    if window then window:update_main_title(options.winopts.title) end
    if write_rows then
      local write = write_rows
      write_rows = nil
      local rows = content_mode and listing.contents
        or (fold() and fold().rows or vim.tbl_filter(task_row, listing.names))
      write(rows)
      write(nil)
    end
  end
  local function resolve(entry)
    if listing then return records.resolve(listing, entry) end
  end
  local function reopen(changes, opts, retain_listing)
    open(fzf, vim.tbl_extend("force", state, changes, { query = opts.last_query }), retain_listing and listing or nil)
  end
  local actions = {
    ["ctrl-g"] = {
      fn = function(_, opts)
        reopen({ mode = state.mode == "names" and "contents" or "names" }, opts, true)
      end,
      header = state.mode == "names" and "search contents" or "search task IDs",
    },
    ["alt-g"] = {
      fn = function(_, opts)
        reopen({ scope = state.scope == "project" and "global" or "project", fold = false }, opts)
      end,
      header = state.scope == "project" and "all projects" or "current project",
    },
    ["alt-s"] = {
      fn = function(_, opts)
        vim.ui.select({ "active", "backlog", "done", "cancelled", "all" }, {
          prompt = "Task status:",
        }, function(status) reopen({ status = status or state.status, fold = false }, opts) end)
      end,
      header = "task status",
    },
  }
  for key, command in pairs({ enter = "edit", ["ctrl-s"] = "split", ["ctrl-v"] = "vsplit", ["ctrl-t"] = "tabedit" }) do
    actions[key] = {
      fn = function(selected, opts)
        local folded = listing and selected[1] and records.fold(listing, selected[1])
        if folded then
          -- A folded row lists its members, which may fold again.
          return reopen({ fold = folded, mode = "names" }, opts, true)
        end
        local file = selected[1] and resolve(selected[1])
        if not file then return end
        local open_err = records.open(file, command)
        if open_err then notify_error(open_err) end
      end,
      header = false,
    }
  end
  options = {
    prompt = content_mode and "Content> " or "Task ID> ",
    query = state.query,
    no_resume = true,
    no_hide = true,
    -- Keep action queries without retaining the listing in fzf-lua's resume options.
    __resume_set = function(what, value, opts)
      if what == "query" then opts.last_query = value end
    end,
    winopts = {
      title = title(),
      on_create = function()
        window = require("fzf-lua.win").__SELF()
        publish()
      end,
      -- Actions run after the window closes; release this view after they finish.
      on_close = function()
        closed, write_rows, window = true, nil, nil
        if cancel then cancel(); cancel = nil end
        vim.schedule(function() listing = nil end)
      end,
    },
    fzf_opts = {
      ["--no-multi"] = true,
      ["--ansi"] = true,
      -- Tabs separate fields and render as single spaces.
      ["--delimiter"] = "\t",
      ["--tabstop"] = "1",
      ["--with-nth"] = "3..",
      -- fzf applies --nth after --with-nth: the leading ID, then a folded row's member IDs.
      ["--nth"] = not content_mode and "1,3" or false,
      ["--ignore-case"] = not content_mode,
      ["--extended"] = true,
      ["--tiebreak"] = "index",
    },
    keymap = not content_mode and {
      fzf = { [state.query and state.query ~= "" and "start,change" or "change"] =
        "transform-search:" .. fzf.shell.stringify_data(task_id_search, {}, "{q}") },
    } or nil,
    -- fzf-lua deep-copies previewers; construct the class for this picker instance.
    previewer = { _ctor = function() return previewer(resolve) end },
    actions = actions,
  }
  if not listing then
    cancel = records.list({
      context_paths = state.scope == "project" and state.context_paths or nil,
      status = state.status,
      limit = state.limit,
    }, function(err, loaded_listing)
      cancel = nil
      if closed then return end
      if err then
        if write_rows then write_rows(nil); write_rows = nil end
        if window then window:close() end
        return notify_error(err)
      end
      listing = loaded_listing
      publish()
    end)
  end
  fzf.fzf_exec(function(_, write_lines)
    if closed then return write_lines(nil) end
    write_rows = write_lines
    publish()
  end, options)
end

function M.open()
  local loaded, fzf = pcall(require, "fzf-lua")
  if not loaded then return notify_error("the picker requires fzf-lua") end
  local records = require("pwf.records")
  local config = require("pwf").config
  open(fzf, {
    mode = "names",
    scope = config.task_scope,
    status = config.task_status,
    limit = config.task_limit,
    context_paths = records.context_paths(),
  })
end

return M
