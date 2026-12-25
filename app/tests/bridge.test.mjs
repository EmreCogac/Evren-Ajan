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
    await b.approvalAnswer("7", true);
    await b.undoPeek();
    await b.undo();
    await b.chatKeep();
    await b.chatContinue();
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
      ["approval_answer", "id", "allow"],
      ["undo_peek"],
      ["undo"],
      ["chat_keep"],
      ["chat_continue"],
      ["chat_forget"],
      ["link_open", "url"],
    ],
  );
});
