import { readClipboard, writeClipboard } from "../api";
import { element } from "../dom";

export function mountEditorMenu(
  input: HTMLTextAreaElement,
  revision: () => number,
  showError: (message: string) => void,
) {
  const menu = element("editor-menu");
  const items = [...menu.querySelectorAll<HTMLButtonElement>("button")];

  function close(focus = false) {
    if (menu.hidden) return;
    menu.hidden = true;
    if (focus) input.focus({ preventScroll: true });
  }

  function open(x: number, y: number) {
    if (input.readOnly) return;
    const selection = input.selectionStart !== input.selectionEnd;
    items.forEach((item) => {
      const action = item.dataset.edit;
      item.disabled = (action === "cut" || action === "copy") && !selection ||
        action === "selectAll" && !input.value;
      item.parentElement?.classList.toggle("menu-disabled", item.disabled);
    });
    menu.hidden = false;
    menu.style.left = Math.max(0, Math.min(x, innerWidth - menu.offsetWidth)) + "px";
    menu.style.top = Math.max(0, Math.min(y, innerHeight - menu.offsetHeight)) + "px";
    items.find((item) => !item.disabled)?.focus();
  }

  input.addEventListener("contextmenu", (event) => {
    event.preventDefault();
    open(event.clientX, event.clientY);
  });
  document.addEventListener("keydown", (event) => {
    if (event.target !== input || event.defaultPrevented) return;
    if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) return;
    event.preventDefault();
    event.stopPropagation();
    const bounds = input.getBoundingClientRect();
    const inset = parseFloat(getComputedStyle(input).paddingInlineStart);
    open(bounds.left + inset, bounds.top + inset);
  });

  items.forEach((item) => item.addEventListener("click", async () => {
    const { selectionStart, selectionEnd, value } = input;
    const activeRevision = revision();
    const action = item.dataset.edit;
    close(true);
    // Keep an asynchronous clipboard result tied to the selection that opened the action.
    const selectionIsCurrent = () => revision() === activeRevision && !input.readOnly &&
      input.value === value && input.selectionStart === selectionStart && input.selectionEnd === selectionEnd;
    try {
      if (action === "paste") {
        const text = await readClipboard();
        if (text !== null && selectionIsCurrent()) document.execCommand("insertText", false, text);
      } else if (action === "cut" || action === "copy") {
        await writeClipboard(value.slice(selectionStart, selectionEnd));
        if (action === "cut" && selectionIsCurrent()) document.execCommand("delete");
      } else if (action === "selectAll") {
        input.select();
      } else if (action === "undo" || action === "redo") {
        document.execCommand(action);
      }
    } catch (error) {
      if (revision() === activeRevision) showError(String(error));
    }
  }));

  menu.addEventListener("keydown", (event) => {
    if (event.key === "Escape" || event.key === "Tab") {
      close(true);
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
      }
    } else if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
      event.preventDefault();
      const enabled = items.filter((item) => !item.disabled);
      const index = enabled.findIndex((item) => item === document.activeElement);
      const next = event.key === "Home" ? 0 : event.key === "End" ? enabled.length - 1 :
        (index + (event.key === "ArrowDown" ? 1 : -1) + enabled.length) % enabled.length;
      enabled[next]?.focus();
    }
  });
  document.addEventListener("pointerdown", (event) => {
    if (event.target instanceof Node && !menu.contains(event.target)) close();
  });
  window.addEventListener("blur", () => close());
  window.addEventListener("resize", () => close());
  return close;
}
