/**
 * Shows one screen at a time. After the first one, focus moves to the new
 * heading so that keyboard and screen reader users know the page changed.
 */
export function createScreens(root: HTMLElement): (content: Node[]) => void {
  let first = true;
  return (content) => {
    root.replaceChildren(...content);
    const heading = root.querySelector("h1");
    heading?.setAttribute("tabindex", "-1");
    if (!first) heading?.focus();
    first = false;
  };
}
