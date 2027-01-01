import { element } from "../dom";

export function mountCorrectionSkeleton(input: HTMLElement, readText: () => string) {
  const skeleton = element("correction-skeleton");
  const measurement = element("draft-measurement");
  const lines = element("correction-lines");

  function drawSkeleton() {
    if (skeleton.hidden) return;

    const style = getComputedStyle(input);
    // Measure with the draft's available width, including any space taken by its scrollbar.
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
    measurement.textContent = readText();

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

  return (visible: boolean) => {
    skeleton.hidden = !visible;
    if (visible) {
      drawSkeleton();
    } else {
      measurement.textContent = "";
      lines.replaceChildren();
    }
  };
}
