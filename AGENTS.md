# Rules for agents working on DroiDiorD

1. **GPUI comes only through `gpui-kit = "=1.2.0"`** (gpui 0.3.0). Never add `gpui` directly
   and never bump one without the other.
2. **Never invent a GPUI or gpui-kit API.** Check the real signature in
   `~/.cargo/registry/src/index.crates.io-*/gpui-0.3.0`, `gpui-component-1.2.0`,
   `gpui-base-1.2.0` or `gpui-kit-1.2.0` before using it. `../repos/gpui-kit/skills/gpui-kit/`
   holds the kit's own usage guides.
3. **Layering**: `droidiord-core`, `droidiord-update`, `droidiord-mirror`, and `brand` never depend
   on GPUI. Only `apps/droidiord` does.
4. **Render helpers** that take `window` / `cx` and return `impl IntoElement` must say
   `+ use<>` (edition 2024 otherwise captures the `&mut` borrows), or return `AnyElement`.
5. **Keep render functions small.** In debug builds one huge builder chain needed a ~580 KB stack
   frame and overflowed the 1 MiB Windows main stack; `build.rs` now links a 16 MiB stack, and
   clippy's `large_stack_frames` warning means: split the function.
6. **No Win32 window calls inside a GPUI update closure** (they re-enter GPUI's WndProc). Window
   tiling and focus run on the backend runtime through `DroidApp::run`.
7. **The adb server is shared** with other tools: never kill it implicitly. Spawned scrcpy gets the
   app's adb through the `ADB` variable (`process::scrcpy_command`).
8. **Adding a scrcpy flag** = field in `ScrcpyConfig` + emit in `to_args()` + descriptor in
   `schema::GROUPS` + a case in `tests/fixtures/parity.json`. `schema::tests::every_path_exists`
   fails if a descriptor names a missing field.
9. **Gates**: `cargo xtask gate` (fmt, clippy `-D warnings`, tests) before every commit.
10. **Docs**: plain, dated facts; no promises. Plans and status live in `docs/PLAN.md`.
11. **The product name is temporary.** Never write "DroiDiorD", `droidiord` paths, `DROIDIORD_*`
    variable names or the releases repository in code: use `brand::NAME`, `brand::SLUG`,
    `brand::env(..)` / `brand::env_var(..)` and `brand::REPO`. See `docs/RENAME.md`.
