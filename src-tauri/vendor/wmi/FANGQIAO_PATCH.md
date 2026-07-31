# Fangqiao dependency patch

This directory contains the source of `wmi 0.18.4` from crates.io, under its
upstream MIT or Apache-2.0 license.

Only its Windows dependency constraints are changed: `windows` and
`windows-core` are both pinned to `0.62.2`. The upstream manifest permits each
crate to resolve independently across `>=0.59, <0.63`; in Fangqiao's Tauri and
Iroh dependency graph Cargo otherwise selects `windows 0.61` with
`windows-core 0.62`, which fails to compile on Windows.

Upstream: <https://github.com/ohadravid/wmi-rs/tree/v0.18.4>
