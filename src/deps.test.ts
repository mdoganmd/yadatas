// @vitest-environment node
import { readFileSync } from "node:fs";
const pkg = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8"));
it("runtime JS dependencies are exactly the local-only allow-list", () => {
  expect(Object.keys(pkg.dependencies).sort()).toEqual(["@codemirror/commands", "@codemirror/lang-markdown", "@codemirror/language", "@codemirror/state", "@codemirror/view", "@lezer/highlight", "@tauri-apps/api", "@tauri-apps/plugin-dialog", "react", "react-dom"]);
});
it("no network plugin or HTTP client anywhere", () => {
  const all = Object.keys({ ...pkg.dependencies, ...pkg.devDependencies });
  for (const n of all) expect(n).not.toMatch(/^@tauri-apps\/plugin-(http|updater|websocket|upload)$|^(axios|node-fetch|got|ky|undici)$/);
});
