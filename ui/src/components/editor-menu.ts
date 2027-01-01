import { readClipboard, writeClipboard } from "../api";
import { element } from "../dom";

export function mountEditorMenu(
  input: HTMLElement,
  readText: (root?: Node) => string,
  revision: () => number,
  showError: (message: string) => void,
) {
  const menu = element("editor-menu");
  const items = [...menu.querySelectorAll<HTMLButtonElement>("button")];
  let menuDraft: { revision: number; text: string; range: Range | null } | null = null;

  function selectionInDraft() {
    const selection = getSelection();
    const range = selection?.rangeCount ? selection.getRangeAt(0) : null;
    return range && input.contains(range.commonAncestorContainer) ? range : null;
  }

  function editSelection(inputType: string, command: string, text?: string) {
    // Webviews may fire only input when an edit comes from the custom menu.
    if (input.dispatchEvent(new InputEvent("beforeinput", { inputType, bubbles: true, cancelable: true }))) {
      document.execCommand(command, false, text);
    }
  }

  function close(focus = false) {
    if (menu.hidden) return false;
    menu.hidden = true;
    const saved = menuDraft;
    menuDraft = null;
    if (!focus || !saved || !input.isContentEditable ||
        saved.revision !== revision() || saved.text !== readText()) return false;
    input.focus({ preventScroll: true });
    if (saved.range) {
      const selection = getSelection();
      selection?.removeAllRanges();
      selection?.addRange(saved.range);
    }
    return true;
  }

  function open(x: number, y: number) {
    if (!input.isContentEditable) return;
    const range = selectionInDraft();
    const selection = range && !range.collapsed;
    const text = readText();
    menuDraft = { revision: revision(), text, range: range?.cloneRange() ?? null };
    items.forEach((item) => {
      const action = item.dataset.edit;
      item.disabled = (action === "cut" || action === "copy") && !selection ||
        action === "selectAll" && !text;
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
    if (!close(true)) return;
    const range = selectionInDraft();
    const startNode = range?.startContainer;
    const endNode = range?.endContainer;
    const startOffset = range?.startOffset;
    const endOffset = range?.endOffset;
    const selectedText = range ? readText(range.cloneContents()) : "";
    const value = readText();
    const activeRevision = revision();
    const action = item.dataset.edit;
    // Keep an asynchronous clipboard result tied to the selection that opened the action.
    const selectionIsCurrent = () => {
      const current = selectionInDraft();
      return revision() === activeRevision && input.isContentEditable && readText() === value &&
        current?.startContainer === startNode && current?.endContainer === endNode &&
        current?.startOffset === startOffset && current?.endOffset === endOffset;
    };
    try {
      if (action === "paste") {
        const text = await readClipboard();
        if (text !== null && selectionIsCurrent()) editSelection("insertFromPaste", "insertText", text);
      } else if (action === "cut" || action === "copy") {
        if (!range) return;
        await writeClipboard(selectedText);
        if (action === "cut" && selectionIsCurrent()) editSelection("deleteByCut", "delete");
      } else if (action === "selectAll") {
        getSelection()?.selectAllChildren(input);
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
