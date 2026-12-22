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
- `--look=N`: start on look N (default 2, see below)
- `--trim`: when hidden, hand unused pages back to Windows (`EmptyWorkingSet`)
- `--cycle`: open 6 s, hide 10 s, reopen 6 s, quit

With `--features gpu`, `ICED_BACKEND=wgpu` or `ICED_BACKEND=tiny-skia` picks the
renderer.

Keys: 1–6 switch looks while the window is open, - and + (or [ and ]) weaken
or strengthen the bend, B steps the frost (none, light, medium, heavy), H hides
the window for 10 s, Esc quits. The looks:

1. Snell bezel: light through a rounded bevel (refractive index 1.5)
2. Thin rim: strength × ratio⁸, pulled square to the nearest edge
3. The kit's exact map: ratio⁸ pulled toward the centre, strength a share of
   the panel's width and height, full bend up to the edge
4. Subtle: look 2 at 40 % bend with more frost
5. Frosted: no bend, heavy frost
6. Clear rim only: no bend, no frost, just the rim and shadow
 Memory is shown in the
window and printed every second, tagged with the state (open, hidden,
hidden+trimmed, reopened): private working set (Task Manager's "Memory"
column), commit (private bytes) and working set.

`cargo run --release --example snapshot -- out.ppm 1.5` renders the glass over
a test grid, one look under the other, without Windows. A third argument, a
PPM of the window's size, replaces the grid.

## Legible designs

`src/legible.rs` holds glass designed around readable text: the bend and the
light stay in a rim along the edge, the core where the text sits is frosted,
its colours lifted, and its tint deepened only where the backdrop is bright
enough to hurt the faintest text's contrast (WCAG AA, 4.5:1). Pixie's glass
styles are this file. `cargo run --release --example legible -- OUT W H
a.ppm ...` renders every design over the given backdrops in both themes.
