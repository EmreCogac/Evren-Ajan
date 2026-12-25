import { paragraph } from "../components/paragraph.ts";
import { tr } from "../i18n/tr.ts";

export type AppInfo = { version: string };

export async function showStart(
  doc: Document,
  root: HTMLElement,
  appInfo: () => Promise<AppInfo>,
): Promise<void> {
  const heading = doc.createElement("h1");
  heading.textContent = tr.title;
  const status = paragraph(doc, tr.checking);
  status.setAttribute("role", "status");
  root.replaceChildren(
    heading,
    paragraph(doc, tr.unofficial, "notice"),
    paragraph(doc, tr.intro),
    status,
  );
  try {
    status.textContent = tr.ready((await appInfo()).version);
  } catch {
    status.textContent = tr.failed;
  }
}
