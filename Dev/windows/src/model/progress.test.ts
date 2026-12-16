import { describe, expect, it } from "vitest";
import { advance, fraction, type FileProgress, secondsLeft, startProgress } from "./progress";

describe("FileProgress", () => {
  it("measures the time left from what moved since the first event", () => {
    const start = startProgress(100, 1000, 0);
    const cases: [string, FileProgress, number | null][] = [
      ["nothing measured yet", start, null],
      ["under a second", advance(start, 500, 1000, 900), null],
      ["nothing moved", advance(start, 100, 1000, 5000), null],
      ["100 bytes a second", advance(start, 500, 1000, 4000), 5],
      ["started over", advance(advance(start, 500, 1000, 4000), 50, 1000, 5000), null],
    ];
    for (const [name, progress, left] of cases) expect(secondsLeft(progress), name).toBe(left);
  });

  it("gives a fraction that never passes the whole", () => {
    const cases: [number, number, number][] = [
      [0, 0, 0],
      [250, 1000, 0.25],
      [1200, 1000, 1],
    ];
    for (const [done, size, value] of cases) expect(fraction(startProgress(done, size, 0)), `${done}/${size}`).toBe(value);
  });
});
