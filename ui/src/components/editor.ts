import type { Action, EditorState } from "../api";
import { element } from "../dom";

export function mountEditor(dispatch: (action: Action) => void, labels: Record<string, string>) {
  const view = element("editor-view");
  const input = element<HTMLTextAreaElement>("draft");
  const copy = element<HTMLButtonElement>("copy");
  const copyIcon = element("copy-icon");
  const copyCheck = element("copy-check");
  const undo = element<HTMLButtonElement>("undo");
  const correct = element<HTMLButtonElement>("correct");
  const correctLabel = element("correct-label");
  const skeleton = element("correction-skeleton");
  const measurement = element("draft-measurement");
  const lines = element("correction-lines");
  const status = element("editor-status");
  const wordCount = element("word-count");
  let copyConfirmation: number | undefined;

  function showCopyConfirmation(copied: boolean) {
    copy.toggleAttribute("data-copied", copied);
    copyIcon.hidden = copied;
    copyCheck.hidden = !copied;
  }

  input.addEventListener("input", () => dispatch({ type: "edit", text: input.value }));
  copy.addEventListener("mousedown", (event) => {
    if (document.activeElement === input) event.preventDefault();
  });
  copy.addEventListener("click", () => dispatch({ type: "copy" }));
  undo.addEventListener("click", () => dispatch({ type: "undo" }));
  correct.addEventListener("click", () => dispatch({ type: "correct" }));

  function drawSkeleton() {
    if (skeleton.hidden || view.hidden) return;

    const style = getComputedStyle(input);
    // Measure with the textarea's available width, including any space taken by its scrollbar.
    Object.assign(measurement.style, {
      width: `${input.getBoundingClientRect().width - (input.offsetWidth - input.clientWidth)}px`,
      padding: style.padding,
      font: style.font,
      letterSpacing: style.letterSpacing,
      tabSize: style.tabSize,
      whiteSpace: style.whiteSpace,
      overflowWrap: style.overflowWrap,
      wordBreak: style.wordBreak,
      textAlign: style.textAlign,
      direction: style.direction,
    });
    measurement.textContent = input.value;

    const range = document.createRange();
    range.selectNodeContents(measurement);
    const viewport = skeleton.getBoundingClientRect();
    const lineBounds = new Map<number, { left: number; right: number; height: number }>();
    Array.from(range.getClientRects()).forEach((rect) => {
      const top = rect.top - viewport.top - input.scrollTop;
      if (rect.width === 0 || top + rect.height <= 0 || top >= viewport.height) return;

      const bounds = lineBounds.get(top);
      lineBounds.set(top, {
        left: Math.min(bounds?.left ?? rect.left, rect.left),
        right: Math.max(bounds?.right ?? rect.right, rect.right),
        height: rect.height,
      });
    });
    lines.replaceChildren(...Array.from(lineBounds, ([top, { left, right, height }]) => {
      const bar = document.createElement("div");
      bar.className = "skeleton absolute transition-none";
      Object.assign(bar.style, {
        top: `${top}px`,
        left: `${left - viewport.left - input.scrollLeft}px`,
        width: `${right - left}px`,
        height: `${height}px`,
      });
      return bar;
    }));
  }

  input.addEventListener("scroll", drawSkeleton);
  new ResizeObserver(drawSkeleton).observe(input);
  document.fonts.addEventListener("loadingdone", drawSkeleton);

  function render(state: EditorState, text: string | null, visible: boolean, focus: boolean) {
    view.hidden = !visible;
    if (text !== null && input.value !== text) input.value = text;
    input.readOnly = state.correcting;
    input.inert = state.correcting;
    skeleton.hidden = !state.correcting || !visible;
    if (skeleton.hidden) {
      measurement.textContent = "";
      lines.replaceChildren();
    } else {
      drawSkeleton();
    }
    correct.disabled = !state.canCorrect;
    correctLabel.textContent = labels[state.correcting ? "correcting-action" : "correct-action"];
    copy.disabled = !state.canCopy;
    window.clearTimeout(copyConfirmation);
    showCopyConfirmation(visible && state.copySucceeded);
    if (visible && state.copySucceeded) {
      copyConfirmation = window.setTimeout(() => showCopyConfirmation(false), 2200);
    }
    undo.hidden = !state.canUndo;
    if (status.textContent !== state.status) status.textContent = state.status;
    wordCount.textContent = state.wordCount;
    if (visible && focus) input.focus({ preventScroll: true });
  }

  return { input, copy, correct, undo, render, showError: (message: string) => {
    status.textContent = message;
  } };
}
