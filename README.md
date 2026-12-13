# AURION

Offline-first desktop accounting: a Rust core with a Tauri 2 and React shell. One codebase builds both apps:

- Windows: github.com/miniumquasar/Aurion-Win. The `windows-build` workflow builds `aurion-app.exe` there.
- Mac: github.com/miniumquasar/Aurion-MAC.

To build locally, run `node ui/scripts/tauri.mjs build --no-bundle` from this folder. The app is then at `target/release/aurion-app` (`aurion-app.exe` on Windows).
