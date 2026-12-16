import { describe, expect, it } from "vitest";
import type { FileCard, Here } from "../bindings";
import { actionShortTitle, actionTitle, type FileAction, fileAction, fileListing, fileStatus } from "./fileWording";
import { advance, startProgress } from "./progress";
import { card, utc } from "./testMessages";

const now = Date.UTC(2025, 11, 6, 15);
const dayMs = 24 * 3_600_000;

describe("fileAction", () => {
  it("offers one action for each place a file can be", () => {
    const cases: [Here, FileAction][] = [
      [{ kind: "yes", path: "C:\\selfEcho\\a.pdf" }, { kind: "show", path: "C:\\selfEcho\\a.pdf" }],
      [{ kind: "arriving", done: 10 }, { kind: "stop" }],
      [{ kind: "waiting" }, { kind: "stop" }],
      [{ kind: "removed", deletesAtMs: now }, { kind: "putBack" }],
      [{ kind: "notSaved" }, { kind: "get" }],
      [{ kind: "cleaned", atMs: now }, { kind: "get" }],
      [{ kind: "gone" }, { kind: "get" }],
    ];
    for (const [here, action] of cases) expect(fileAction(here), here.kind).toEqual(action);
  });

  it("names the file manager of the host", () => {
    const show: FileAction = { kind: "show", path: "x" };
    expect(actionTitle(show, "windows")).toBe("Show in Explorer");
    expect(actionTitle(show, "mac")).toBe("Show in Finder");
    expect(actionShortTitle(show, "windows")).toBe("Show");
    expect(actionShortTitle({ kind: "putBack" }, "windows")).toBe("Put back");
  });
});

describe("fileStatus", () => {
  const sweep = (here: Here, options: Partial<FileCard> = {}) => card(here, { size: 312_000_000, ...options });
  const measured = advance(startProgress(200_000_000, 312_000_000, now), 250_000_000, 312_000_000, now + 10_000);

  it("says the size and where the file is", () => {
    const cases: [string, FileCard, string[], ReturnType<typeof startProgress> | undefined, string][] = [
      ["here", sweep({ kind: "yes", path: "x" }), [], undefined, "312 MB"],
      ["arriving, nothing measured", sweep({ kind: "arriving", done: 218_000_000 }), [], undefined, "218 of 312 MB"],
      ["arriving, measured for ten seconds", sweep({ kind: "arriving", done: 0 }), [], measured, "250 of 312 MB, 13 s left"],
      ["waiting, a holder is connected", sweep({ kind: "waiting" }, { canGet: true }), ["Mac"], undefined, "312 MB, starting soon"],
      ["waiting, nobody known to have it", sweep({ kind: "waiting" }), [], undefined, "312 MB, waiting for a device that has it"],
      ["waiting for holders", sweep({ kind: "waiting" }), ["iPhone", "Mac"], undefined, "312 MB, arrives when iPhone or Mac is online"],
      ["not saved", sweep({ kind: "notSaved" }), [], undefined, "312 MB, not saved here"],
      ["removed", sweep({ kind: "removed", deletesAtMs: now + 3 * dayMs }), [], undefined, "312 MB, removed here. Can be put back until Dec 9"],
      ["cleaned", sweep({ kind: "cleaned", atMs: now - 14 * dayMs }), [], undefined, "312 MB, cleaned up here on Nov 22"],
      ["gone", sweep({ kind: "gone" }), [], undefined, "312 MB, moved or deleted here"],
    ];
    for (const [name, file, holders, progress, text] of cases) {
      expect(fileStatus(file, progress, holders, now, utc), name).toBe(text);
    }
  });
});

describe("fileListing", () => {
  const fig = (here: Here) => card(here, { size: 1_400_000 });

  it("says who sent it and where it is", () => {
    const cases: [string, Here, string[], boolean, string][] = [
      ["only here", { kind: "yes", path: "x" }, [], false, "1.4 MB from Mac. Only here"],
      ["also elsewhere, kept", { kind: "yes", path: "x" }, ["iPhone", "Mac"], true, "1.4 MB from Mac. Also on iPhone and Mac, kept"],
      ["arriving", { kind: "arriving", done: 0 }, [], false, "1.4 MB from Mac. Arriving now"],
      ["waiting", { kind: "waiting" }, [], false, "1.4 MB from Mac. Waiting to arrive"],
      ["not saved", { kind: "notSaved" }, [], false, "1.4 MB from Mac. Not saved here"],
      ["not saved, elsewhere", { kind: "notSaved" }, ["Mac"], false, "1.4 MB from Mac. Not saved here, on Mac"],
      ["removed", { kind: "removed", deletesAtMs: now + 3 * dayMs }, [], false, "1.4 MB from Mac. Removed here, can be put back until Dec 9"],
      ["cleaned, still elsewhere", { kind: "cleaned", atMs: now - 14 * dayMs }, ["Mac"], false, "1.4 MB from Mac. Cleaned up here on Nov 22, still on Mac"],
      ["gone", { kind: "gone" }, [], false, "1.4 MB from Mac. Moved or deleted here"],
    ];
    for (const [name, here, holders, kept, text] of cases) {
      expect(fileListing(fig(here), "Mac", kept, holders, now, utc), name).toBe(text);
    }
  });
});
