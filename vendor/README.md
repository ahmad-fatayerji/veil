# Vendored dependencies

## gpui-component 0.13.0

`gpui-component/` is a modified copy of
[gpui-component](https://github.com/longbridge/gpui-kit) 0.13.0 from crates.io,
licensed under the Apache License 2.0 (`gpui-component/LICENSE-APACHE`). Veil's
own source is MIT; this folder keeps its upstream license. The workspace uses it
through `[patch.crates-io]` in the root `Cargo.toml` and excludes it from the
workspace, so `cargo fmt --all` and `cargo clippy --workspace` do not touch it.

Removed from the published crate: `Cargo.lock`, `Cargo.toml.orig` and the
registry markers. Changes to upstream files, each of which starts with a
"Modified for Veil" note:

- `src/menu/popup_menu.rs`, `src/menu/menu_item.rs`: one menu highlight that
  glides between items with the tooltip's 200 ms `ease_in_out_cubic` move,
  fades in from no item and fades out when the pointer leaves. Items no longer
  paint their own highlight background.
- `src/tooltip.rs`: `ManagedTooltipExt` is public, so plain elements can use the
  shared tooltip layer and glide between triggers like the library's buttons.

To update, copy the new release over this folder, drop the files listed above,
and reapply the changes.
