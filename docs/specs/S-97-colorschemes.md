# S-97: Colorschemes

* **Author:** neumann-mlucas
* **Status:** Approved
* **Date:** 2026-12-20
* **Scope:** post-alpha

--------------------------------------------------------------------------------

## Overview

This spec adds named colorschemes. Option `theme` picks one, as VisiData's
option `theme` does. vdrs has 14 built-in schemes. A user adds a scheme as a
Lua file `colors/<name>.lua` next to `init.lua`.

## Prior art

* **Neovim:** `:colorscheme X` runs `colors/X.lua` from the runtime path. The
  file sets highlight groups. The app cannot list or check a scheme before it
  runs it.
* **Yazi:** a flavor is a TOML file with data only. `theme.toml` picks a
  flavor and patches colours over it.
* **VisiData:** `vd.themes[name]` is a dict of `color_*` options. Option
  `theme`, `theme-input` and `theme-default` select one.

vdrs takes the file lookup from Neovim and the data-only content from Yazi
and VisiData. A scheme file returns a table, so vdrs can list and check it.

## Design

1. Option `theme` (default `dark`, live). `:set theme nord`, `O`,
   `vd.option("theme", …)`, `--theme` and `options.lua` all set it.
2. Built-in schemes: `dark`, `light`, and 12 schemes from one palette of
   15 colours each (`src/theme/schemes.rs`).
3. A scheme file returns `{ base = "<scheme>", <colour key> = <colour>, … }`.
   `base` defaults to `dark`. Lua locals give a palette.
4. Only the global config folder holds scheme files. A project folder runs no
   code before `:trust`.
5. `vd.set_theme(name)` sets option `theme` and drops earlier patches.
   `vd.set_theme { … }` patches colours over the scheme, as Yazi's
   `theme.toml`. The patches stay when option `theme` changes.
6. Two new colour keys, `fg` and `bg`, colour the whole screen. They default
   to the terminal's colours (`default`).
7. `theme-input` opens `:set theme ` with the scheme names listed.
   `theme-default` sets option `theme` back to `dark`. Neither has a key, as
   in VisiData.
8. An unknown name is an error at `vd.option`, `:set` and `--theme`. The
   error lists the scheme names.

## Not in scope

* Per-key text attributes (bold, italic). The theme keys stay colours.
* 256-colour indexes in colour text.
* A package manager for schemes.
