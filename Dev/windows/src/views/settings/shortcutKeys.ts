// The host owns which keys a shortcut may use and what the defaults are; these tables stand in
// until it sends them, so that switch touches only this file.

import type { KeyboardEvent } from "react";
import type { ShortcutKey, ShortcutPreferences } from "../../bindings";

export const defaultWindowsShortcuts: ShortcutPreferences = {
  toggleWindow: { vk: 0x4c, ctrl: true, alt: true, shift: false, win: false },
  captureScreenshot: { vk: 0x41, ctrl: true, alt: true, shift: false, win: false },
};

export function formatShortcut(key: ShortcutKey | null): string {
  if (!key) return "Not set";
  const parts: string[] = [];
  if (key.ctrl) parts.push("Ctrl");
  if (key.alt) parts.push("Alt");
  if (key.shift) parts.push("Shift");
  if (key.win) parts.push("Win");
  parts.push(vkToLabel(key.vk) ?? `Key(${key.vk})`);
  return parts.join("+");
}

const special: Readonly<Record<number, string>> = {
  0x20: "Space",
  0xba: ";",
  0xbb: "=",
  0xbc: ",",
  0xbd: "-",
  0xbe: ".",
  0xbf: "/",
  0xc0: "`",
  0xdb: "[",
  0xdc: "\\",
  0xdd: "]",
  0xde: "'",
};

function vkToLabel(vk: number): string | null {
  if ((vk >= 0x30 && vk <= 0x39) || (vk >= 0x41 && vk <= 0x5a)) return String.fromCharCode(vk);
  if (vk >= 0x70 && vk <= 0x7b) return `F${vk - 0x6f}`;
  return special[vk] ?? null;
}

/**
 * The shortcut a key press makes, or `null` for a press that cannot be one (a lone modifier, or a
 * key without Ctrl, Alt or Win). `keyCode` is deprecated but is the Windows virtual-key code the host takes.
 */
export function eventToShortcut(e: KeyboardEvent<HTMLButtonElement>): ShortcutKey | null {
  const vk = e.keyCode;
  if (vkToLabel(vk) === null) return null;
  if (!e.ctrlKey && !e.altKey && !e.metaKey) return null;
  return { vk, ctrl: e.ctrlKey, alt: e.altKey, shift: e.shiftKey, win: e.metaKey };
}
