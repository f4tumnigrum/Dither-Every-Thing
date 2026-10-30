const order = ["sidebar", "main", "titlebar"] as const;

const focusable =
  'button:not([disabled]), a[href], input:not([disabled]), textarea:not([disabled]), select:not([disabled]), [tabindex]:not([tabindex="-1"])';

function visible(element: HTMLElement): boolean {
  return element.closest("[inert]") === null && element.getClientRects().length > 0;
}

export function moveFocus(root: HTMLElement, step: 1 | -1): void {
  const regions = order.flatMap((name) => {
    const found = [...root.querySelectorAll<HTMLElement>(`[data-region="${name}"]`)].find(visible);
    return found === undefined ? [] : [{ name, element: found }];
  });
  if (regions.length === 0) {
    return;
  }
  const active = document.activeElement?.closest<HTMLElement>("[data-region]")?.dataset["region"];
  const current = regions.findIndex((region) => region.name === active);
  const index =
    current === -1 ? (step === 1 ? 0 : regions.length - 1) : (current + step + regions.length) % regions.length;
  const target = regions[index]?.element;
  (target?.querySelector<HTMLElement>(focusable) ?? target)?.focus();
}
