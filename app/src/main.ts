import { startApp } from "./app.ts";
import { tauriBridge, tauriChatBridge } from "./bridge.ts";

const root = document.getElementById("root");
if (root) void startApp(document, root, { ...tauriBridge, ...tauriChatBridge });
