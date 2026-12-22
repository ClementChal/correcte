import type { ModelState } from "../api";
import { element } from "../dom";

export function mountModelSetup(retryDownload: () => void, language: string) {
  const view = element("setup-view");
  const ghost = element("setup-ghost");
  const progress = element("model-progress");
  const progressBar = element<HTMLProgressElement>("progress-bar");
  const percent = element("progress-percent");
  const status = element("setup-status");
  const retry = element<HTMLButtonElement>("retry");
  const percentage = new Intl.NumberFormat(language, { style: "percent" });

  retry.addEventListener("click", retryDownload);

  return (state: ModelState | null, focus: boolean) => {
    view.hidden = !state;
    if (!state) return;
    progress.hidden = state.progress === null;
    ghost.toggleAttribute("data-float", state.progress !== null);
    if (state.progress !== null) {
      progressBar.value = state.progress;
      percent.textContent = percentage.format(state.progress);
    }
    if (status.textContent !== state.status) status.textContent = state.status;
    status.classList.toggle("text-error", state.error);
    status.classList.toggle("text-muted", !state.error);
    retry.hidden = !state.error;
    if (focus) (state.error ? retry : view).focus({ preventScroll: true });
  };
}
