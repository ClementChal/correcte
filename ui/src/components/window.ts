import { getCurrentWindow } from "@tauri-apps/api/window";
import { element } from "../dom";

export function mountWindow(close: () => void) {
  const window = getCurrentWindow();
  document.addEventListener("contextmenu", (event) => event.preventDefault());
  element("close").addEventListener("click", close);
  element("titlebar").addEventListener("mousedown", (event) => {
    if (event.button !== 0 || (event.target as Element).closest("button")) return;
    event.preventDefault();
    void window.startDragging().catch(console.warn);
  });

  const handles = element("resize-handles");
  const directions = ["North", "NorthEast", "East", "SouthEast", "South", "SouthWest", "West", "NorthWest"] as const;
  directions.forEach((direction) => {
    const handle = document.createElement("div");
    handle.dataset.direction = direction;
    handle.addEventListener("mousedown", (event) => {
      if (event.button !== 0) return;
      event.preventDefault();
      void window.startResizeDragging(direction).catch(console.warn);
    });
    handles.append(handle);
  });
}
