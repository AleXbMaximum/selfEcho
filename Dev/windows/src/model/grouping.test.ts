import { describe, expect, it } from "vitest";
import type { Message } from "../bindings";
import { returnKey, type ReturnKeyAction } from "./composerKeys";
import { sections } from "./grouping";
import { message, utc } from "./testMessages";

const minutesInDay = 24 * 60;

describe("sections", () => {
  const cases: { name: string; messages: Message[]; days: string[][][] }[] = [
    { name: "nothing", messages: [], days: [] },
    {
      name: "one sender in a row is one group",
      messages: [message("a", 0), message("b", 1), message("c", 2)],
      days: [[["a", "b", "c"]]],
    },
    {
      name: "another sender starts a group, and so does the first again",
      messages: [message("a", 0), message("b", 1, { from: "mac" }), message("c", 2)],
      days: [[["a"], ["b"], ["c"]]],
    },
    {
      name: "a long pause starts a group",
      messages: [message("a", 0), message("b", 11)],
      days: [[["a"], ["b"]]],
    },
    {
      name: "a pause just under ten minutes does not",
      messages: [message("a", 0), message("b", 9.99)],
      days: [[["a", "b"]]],
    },
    {
      name: "a direct message starts a group, and so does one to another device",
      messages: [message("a", 0), message("b", 1, { to: "mac" }), message("c", 2, { to: "mac" }), message("d", 3, { to: "phone" })],
      days: [[["a"], ["b", "c"], ["d"]]],
    },
    {
      name: "a new day starts a section",
      messages: [message("a", 0), message("b", minutesInDay + 1)],
      days: [[["a"]], [["b"]]],
    },
  ];

  it("groups by sender, recipient and day", () => {
    for (const testCase of cases) {
      const days = sections(testCase.messages, utc).map((s) => s.groups.map((g) => g.messages.map((m) => m.id)));
      expect(days, testCase.name).toEqual(testCase.days);
    }
  });
});

describe("returnKey", () => {
  it("sends, starts a line, or leaves Enter to the input method", () => {
    const cases: { shift: boolean; composing: boolean; action: ReturnKeyAction }[] = [
      { shift: false, composing: false, action: "send" },
      { shift: true, composing: false, action: "newLine" },
      { shift: false, composing: true, action: "leaveToInputMethod" },
      { shift: true, composing: true, action: "leaveToInputMethod" },
    ];
    for (const item of cases) {
      expect(returnKey(item.shift, item.composing), `shift ${item.shift}, composing ${item.composing}`).toBe(item.action);
    }
  });
});
