// Runs the Tauri CLI of ui/node_modules for the app in crates/aurion-app.
//
// The CLI is started from app/ui/, where it would not find the Tauri
// directory by itself, so this script names both directories through the
// environment variables the CLI reads. It starts no shell: it runs the
// JavaScript file that @tauri-apps/cli declares for the command `tauri`,
// with the Node binary that runs this script (D-146, D-162).

import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const scriptDirectory = dirname(fileURLToPath(import.meta.url));
const uiDirectory = resolve(scriptDirectory, "..");
const appDirectory = resolve(uiDirectory, "..");

process.env.TAURI_APP_PATH = resolve(appDirectory, "crates", "aurion-app");
process.env.TAURI_FRONTEND_PATH = uiDirectory;

const cliDirectory = resolve(uiDirectory, "node_modules", "@tauri-apps", "cli");
const cliPackage = JSON.parse(readFileSync(resolve(cliDirectory, "package.json"), "utf8"));
const declared = typeof cliPackage.bin === "string" ? cliPackage.bin : cliPackage.bin?.tauri;

if (typeof declared !== "string" || !/\.(c|m)?js$/.test(declared)) {
  console.error("@tauri-apps/cli declares no JavaScript file for the command `tauri`.");
  process.exit(1);
}

const result = spawnSync(
  process.execPath,
  [resolve(cliDirectory, declared), ...process.argv.slice(2)],
  { stdio: "inherit" },
);

if (result.error) {
  console.error(result.error.message);
  process.exit(1);
}
process.exit(result.status ?? 1);
