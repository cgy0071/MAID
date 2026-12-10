# MAID's vt100 backport

This is the MIT-licensed vt100 0.15.2 crate (library source and package
metadata), from doy/vt100-rust. This copy backports
Grid::visible_rows from upstream 0.16.0: range limiting prevents deep
scrollback from returning extra rows or underflowing. The current
Ratatui 0.29 and vt100 0.16 releases require incompatible unicode-width
0.2 versions; the backport avoids changing the working UI stack for
this fix. Revisit it when upgrading Ratatui.

MAID also maintains the cursor and cell invariants when changing geometry:
saved cursor positions stay inside the resized grid, shrinking a row removes
an incomplete wide cell, and a one-column grid uses a placeholder for glyphs
that cannot fit.

Upstream: https://github.com/doy/vt100-rust
