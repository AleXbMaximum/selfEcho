import { describe, expect, it } from "vitest";
import { carried, clicked, type Modifiers, noSelection, type Selection, within } from "./selection";

const order = ["a", "b", "c", "d", "e"];
const plain: Modifiers = { toggle: false, range: false };
const ctrl: Modifiers = { toggle: true, range: false };
const shift: Modifiers = { toggle: false, range: true };
const ctrlShift: Modifiers = { toggle: true, range: true };

function after(clicks: [string, Modifiers][]): Selection {
  return clicks.reduce((selection, [id, modifiers]) => clicked(selection, id, modifiers, order), noSelection);
}

describe("selection", () => {
  it("builds a selection from clicks, and says what a drag from a message carries", () => {
    const cases: { name: string; clicks: [string, Modifiers][]; ids: string[]; dragFrom: string; carries: string[] }[] = [
      { name: "a plain click chooses nothing, and a drag takes that message", clicks: [["b", plain]], ids: [], dragFrom: "b", carries: ["b"] },
      { name: "Ctrl+click adds", clicks: [["b", ctrl], ["d", ctrl]], ids: ["b", "d"], dragFrom: "d", carries: ["b", "d"] },
      { name: "Ctrl+click again removes", clicks: [["b", ctrl], ["d", ctrl], ["b", ctrl]], ids: ["d"], dragFrom: "d", carries: ["d"] },
      { name: "Shift+click takes the run from the anchor", clicks: [["b", plain], ["d", shift]], ids: ["b", "c", "d"], dragFrom: "c", carries: ["b", "c", "d"] },
      { name: "a run upwards is the same run", clicks: [["d", ctrl], ["b", shift]], ids: ["b", "c", "d"], dragFrom: "b", carries: ["b", "c", "d"] },
      { name: "a second Shift+click moves the run's far end, not its anchor", clicks: [["b", plain], ["e", shift], ["c", shift]], ids: ["b", "c"], dragFrom: "b", carries: ["b", "c"] },
      { name: "Ctrl+Shift adds the run to what is chosen", clicks: [["a", ctrl], ["c", ctrl], ["e", ctrlShift]], ids: ["a", "c", "d", "e"], dragFrom: "a", carries: ["a", "c", "d", "e"] },
      { name: "Shift+click without an anchor chooses that one", clicks: [["c", shift]], ids: ["c"], dragFrom: "c", carries: ["c"] },
      { name: "a plain click clears the selection", clicks: [["b", ctrl], ["c", ctrl], ["a", plain]], ids: [], dragFrom: "b", carries: ["b"] },
      { name: "a drag from outside the selection takes only that message", clicks: [["b", ctrl], ["c", ctrl]], ids: ["b", "c"], dragFrom: "e", carries: ["e"] },
    ];
    for (const { name, clicks, ids, dragFrom, carries } of cases) {
      const selection = after(clicks);
      expect([...selection.ids].sort(), name).toEqual(ids);
      expect(carried(selection, dragFrom, order), name).toEqual(carries);
    }
  });

  it("forgets messages that are no longer shown, and keeps itself when nothing left", () => {
    const selection = after([["b", ctrl], ["d", ctrl]]);
    const shown = within(selection, ["a", "b", "c"]);
    expect([...shown.ids]).toEqual(["b"]);
    expect(shown.anchor).toBeNull();
    expect(within(selection, order)).toBe(selection);
  });
});
