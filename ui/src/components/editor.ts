import type { Action, CorrectionSegment, EditorState } from "../api";
import { element } from "../dom";
import { mountCorrectionReview } from "./correction-review";
import { mountCorrectionSkeleton } from "./correction-skeleton";

function readDraftText(root: Node): string {
  let text = "";
  let previousWasBlock = false;
  let previousWasBreak = false;
  let hasVisibleNode = false;
  root.childNodes.forEach((node) => {
    const block = node instanceof HTMLDivElement || node instanceof HTMLParagraphElement;
    // Both webviews use a trailing BR to keep an empty line editable.
    const value = node instanceof Text ? node.data :
      node instanceof HTMLBRElement ? (node.nextSibling ? "\n" : "") : readDraftText(node);
    if (!block && !value) return;
    if (hasVisibleNode && (block || previousWasBlock) && !previousWasBreak) text += "\n";
    text += value;
    previousWasBlock = block;
    previousWasBreak = node instanceof HTMLBRElement;
    hasVisibleNode = true;
  });
  return text;
}

export function mountEditor(dispatch: (action: Action) => void, labels: Record<string, string>) {
  const view = element("editor-view");
  const input = element("draft");
  const copy = element<HTMLButtonElement>("copy");
  const undo = element<HTMLButtonElement>("undo");
  const correct = element<HTMLButtonElement>("correct");
  const correctLabel = element("correct-label");
  const readText = (root: Node = input) => readDraftText(root);
  const renderSkeleton = mountCorrectionSkeleton(input, readText);
  const renderReview = mountCorrectionReview(input, readText, (action) => {
    input.toggleAttribute("data-empty", !action.text);
    dispatch(action);
  }, labels);
  const status = element("editor-status");
  const wordCount = element("word-count");
  let copyConfirmation: number | undefined;

  input.addEventListener("keydown", (event) => {
    if (!input.isContentEditable || !event.ctrlKey || event.altKey || event.metaKey ||
        event.isComposing || event.key.toLowerCase() !== "z") return;
    // The embedded GTK webview does not bind Ctrl+Z to its editing history.
    event.preventDefault();
    document.execCommand(event.shiftKey ? "redo" : "undo");
  });
  input.addEventListener("beforeinput", (event) => {
    if (event.inputType !== "insertLineBreak" || event.isComposing || !event.cancelable) return;
    event.preventDefault();
    document.execCommand("insertParagraph");
  });
  input.addEventListener("input", () => {
    const text = readText();
    input.toggleAttribute("data-empty", !text);
    dispatch({ type: "edit", text });
  });
  copy.addEventListener("mousedown", (event) => {
    if (document.activeElement === input) event.preventDefault();
  });
  copy.addEventListener("click", () => dispatch({ type: "copy" }));
  undo.addEventListener("click", () => dispatch({ type: "undo" }));
  correct.addEventListener("click", () => dispatch({ type: "correct" }));

  function render(
    state: EditorState, text: string | null, diff: CorrectionSegment[] | null,
    visible: boolean, focus: boolean,
  ) {
    view.hidden = !visible;
    const editable = state.correcting ? "false" : "plaintext-only";
    if (input.contentEditable !== editable) input.contentEditable = editable;
    if (text !== null) {
      renderReview(text, diff, state.correcting && readText() === text);
      input.toggleAttribute("data-empty", !text);
    }
    input.inert = state.correcting;
    renderSkeleton(visible && state.correcting);
    correct.disabled = !state.canCorrect;
    correctLabel.textContent = labels[state.correcting ? "correcting-action" : "correct-action"];
    copy.disabled = !state.canCopy;
    window.clearTimeout(copyConfirmation);
    const copied = visible && state.copySucceeded;
    copy.toggleAttribute("data-copied", copied);
    if (copied) {
      const duration = Number(getComputedStyle(copy).getPropertyValue("--copy-confirmation-ms"));
      copyConfirmation = window.setTimeout(() => copy.removeAttribute("data-copied"), duration);
    }
    undo.hidden = !state.canUndo;
    if (status.textContent !== state.status) status.textContent = state.status;
    wordCount.textContent = state.wordCount;
    if (visible && focus) input.focus({ preventScroll: true });
  }

  return { input, readText, copy, correct, render, showError: (message: string) => {
    status.textContent = message;
  } };
}
