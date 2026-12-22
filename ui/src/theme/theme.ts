export function applyTheme(theme: "graphite" | "light" | "system"): void {
  const root = document.documentElement;
  if (theme !== "system") {
    root.dataset.theme = theme;
    return;
  }

  const preferredLight = matchMedia("(prefers-color-scheme: light)");
  const update = () => {
    root.dataset.theme = preferredLight.matches ? "light" : "graphite";
  };
  preferredLight.addEventListener("change", update);
  update();
}
