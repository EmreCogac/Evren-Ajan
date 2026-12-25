import { invoke } from "@tauri-apps/api/core";
import { type AppInfo, showStart } from "./screens/start.ts";

const root = document.getElementById("root");
if (root) {
  void showStart(document, root, () => invoke<AppInfo>("app_info"));
}
