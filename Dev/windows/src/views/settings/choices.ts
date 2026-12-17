import type { Choice } from "../controls/controls";

export const none = "none";

/** The offered values, plus the current one when it was set to something else. */
function options(values: readonly number[], current: number | null) {
  if (current === null || values.includes(current)) return values;
  return [...values, current].sort((a, b) => a - b);
}

export function choices(values: readonly number[], current: number | null, label: (value: number) => string, noneLabel: string): Choice[] {
  return [...options(values, current).map((v) => ({ value: String(v), label: label(v) })), { value: none, label: noneLabel }];
}

export function chosen(value: string): number | null {
  return value === none ? null : Number(value);
}
