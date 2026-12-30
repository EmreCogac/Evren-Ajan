import assert from "node:assert/strict";
import { test } from "node:test";
import { tauriBridge, tauriChatBridge } from "../src/bridge.ts";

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
    await tauriBridge.keyDelete();
    await tauriBridge.settingsSet({ masking: false });
    await tauriBridge.settingsSet({ history: true });
    await tauriBridge.openModeOn(1);
    await tauriBridge.openModeOff();
    const form = { kind: "openai", address: "a", key: "k", host: "h" };
    await tauriBridge.providerGet();
    await tauriBridge.providerPreview("a");
    await tauriBridge.providerTest(form);
    await tauriBridge.providerSave(form, "m");
    await tauriBridge.providerDelete();
    await tauriBridge.portalOpen();
    await tauriBridge.clipboardKeyFind();
    await tauriBridge.clipboardKeySave();
    await tauriBridge.memoryList();
    await tauriBridge.memoryReplace("i", "t");
    await tauriBridge.memoryDelete("i");
    await tauriBridge.memoryClear();
    await tauriBridge.skills();
    await tauriBridge.skillPick();
    await tauriBridge.skillAdd("n");
    await tauriBridge.skillRemove("n");
    await tauriBridge.hideList();
    await tauriBridge.hideAdd("e");
    await tauriBridge.hideRemove("e");
    await tauriBridge.proxyStatus();
    await tauriBridge.proxySave("u", "p");
    await tauriBridge.proxyDelete();
    await tauriBridge.screenStatus();
    await tauriBridge.screenSet(true);
    await tauriBridge.screenWindowList();
    await tauriBridge.screenAdd(1);
    await tauriBridge.screenPick();
    await tauriBridge.screenRemove(1);
  } finally {
    delete globalThis.window;
  }
  assert.deepEqual(
    seen.map(([command, args]) => [command, args && Object.keys(args).length ? args : undefined]),
    [
      ["app_info"],
      ["status"],
      ["key_save", { key: "k" }],
      ["terms"],
      ["terms_accept", { version: 2 }],
      ["models"],
      ["quota"],
      ["key_delete"],
      ["settings_set", { masking: false }],
      ["settings_set", { history: true }],
      ["open_mode_on", { version: 1 }],
      ["open_mode_off"],
      ["provider_get"],
      ["provider_preview", { address: "a" }],
      ["provider_test", { kind: "openai", address: "a", key: "k", host: "h" }],
      ["provider_save", { kind: "openai", address: "a", key: "k", host: "h", model: "m" }],
      ["provider_delete"],
      ["portal_open"],
      ["clipboard_key_find"],
      ["clipboard_key_save"],
      ["memory_list"],
      ["memory_replace", { id: "i", text: "t" }],
      ["memory_delete", { id: "i" }],
      ["memory_clear"],
      ["skills"],
      ["skill_pick"],
      ["skill_add", { name: "n" }],
      ["skill_remove", { name: "n" }],
      ["hide_list"],
      ["hide_add", { entry: "e" }],
      ["hide_remove", { entry: "e" }],
      ["proxy_status"],
      ["proxy_save", { username: "u", password: "p" }],
      ["proxy_delete"],
      ["screen_status"],
      ["screen_set", { on: true }],
      ["screen_windows"],
      ["screen_add", { id: 1 }],
      ["screen_pick"],
      ["screen_remove", { id: 1 }],
    ].map(([command, args]) => [command, args]),
  );
});

test("the chat calls use the command names of the contract", async () => {
  const seen = [];
  let callbacks = 0;
  globalThis.window = {
    __TAURI_INTERNALS__: {
      transformCallback: () => ++callbacks,
      invoke: async (command, args) => void seen.push([command, Object.keys(args ?? {}), args]),
    },
  };
  try {
    const b = tauriChatBridge;
    await b.folder();
    await b.folderPick();
    await b.drops(() => {});
    await b.dropAccept();
    await b.chatSend("soru", () => {});
    await b.chatStop();
    await b.chatNew();
    await b.approvalAnswer("7", true);
    await b.undoPeek();
    await b.undo();
    await b.chatList();
    await b.chatOpen("a1");
    await b.chatDelete("a1");
    await b.chatForget();
    await b.linkOpen("https://ornek.test");
  } finally {
    delete globalThis.window;
  }
  assert.deepEqual(
    seen.map(([command, keys]) => [command, ...keys]),
    [
      ["folder"],
      ["folder_pick"],
      ["drops", "channel"],
      ["drop_accept"],
      ["chat_send", "text", "channel"],
      ["chat_stop"],
      ["chat_new"],
      ["approval_answer", "id", "allow"],
      ["undo_peek"],
      ["undo"],
      ["chat_list"],
      ["chat_open", "id"],
      ["chat_delete", "id"],
      ["chat_forget"],
      ["link_open", "url"],
    ],
  );
});
