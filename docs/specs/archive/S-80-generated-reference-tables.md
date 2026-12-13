# S-80 — Generated reference tables in the user guide

Status: **built 2026-12-09/10** (all three phases).
Depends on: S-15 (feature inventory), S-26 D (vim profile), S-68 (VisiData default keys).

## 1. Why

- The default keys exist in three places that people keep in step by hand:
  - `Keymap::defaults()` in `src/keymap.rs` (241 chords, short `desc`).
  - The key list in `docs/index.html` (`#keytable`, 238 rows, 19 groups).
  - The first-run `init.lua`, which `default_init_lua` in `src/plugins/config.rs` already generates.
- The vim profile is Lua text (`VIM_PROFILE`, `src/plugins/config.rs`). The guide's vim table is a hand-written copy of it.
- The Ex table (`#extable`) is a hand-written list of the commands that `exline::command` parses.
- The tests check only one direction. `user_guide_documents_every_default_key` checks that each default chord has a row.
  No test checks the descriptions, the groups, or rows for keys that no longer exist.
- The two copies have drifted apart: 256 description lines in the guide and in `keymap.rs` do not match.
  The guide's descriptions are longer and contain markup.

## 2. Decision: Rust stays the source

The defaults stay in `Keymap::defaults()`. The guide tables become generated output, like the golden screens.

We rejected a Lua file as the source of the defaults for these reasons:

- The compiler checks each `Action` variant and its arguments. A Lua file is checked only when it loads.
- Actions with arguments (`CursorDown { count }`, `NumberAsk`, `RowSpan`, `SelOp`) would need a Lua spelling for each argument.
- `vdrs -N` and `--headless` would need a Lua state only to get the defaults.
- The groups and long descriptions would still need a home, in Lua or in Rust.

The generated `init.lua` keeps the Lua view of the defaults for users.

## 3. Data model

- `keymap::default_keys()` returns a `DefaultKey` per default sheet binding:
  - `chord`: the `Chord` that `Keymap::defaults()` binds.
  - `group: &'static str`. It is the heading in the key list, for example `"Move"` or `"Columns & types"`.
  - `text: &'static str`. It is the one description of the key, with markup.
- `Chord` does not change. `vd.bind`, macros and the vim profile build chords that have no guide row.
- The entries sit in `group("Move", vec![…])` blocks, in the guide's order.
  No default chord is a prefix of another, so the order changes no binding.
- Each key has one description. Readers get it in three forms:
  - The guide shows `text` as HTML.
  - `chord.desc` is `text` without the markup. The `z Ctrl-h` key sheet and the generated `init.lua` show it.
  - `keymap::label(desc)` is the part of `desc` before the first `;`, `(` or `. ` (sentence end).
    The which-key popup, the hint line, the sidebar help page, the macro preview and the ex-line usage show it.
- Write each text so that its label works alone. Put details after a `;` or in parentheses.
  We rejected a second, short description per key: the two texts drifted apart (256 lines differed).
- `text` uses a small markup that the generator turns into HTML:
  - `` `x` `` becomes `<code>x</code>`.
  - `[x]` becomes `<kbd>x</kbd>`.
  - The 238 guide descriptions needed no other markup.
- The generator escapes all other text. No raw HTML goes in Rust strings.
- The group order is the order of the first chord in each group.

## 4. Generated blocks

- Each table sits between `<!-- generated:<name> -->` and `<!-- /generated -->` in `docs/index.html`.
- `src/guide.rs` renders the blocks. `golden_guide_screens` writes them under `UPDATE_GOLDEN=1`, in the same pass as the `golden:` blocks.
  One test writes the file, so parallel tests cannot lose a write.
- `guide_tables_are_current` renders each block and compares it with the guide. If the guide is stale, the test fails.
- The generated rows keep the attributes the page script and the tests use: `data-keys`, `data-ex`, `class="kgroup"`.

| Block | Source | Phase |
|---|---|---|
| `keys` | `Keymap::defaults().sheet`: `group`, `on`, `doc` or `desc` | 1 |
| `vim` | `plugins::VIM_KEYS`, and the default each key replaces | 2 |
| `ex` | `exline::SIGNATURES`: usage, aliases, `text` | 3 |

## 5. Phases

1. Key list — verify: `UPDATE_GOLDEN=1` gives a key table with the same rows and groups as today.
   - Add `group` and `doc` to `Chord`. Move the 238 guide descriptions into `keymap.rs` as `doc`.
   - Add the `keys` generator and its staleness test.
   - `user_guide_documents_every_default_key` becomes part of the staleness test, so remove it.
   - Built: the table kept its rows and groups. Alt keys print as one key (`Alt-+`).
     The four keyless rows (`:highlight-clear`, `:select-first`, `:select-equal-selected`, `:open-url`) moved to the Ex table.
2. Vim table — verify: the generated table lists each key that the vim profile changes, and nothing else.
   - Built: `plugins::VIM_KEYS` holds each binding: keys, action (`None` unbinds), a note in guide markup.
     `vim_profile()` generates the Lua that `vd.option("keymap", "vim")` runs, so the bindings stay `vd.bind` calls.
   - The table has four columns: key, action, the default it replaces, note.
     The guide reads "replaces" from `default_keys`, so it can't drift. It found four defaults the hand-written table missed: `.`, `Ctrl-d`, `Ctrl-u`, `Ctrl-o`.
   - `user_guide_lists_every_vim_profile_key` is gone: the generated block covers it.
3. Ex table — verify: each entry parses, and each command that `exline::command` accepts has an entry.
   - Built: `Signature.help` became `text`, one description in the guide markup, as for keys.
     `Signature::help()` is its label: the completion note and the `:cmd ` usage line show it.
   - `SIGNATURES` gained the 28 named actions the hand-written table described (`:corr`, `:split`, `:qq`, …).
     A completion note of a command with a default key also names the key.
   - A row per signature, in `SIGNATURES` order. The name is code, the arguments plain text, then aliases.
     Rows that grouped several commands (`:undo`, `:redo`) split into one row each.
   - `listed_commands_exist` checks that each entry parses; `every_parsed_command_has_a_signature` checks the other direction.
   - Three rows stay hand-written after the block: `:s/…`, `:42` and "any action name".
     They are not signatures, so `user_guide_commands_exist` stays for them.
   - The merge found one wrong help line: `:source` runs an ex script, not a Lua file.

## 6. Out of scope

- A GitHub wiki. It is a separate git repository, so it would need a CI job that pushes to it. `docs/index.html` is the site.
- The prose sections of the guide. People keep writing them by hand.
- The `Action::NAMED` list in the Lua section. `user_guide_lists_every_action_name` already checks it. It could become a fourth block later.

## 7. Open questions

- Settled: a vim table row shows what the key does by default, from `default_keys`.
- Open: the ex table has no group headings. `SIGNATURES` has its groups only as comments.
