import type { Shortcuts } from "./api";

function chord(event: KeyboardEvent): string {
  const key = event.key === "Enter" ? "Return" :
    event.key.length === 1 ? event.key.toUpperCase() : event.key;
  return (event.ctrlKey ? "Control+" : "") + (event.shiftKey ? "Shift+" : "") + key;
}

export function bindShortcuts(
  shortcuts: Shortcuts,
  buttons: { correct: HTMLButtonElement; copy: HTMLButtonElement; undo: HTMLButtonElement },
  close: () => void,
) {
  document.addEventListener("keydown", (event) => {
    if (event.defaultPrevented || event.isComposing || event.altKey || event.metaKey) return;
    const key = chord(event);
    if (key === "Escape" || key === shortcuts.close) {
      event.preventDefault();
      if (!event.repeat) close();
      return;
    }
    const button = key === shortcuts.correct ? buttons.correct :
      key === shortcuts.copyAll ? buttons.copy :
      key === "Control+Z" && !buttons.undo.hidden ? buttons.undo : undefined;
    if (!button || button.disabled) return;
    event.preventDefault();
    if (!event.repeat) button.click();
  });
}
