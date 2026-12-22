# S-99: Shell column

* **Author:** neumann-mlucas
* **Status:** Proposed
* **Date:** 2026-12-22
* **Scope:** post-alpha (decision 15, parity with VisiData 3.5.1)

--------------------------------------------------------------------------------

## Overview

`z;` adds a column that a shell command computes. It is VisiData's
`addcol-shell`. It is also the escape hatch for decision 18: a value that SQL
can't compute comes from any program, and vdrs has no Python code.

## Behavior

`z;` opens the ex line with `addcol-shell `. The command runs once for each row
of the view. `$name` or `${two words}` is the row's cell in that column.

```text
:addcol-shell curl -s -o /dev/null -w '%{http_code}' $url
:addcol-shell python3 -c 'import sys, math; print(math.sin(float(sys.argv[1])))' $x
```

* The new column holds the standard output as text, without its last line
  break. `#`, `%` and `@` type it, as any text column.
* A command that fails gives a null cell. The status line shows the number of
  failed rows and the first line of standard error.
* A `$name` that is neither a column nor an environment variable is an error
  before any command starts.

## Design

1. **Values are arguments, not command text.** vdrs replaces `$name` with
   `"${N}"` and runs `sh -c <command> sh <values…>`. A cell that holds
   `; rm -rf ~` stays one argument. VisiData quotes the value into the command.
2. **The command can still misread a value.** A cell that starts with `-` can
   act as an option of the program. The user writes `--` before it.
3. **A background job runs the commands,** ten at a time (VisiData's
   `max_threads`). `Ctrl-c` stops the job, kills the commands and adds no column.
4. **vdrs asks before it runs** if the view has more than 100 rows, or if the
   command comes from a session or a `.vdj` file. The question shows the
   command and the row count.
5. **The results are data.** The column holds the values, not a plan. A session
   saves the values, so a restore runs nothing. `:export` refuses the sheet.
   A reload or a tail does not run the command for new rows.

VisiData runs a command only when its row is on screen. vdrs runs all rows,
because a sort, a filter or a save needs every value.

## Cost

One process starts per row. Measured on 2026-12-22, one worker: `sh` takes
2.4 ms and `python3` takes about 20 ms. With ten workers on enough cores, the
estimate for 10,000 rows is 3 s with `sh` alone and 20 s with `python3`.

## Open Questions

1. **A batch form for big sheets.** `:addcol-pipe <command>` starts one process,
   writes the current column to it, one value per line, and reads one line per
   row. One Python process answered 1M integers in 0.89 s. VisiData has no such
   command. Recommended: ship `z;` first, and add this when `z;` is too slow.
2. **Standard error.** VisiData adds a second column, `<command>_stderr`.
   Recommended: no second column; the status line shows the failure.
3. **`delay`.** VisiData asks for seconds between starts, for rate limits.
   Recommended: `delay=<seconds>` as an optional first argument.

## Verification Plan

1. `Harness` tests: a value with quotes, spaces, `;` and a line break reaches
   the command unchanged; a failed row is null; `Ctrl-c` adds no column; the
   question appears above 100 rows and in a session.
2. A session round-trip runs no command.
3. The replay file `issue3103` passes.
