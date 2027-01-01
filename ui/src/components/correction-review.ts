import type { Action, CorrectionSegment } from "../api";
import { element } from "../dom";

export function mountCorrectionReview(
  draft: HTMLElement,
  readText: () => string,
  revertSegment: (action: Extract<Action, { type: "revertCorrectionSegment" }>) => void,
  labels: Record<string, string>,
) {
  const detail = element("correction-detail");
  const before = element("correction-before");
  const after = element("correction-after");
  const revert = element("correction-revert");
  const changes = new Map<string, CorrectionSegment>();
  const touched = new Set<string>();
  let anchor: HTMLElement | null = null;
  let closeTimer: number | undefined;
  let nextMarkerId = 0;

  function removeMarker(marker: HTMLElement) {
    // Keep the text node in place so the webview can maintain the caret.
    ["data-correction", "data-deletion", "tabindex", "role", "aria-label",
      "aria-haspopup", "aria-controls", "aria-expanded"].forEach((name) => marker.removeAttribute(name));
  }

  function close() {
    window.clearTimeout(closeTimer);
    anchor?.setAttribute("aria-expanded", "false");
    anchor = null;
    detail.hidden = true;
  }

  function position() {
    if (!anchor) return;
    const margin = 12;
    const rect = anchor.getBoundingClientRect();
    const lower = rect.bottom + 8;
    const top = lower + detail.offsetHeight <= innerHeight - margin
      ? lower : rect.top - detail.offsetHeight - 8;
    detail.style.top = Math.max(margin, Math.min(top, innerHeight - detail.offsetHeight - margin)) + "px";
    detail.style.left = Math.max(margin, Math.min(rect.left, innerWidth - detail.offsetWidth - margin)) + "px";
  }

  function open(marker: HTMLElement) {
    const change = changes.get(marker.dataset.correction!);
    if (!change || !draft.isContentEditable) return;
    close();
    anchor = marker;
    detail.dataset.kind = !change.before ? "addition" : !change.after ? "deletion" : "replacement";
    before.textContent = change.before || labels["correction-no-text"];
    after.textContent = change.after || labels["correction-no-text"];
    marker.setAttribute("aria-expanded", "true");
    detail.hidden = false;
    position();
  }

  function scheduleClose() {
    window.clearTimeout(closeTimer);
    closeTimer = window.setTimeout(() => {
      if (!detail.contains(document.activeElement) && anchor !== document.activeElement) close();
    }, 180);
  }

  function markerAt(target: EventTarget | null) {
    return target instanceof Element ? target.closest<HTMLElement>("[data-correction]") : null;
  }

  draft.addEventListener("pointerover", (event) => {
    const marker = markerAt(event.target);
    if (marker && event.pointerType === "mouse" && marker !== anchor) open(marker);
  });
  draft.addEventListener("pointerout", (event) => {
    if (anchor && markerAt(event.target) === anchor && markerAt(event.relatedTarget) !== anchor) scheduleClose();
  });
  draft.addEventListener("click", (event) => {
    const marker = markerAt(event.target);
    if (marker) open(marker);
  });
  draft.addEventListener("keydown", (event) => {
    const marker = markerAt(event.target);
    if (marker && !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey &&
        (event.key === "Enter" || event.key === " ")) {
      event.preventDefault();
      open(marker);
      if (!detail.hidden) revert.focus();
    }
  });
  detail.addEventListener("pointerenter", () => window.clearTimeout(closeTimer));
  detail.addEventListener("pointerleave", scheduleClose);
  detail.addEventListener("focusout", scheduleClose);
  document.addEventListener("pointerdown", (event) => {
    if (anchor && event.target instanceof Node &&
        !anchor.contains(event.target) && !detail.contains(event.target)) close();
  });
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || !anchor || event.defaultPrevented) return;
    const marker = anchor;
    close();
    event.preventDefault();
    marker.focus({ preventScroll: true });
  });
  window.addEventListener("resize", position);
  draft.addEventListener("scroll", position);

  revert.addEventListener("click", () => {
    if (!anchor) return;
    const marker = anchor;
    const id = marker.dataset.correction!;
    const change = changes.get(id);
    if (!change) return;
    const expectedText = readText();
    const restored = document.createTextNode(change.before);
    marker.replaceWith(restored);
    if (draft.lastChild === restored && (restored.data || restored.previousSibling?.textContent)?.endsWith("\n")) {
      draft.append(document.createElement("br"));
    }
    changes.delete(id);
    close();
    draft.focus({ preventScroll: true });
    getSelection()?.collapse(restored, restored.length);
    revertSegment({ type: "revertCorrectionSegment", expectedText, text: readText() });
  });

  draft.addEventListener("beforeinput", (event) => {
    touched.clear();
    close();
    if (event.inputType === "historyUndo" || event.inputType === "historyRedo") return;
    const targets = event.getTargetRanges();
    const selection = getSelection();
    const ranges = targets.map((target) => {
      const range = document.createRange();
      range.setStart(target.startContainer, target.startOffset);
      range.setEnd(target.endContainer, target.endOffset);
      return range;
    });
    if (!ranges.length && selection?.rangeCount) ranges.push(selection.getRangeAt(0));
    draft.querySelectorAll<HTMLElement>("[data-correction]").forEach((marker) => {
      if (ranges.some((range) => range.collapsed
        ? marker.contains(range.startContainer) : range.intersectsNode(marker))) {
        touched.add(marker.dataset.correction!);
      }
    });
  });
  draft.addEventListener("input", () => {
    const remaining = new Set<string>();
    draft.querySelectorAll<HTMLElement>("[data-correction]").forEach((marker) => {
      const id = marker.dataset.correction!;
      if (!touched.has(id) && changes.get(id)?.after === marker.textContent && !remaining.has(id)) {
        remaining.add(id);
      } else {
        removeMarker(marker);
      }
    });
    changes.forEach((_, id) => {
      if (!remaining.has(id)) changes.delete(id);
    });
    touched.clear();
  });

  return (text: string, diff: CorrectionSegment[] | null, preserveText: boolean) => {
    close();
    changes.clear();
    touched.clear();
    if (preserveText) {
      draft.querySelectorAll<HTMLElement>("[data-correction]").forEach(removeMarker);
    } else if (!diff) {
      draft.textContent = text;
    } else {
      const fragment = document.createDocumentFragment();
      diff.forEach((change) => {
        if (change.before === change.after) {
          fragment.append(change.after);
          return;
        }
        const id = String(nextMarkerId++);
        const marker = document.createElement("span");
        changes.set(id, change);
        marker.dataset.correction = id;
        marker.textContent = change.after;
        marker.tabIndex = 0;
        marker.setAttribute("role", "button");
        marker.setAttribute("aria-haspopup", "dialog");
        marker.setAttribute("aria-controls", detail.id);
        marker.setAttribute("aria-expanded", "false");
        if (!change.after) {
          marker.dataset.deletion = "";
          marker.setAttribute("aria-label", labels["correction-deletion"] + " " + change.before);
        }
        fragment.append(marker);
      });
      draft.replaceChildren(fragment);
    }
    // A final BR keeps the last raw line break available when typing at the end.
    if (!preserveText && text.endsWith("\n")) draft.append(document.createElement("br"));
  };
}
