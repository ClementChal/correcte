import type { Action, EditorState } from "../api";
import { element } from "../dom";

export function mountEditor(dispatch: (action: Action) => void, labels: Record<string, string>) {
  const view = element("editor-view");
  const input = element<HTMLTextAreaElement>("draft");
  const copy = element<HTMLButtonElement>("copy");
  const undo = element<HTMLButtonElement>("undo");
  const correct = element<HTMLButtonElement>("correct");
  const correctLabel = element("correct-label");
  const ghost = element("correction-ghost");
  const status = element("editor-status");
  const wordCount = element("word-count");

  input.addEventListener("input", () => dispatch({ type: "edit", text: input.value }));
  copy.addEventListener("mousedown", (event) => {
    if (document.activeElement === input) event.preventDefault();
  });
  copy.addEventListener("click", () => dispatch({ type: "copy" }));
  undo.addEventListener("click", () => dispatch({ type: "undo" }));
  correct.addEventListener("click", () => dispatch({ type: "correct" }));

  function render(state: EditorState, text: string | null, visible: boolean, focus: boolean) {
    view.hidden = !visible;
    if (text !== null && input.value !== text) input.value = text;
    input.readOnly = state.correcting;
    input.inert = state.correcting;
    ghost.hidden = !state.correcting;
    correct.disabled = !state.canCorrect;
    correctLabel.textContent = labels[state.correcting ? "correcting-action" : "correct-action"];
    copy.disabled = !state.canCopy;
    undo.hidden = !state.canUndo;
    if (status.textContent !== state.status) status.textContent = state.status;
    wordCount.textContent = state.wordCount;
    if (visible && focus) input.focus({ preventScroll: true });
  }

  return { input, copy, correct, undo, render, showError: (message: string) => {
    status.textContent = message;
  } };
}
