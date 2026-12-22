# Renaming the product

"DroiDiorD" is a working name. The rename is planned, and the code is set up so that it is a short,
safe change. Dated 2026-12-22.

## What follows the name automatically

Everything user-visible and every per-user location is derived from `crates/brand/src/lib.rs`:

- `brand::NAME`: window titles, toasts, the Start-menu shortcut, the "Installed apps" entry
  (`HKCU\...\Uninstall\<NAME>`), the data folder `%LOCALAPPDATA%\<NAME>`, `Pictures/<NAME>`,
  `Videos/<NAME>`, the HTTP user agent.
- `brand::SLUG`: the executable name, release zip names, temporary folder names.
- `brand::ENV_PREFIX`: environment variables (`<PREFIX>_UPDATE_URL`, `_ALLOW_UNSIGNED`, `_BIN_DIR`,
  `_INSTALL_DIR`, `_RELEASE_KEY`, ...).
- `brand::REPO`: where installed copies look for updates.

## Steps

1. In `crates/brand/src/lib.rs`, add the current `NAME` to the front of `PREVIOUS_NAMES`, then set
   the new `NAME`, `SLUG`, `ENV_PREFIX`, `REPO` and `PUBLISHER`.
2. Rename the binary package in `apps/droidiord/Cargo.toml` (`[package] name` and `[[bin]] name`)
   to the new `SLUG`; the test `build_info::tests::binary_is_named_after_slug` fails until they agree.
3. Optional, cosmetic: rename the crate folders and `droidiord-*` package names
   (`droidiord-core`, `droidiord-update`, `droidiord-mirror`) and the `use droidiord_*` paths.
   Nothing user-facing depends on them.
4. Rename the workflows' variables and secrets (`DROIDIORD_*` in `../.github/workflows/`) to the
   new prefix, and in the repository settings.
5. `cargo xtask gate`.

## What is preserved on purpose

- **User data**: on first start under the new name, `paths::data_dir` moves the newest folder found
  under a `PREVIOUS_NAMES` entry to the new location. The database file name
  (`paths::DATABASE_FILE` = `droidiord.db`) never changes, so presets, profiles and history carry over.
- **Updates across the rename**: the last release under the old name must already point at the new
  `REPO` (or the old repository must keep publishing a final manifest that does), otherwise
  installed copies never see the renamed builds.
- **Old install**: the old Start-menu shortcut and Uninstall entry stay until the user uninstalls the old
  copy. Removing them automatically is a possible later step (`install::uninstall` keyed on a previous name).
