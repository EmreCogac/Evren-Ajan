import { invoke } from "@tauri-apps/api/core";
import { createScreens } from "./components/screens.ts";
import { aboutScreen } from "./screens/about.ts";
import { type AppInfo, startScreen } from "./screens/start.ts";

const root = document.getElementById("root");
if (root) {
  const show = createScreens(root);
  const showStart = () =>
    show(
      startScreen(document, {
        appInfo: () => invoke<AppInfo>("app_info"),
        onAbout: () => show(aboutScreen(document, { onBack: showStart })),
      }),
    );
  showStart();
}
