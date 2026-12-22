export function element<T extends HTMLElement = HTMLElement>(id: string): T {
  const node = document.getElementById(id);
  if (!node) throw new Error("Missing UI element: " + id);
  return node as T;
}

export function mountLabels(labels: Record<string, string>): void {
  for (const [binding, attribute] of [
    ["label", null],
    ["aria-label", "aria-label"],
    ["placeholder", "placeholder"],
    ["title", "title"],
  ] as const) {
    document.querySelectorAll<HTMLElement>("[data-" + binding + "]").forEach((node) => {
      const key = node.getAttribute("data-" + binding)!;
      if (attribute) node.setAttribute(attribute, labels[key]);
      else node.textContent = labels[key];
    });
  }
}
