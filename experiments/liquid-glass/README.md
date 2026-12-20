# Liquid glass test

A standalone window (not part of Pixie) that tries an Apple-style "liquid
glass" panel drawn in software with iced's tiny-skia renderer, and shows how
much memory it costs.

The screen area under the window is copied once, before the window appears.
The glass (bent edges, coloured fringes, light frost, bright rim, shadow) is
computed from that copy on the CPU and drawn as one image. The window never
moves, so the copy stays lined up with what is behind it.

    cargo run --release            # glass
    cargo run --release -- --plain # same window, flat panel, no screen copy

Esc closes the window. Memory is shown in the window and printed every second:
private working set (Task Manager's "Memory" column), commit (private bytes)
and working set.

`cargo run --release --example snapshot -- out.ppm 1.5` renders the glass over
a test grid, without Windows.
