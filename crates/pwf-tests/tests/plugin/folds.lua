local views, options, transform_search = {}, nil, nil
local function matches(entries, opts, query)
  local search = transform_search and transform_search({ query }) or query
  local command = { "fzf", "--filter=" .. search }
  for flag, value in pairs(opts.fzf_opts) do
    if value == true then table.insert(command, flag)
    elseif value ~= false then table.insert(command, flag .. "=" .. value) end
  end
  local result = vim.system(command, {
    stdin = table.concat(entries, "\n") .. "\n", text = true,
    env = { FZF_DEFAULT_OPTS = "", FZF_DEFAULT_OPTS_FILE = "" },
  }):wait(5000)
  assert(result.code == 0 or result.code == 1, result.stderr)
  return vim.split(result.stdout, "\n", { trimempty = true })
end
local listing
local records = require("pwf.records")
local list = records.list
records.list = function(query, done)
  return list(query, function(err, loaded)
    listing = loaded
    done(err, loaded)
  end)
end
package.loaded["fzf-lua"] = {
  shell = { stringify_data = function(fn)
    transform_search = fn
    return "test-search-transform"
  end },
  fzf_exec = function(contents, opts)
    local entries = {}
    options = opts
    contents(nil, function(rows)
      if rows then vim.list_extend(entries, rows); return end
      local queries = {}
      for _, query in ipairs({ "nova2", "nova3", "nova4", "nova1", "importer" }) do
        queries[query] = matches(entries, opts, query)
      end
      table.insert(views, { entries = entries, queries = queries, query = opts.query, title = opts.winopts.title })
    end)
  end,
}
require("pwf.picker").open()
assert(vim.wait(20000, function() return #views == 1 end, 10))
local group_row = views[1].queries.nova2[1]
local preview = records.resolve(listing, group_row)
options.winopts.on_close()
options.actions.enter.fn({ group_row }, { last_query = "nova2" })
assert(vim.wait(20000, function() return #views == 2 end, 10))
local member_row = views[2].queries.nova3[1]
options.winopts.on_close()
options.actions.enter.fn({ member_row }, { last_query = "nova3" })
return {
  views = views,
  folds = listing.folds,
  files = listing.files,
  preview = preview and preview.path,
  opened = vim.api.nvim_buf_get_name(0),
}
