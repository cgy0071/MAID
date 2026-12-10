# MAID's vt100 backport

This is the MIT-licensed vt100 0.15.2 crate (library source and package
metadata), from doy/vt100-rust. The only source change backports
Grid::visible_rows from upstream 0.16.0: range limiting prevents deep
scrollback from returning extra rows or underflowing. The current
Ratatui 0.29 and vt100 0.16 releases require incompatible unicode-width
0.2 versions; the backport avoids changing the working UI stack for
this fix. Revisit it when upgrading Ratatui.

Upstream: https://github.com/doy/vt100-rust
