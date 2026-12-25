import assert from "node:assert/strict";
import { test } from "node:test";
import { tauriBridge } from "../src/bridge.ts";

test("each call names the command and arguments that app/src-tauri has", async () => {
  const seen = [];
  globalThis.window = { __TAURI_INTERNALS__: { invoke: async (command, args) => void seen.push([command, args]) } };
  try {
    await tauriBridge.appInfo();
    await tauriBridge.status();
    await tauriBridge.keySave("k");
    await tauriBridge.termsGet();
    await tauriBridge.termsAccept(2);
    await tauriBridge.models();
    await tauriBridge.quota();
  } finally {
    delete globalThis.window;
  }
  assert.deepEqual(
    seen.map(([command, args]) => [command, args && Object.keys(args).length ? args : undefined]),
    [["app_info"], ["status"], ["key_save", { key: "k" }], ["terms"], ["terms_accept", { version: 2 }], ["models"], ["quota"]].map(
      ([command, args]) => [command, args],
    ),
  );
});
