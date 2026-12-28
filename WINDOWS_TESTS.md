# Windows: what is built and which tests are still pending

Status on 2026-12-28. The Mac is built and tested first; Windows shares the same code.

- **Builds:** the Windows app compiles on a GitHub Windows runner (workflow `windows-build`, last green run 2026-12-25).
- **Tests:** none has run on Windows yet. On the Mac the same gate passes with 1,774 tests.
- **Hand checks:** nothing has been tried by a person on a Windows PC.

## 1. Getting a Windows app without building it

Every push to `main` of `Aurion-Win` runs `windows-build`. Open the run on the Actions tab and download the artifact `aurion-windows-x64`: it holds `aurion-app.exe`. This is the quickest route.

To build on the Windows PC instead, it needs:

- Visual Studio Build Tools with "Desktop development with C++" (the compiler, `nmake` and the Windows SDK).
- Rust from rustup. `rust-toolchain.toml` selects 1.99.1 by itself.
- Node 26 (`.nvmrc`), then `npm ci` in `ui`.
- Perl on the PATH (for example Strawberry Perl): the encrypted database builds OpenSSL from source. NASM is optional.
- The WebView2 runtime: part of Windows 11; Windows 10 may need it installed.

Then, from `ui`: `node scripts\tauri.mjs build --no-bundle`. The first build is slow because of OpenSSL.

## 2. Tests to run on GitHub (pending)

Workflow `windows-tests`, started by hand: Actions tab, `windows-tests`, "Run workflow". It runs only in `Aurion-Win`. Every step runs even when an earlier one fails, and the tests do not stop at the first failure, so **one run lists everything that is wrong on Windows**.

| # | Step | Command | What it shows on Windows | Mac | Windows |
|---|---|---|---|---|---|
| 1 | UI build | `npm run build` | TypeScript and the bundle | pass | pending |
| 2 | UI money check | `cargo xtask check-ui-money` | no arithmetic on money in the UI | pass | pending |
| 3 | Clippy | `cargo clippy --all-targets -- -D warnings` | the Windows-only code compiles with no warning | pass | pending |
| 4 | Static checks | `cargo xtask check-all` | frozen files match `FROZEN.lock`; layer, network and float rules | pass | pending |
| 5 | Tests | `cargo test --workspace --no-fail-fast` | every test below | 1,774 pass | pending |

What step 5 runs, with the Mac counts:

| Group | Tests | Covers |
|---|---|---|
| `aurion-l0-platform` | 93 | vault folder, lock, backup and restore, folder rule, licence codes, the pack store |
| `aurion-l1-ledger` | 188 | posting, periods, audit chain |
| `aurion-l2-subledger` | 76 | invoices, bills, payments, bank lines |
| `aurion-l3-jurisdiction` | 72 | packs, pins, dated rules, tax module host, return calendar |
| `aurion-l4-practice` | 216 | commands, sessions, roles, vault lifecycle |
| `aurion-l5-review` | 386 | close checklist, proposals, the analysis modules |
| `aurion-l6-readmodels` | 80 | reports |
| `aurion-money`, `aurion-cartridge-api`, `aurion-cart-uk`, `aurion-cart-ae`, `aurion-cart-de`, `aurion-cart-fr`, `aurion-cart-eu`, `aurion-cart-us`, `aurion-cart-us-sales`, `aurion-cart-in`, `aurion-cart-bd`, `aurion-sys-volume` | 197 | exact decimals, the UK, UAE, German and French tax modules, the UAE, German and French return drafts, the EU overlay's pack checks, facts and golden cases, the US settings and the Texas rate rules and return draft, the India rates and settings, the Bangladesh rates, return calendar, creation guard and tax module, the German, French and India return calendars, the drive-type call |
| `aurion-cli` | 169 | every scripted scenario against its golden file; the self-check binary |
| `aurion-app` | 173 | the wire types the screens use |
| `xtask` | 124 | the static checks themselves |

Reading a run:

- The run's summary page lists each failing test and the result line of each group.
- The full output is the artifact `windows-test-log`.
- To repeat one area after a fix, start the workflow again with the `filter` box filled, for example `path_rule` or `restore`.

Where failures are most likely on a first run (none is known, these are the places that touch the file system):

- restore over an existing vault: it renames the vault folder twice, which Windows refuses while any file inside is open;
- anything comparing a path as text (`\` against `/`);
- the self-check binary, which starts a child process.

## 3. Checks only a person at a Windows PC can do (pending)

| # | Do | Expect |
|---|---|---|
| 1 | Start `aurion-app.exe` | one window; no console window behind it; the system title bar; the stage rail runs the full height |
| 2 | Look at text and figures | Segoe UI Variable for text, Cascadia Mono for figures and codes |
| 3 | Press Ctrl+K; move with Tab | the command bar opens; the focus rectangle is visible on every control |
| 4 | Turn on a contrast theme in Windows settings | system colours are kept; the current stage, module and view are still marked |
| 5 | Set display scaling to 100%, 150% and 200% | nothing is cut off at the smallest window size |
| 6 | Create a vault in a plain local folder, for example `C:\AURION\Test.aurion` | created. You type the passphrase yourself |
| 7 | Close it and open it again | opens with the passphrase |
| 8 | Create a vault under `OneDrive\Documents` or a Dropbox folder | refused as a sync folder |
| 9 | Create a vault on a mapped network drive or a `\\server\share` path (skip without a share) | refused as a network volume |
| 10 | Open the same vault in a second copy of the app | refused, and the holder is named |
| 11 | Look in `%LOCALAPPDATA%\AURION` | `library.json`, `snapshots` and `audit-anchor` are there; nothing was written beside the `.exe` |
| 12 | Open the licence screen; restart the app; restart Windows | the installation code is the same each time |
| 13 | Make a backup, then restore it to a new folder, then restore it over the open vault's folder | both restores succeed and the old folder is kept under its replaced name |
| 14 | Post one invoice and one bill, then open the trial balance | the same figures as the same entries on the Mac |
| 15 | Use the app with the network cable out and Wi-Fi off | everything works; Windows Firewall never asks about AURION |

## 4. Fixed from the Mac, not yet run on Windows

Found by reading the code on 2026-12-27. Each would have stopped the Windows app or its tests.

- **Line endings.** A Windows checkout rewrote text files with CRLF, so the hash of every database migration differed from `FROZEN.lock` and no vault could be created. `.gitattributes` now keeps LF everywhere.
- **Every local folder refused.** Windows resolves `C:\…` to `\\?\C:\…`, which the folder rule read as a network share. The rule now reads the plain form (covered by a test that also runs on the Mac).
- **Data folder.** The app looked for `HOME`, which Windows does not set, and would have written beside the `.exe`. It now uses `%LOCALAPPDATA%\AURION`: the local profile, because a roaming profile is copied to a server and the closing snapshots live there.

## 5. Known differences on Windows

- The copy of each vault's audit-chain head in the system key store exists on macOS only. Windows keeps the file copy in the data folder, so a cut audit trail is still noticed, but someone who edits that file can hide it.
- The network-drive test calls `GetDriveTypeW`, the one `unsafe` call in the workspace. It type-checks for Windows from the Mac; it has never run.
- No installer, signing or ARM build yet: the workflow produces a bare `aurion-app.exe` for x64.
