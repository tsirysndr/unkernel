-- SPDX-License-Identifier: GPL-2.0-or-later
-- Copyright (C) 2026 Tsiry Sandratraina
local bundle = "/usr/local/share/unkernel/lazyvim"
vim.opt.rtp:prepend(bundle .. "/lazy.nvim")
vim.g.mapleader = " "
vim.g.maplocalleader = "\\"
require("lazy").setup({
  { "LazyVim/LazyVim", import = "lazyvim.plugins", opts = { news = { lazyvim = false } } },
  { "saghen/blink.cmp", opts = { fuzzy = { implementation = "lua" } } },
  { "nvim-treesitter/nvim-treesitter", opts = function(_, opts) opts.ensure_installed = {} end },
  { "mason-org/mason.nvim", enabled = false },
  { "mason-org/mason-lspconfig.nvim", enabled = false },
}, {
  dev = { path = bundle, patterns = { "." }, fallback = true },
  install = { missing = false },
  checker = { enabled = false },
})
