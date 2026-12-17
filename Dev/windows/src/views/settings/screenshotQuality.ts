// The host owns the JPEG presets and the quality range; these stand in until it sends them, so
// that switch touches only this file.

import type { ScreenshotPreset } from "../../bindings";

export const minQuality = 60;
export const maxQuality = 100;

/** The quality a preset stands for; a custom one keeps what is set. */
export function presetQuality(preset: ScreenshotPreset, current: number): number {
  switch (preset) {
    case "high":
      return 92;
    case "balanced":
      return 80;
    case "compact":
      return 65;
    default:
      return current;
  }
}
