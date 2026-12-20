# Liquid glass test

A standalone window (not part of Pixie) that tries an Apple-style "liquid
glass" panel drawn in software with iced's tiny-skia renderer, and shows how
much memory it costs.

The screen area under the window is copied once, before the window appears.
The glass (bent edges, coloured fringes, light frost, bright rim, shadow) is
computed from that copy on the CPU and drawn as one image. The window never
moves, so the copy stays lined up with what is behind it.

    cargo run --release -- [flags]
    cargo run --release --features gpu -- [flags]   # also has iced's GPU renderer

Flags:

- `--plain`: flat panel, no screen copy, to compare memory
- `--live`: copy and redraw about 30 times a second. The window is left out of
  screen captures (`WDA_EXCLUDEFROMCAPTURE`), so it doesn't copy itself
- `--edge=squircle`: the first edge (Snell's law over a rounded bezel) instead
  of strength × ratio⁸ (the middle stays flat, a thin rim bends hard)
- `--trim`: when hidden, hand unused pages back to Windows (`EmptyWorkingSet`)
- `--cycle`: open 6 s, hide 10 s, reopen 6 s, quit

With `--features gpu`, `ICED_BACKEND=wgpu` or `ICED_BACKEND=tiny-skia` picks the
renderer. H hides the window for 10 s, Esc quits. Memory is shown in the
window and printed every second, tagged with the state (open, hidden,
hidden+trimmed, reopened): private working set (Task Manager's "Memory"
column), commit (private bytes) and working set.

`cargo run --release --example snapshot -- out.ppm 1.5` renders the glass over
a test grid, without Windows (`EDGE=squircle` for the first edge).
