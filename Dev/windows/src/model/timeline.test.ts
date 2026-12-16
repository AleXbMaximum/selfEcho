import { describe, expect, it } from "vitest";
import type { Message } from "../bindings";
import { everyone, withDevice } from "./conversation";
import { imageMessage, message, textOf } from "./testMessages";
import { Timeline } from "./timeline";

/** One step of a scenario: a page read after event `asOf`, or an event with its number. */
type Step =
  | { kind: "beginRead" }
  | { kind: "newest"; messages: Message[]; asOf: number; hasOlder?: boolean }
  | { kind: "added"; messages: Message[]; number: number }
  | { kind: "changed"; messages: Message[]; number: number }
  | { kind: "expired"; ids: string[]; number: number }
  | { kind: "place"; message: Message; asOf: number };

const cases: { name: string; steps: Step[]; ids: string[]; texts: string[] }[] = [
  {
    name: "an event sent before the page was read does not undo the page",
    steps: [
      { kind: "beginRead" },
      { kind: "newest", messages: [message("a", 1, { text: "new" })], asOf: 5 },
      { kind: "changed", messages: [message("a", 1, { text: "old" })], number: 4 },
    ],
    ids: ["a"],
    texts: ["new"],
  },
  {
    name: "a change sent while the page was read wins over the page",
    steps: [
      { kind: "beginRead" },
      { kind: "changed", messages: [message("a", 1, { text: "newer" })], number: 6 },
      { kind: "newest", messages: [message("a", 1, { text: "page" })], asOf: 5 },
    ],
    ids: ["a"],
    texts: ["newer"],
  },
  {
    name: "a message expired while the page was read stays out",
    steps: [
      { kind: "beginRead" },
      { kind: "expired", ids: ["a"], number: 6 },
      { kind: "newest", messages: [message("a", 1), message("b", 2)], asOf: 5 },
    ],
    ids: ["b"],
    texts: ["hello"],
  },
  {
    name: "a message added while the page was read is kept after it",
    steps: [
      { kind: "beginRead" },
      { kind: "added", messages: [message("c", 3)], number: 6 },
      { kind: "newest", messages: [message("a", 1)], asOf: 5 },
    ],
    ids: ["a", "c"],
    texts: ["hello", "hello"],
  },
  {
    name: "the same message added twice appears once, in its newest state",
    steps: [
      { kind: "beginRead" },
      { kind: "newest", messages: [], asOf: 0 },
      { kind: "added", messages: [message("a", 1, { text: "first" })], number: 1 },
      { kind: "added", messages: [message("a", 1, { text: "second" })], number: 2 },
      { kind: "added", messages: [message("a", 1, { text: "stale" })], number: 1 },
    ],
    ids: ["a"],
    texts: ["second"],
  },
  {
    name: "a late message from a device that was away goes in by its time",
    steps: [
      { kind: "beginRead" },
      { kind: "newest", messages: [message("a", 1), message("c", 3)], asOf: 0 },
      { kind: "added", messages: [message("b", 2)], number: 1 },
    ],
    ids: ["a", "b", "c"],
    texts: ["hello", "hello", "hello"],
  },
  {
    name: "a message older than the loaded pages waits for paging",
    steps: [
      { kind: "beginRead" },
      { kind: "newest", messages: [message("b", 5)], asOf: 0, hasOlder: true },
      { kind: "added", messages: [message("a", 1)], number: 1 },
    ],
    ids: ["b"],
    texts: ["hello"],
  },
  {
    name: "a change to a message that is not loaded is ignored",
    steps: [
      { kind: "beginRead" },
      { kind: "newest", messages: [message("a", 1)], asOf: 0 },
      { kind: "changed", messages: [message("z", 2)], number: 1 },
    ],
    ids: ["a"],
    texts: ["hello"],
  },
  {
    name: "an expired message leaves",
    steps: [
      { kind: "beginRead" },
      { kind: "newest", messages: [message("a", 1), message("b", 2)], asOf: 0 },
      { kind: "expired", ids: ["a"], number: 1 },
    ],
    ids: ["b"],
    texts: ["hello"],
  },
  {
    name: "a timeline nobody opened ignores events",
    steps: [{ kind: "added", messages: [message("a", 1)], number: 1 }],
    ids: [],
    texts: [],
  },
  {
    name: "a sent message and the event that announced it show it once",
    steps: [
      { kind: "beginRead" },
      { kind: "newest", messages: [message("a", 1)], asOf: 0 },
      { kind: "added", messages: [message("b", 2, { text: "event" })], number: 3 },
      { kind: "place", message: message("b", 2, { text: "answer" }), asOf: 2 },
    ],
    ids: ["a", "b"],
    texts: ["hello", "event"],
  },
];

describe("Timeline", () => {
  it("applies events and pages in any order", () => {
    for (const testCase of cases) {
      const timeline = new Timeline(everyone, "everything");
      for (const step of testCase.steps) {
        switch (step.kind) {
          case "beginRead":
            timeline.beginRead(false);
            break;
          case "newest":
            timeline.takeNewest({ messages: step.messages, hasOlder: step.hasOlder ?? false }, step.asOf);
            break;
          case "added":
            timeline.add(step.messages, step.number);
            break;
          case "changed":
            timeline.change(step.messages, step.number);
            break;
          case "expired":
            timeline.expire(step.ids, step.number);
            break;
          case "place":
            timeline.place(step.message, step.asOf);
            break;
        }
      }
      expect(timeline.messages.map((m) => m.id), testCase.name).toEqual(testCase.ids);
      expect(timeline.messages.map(textOf), testCase.name).toEqual(testCase.texts);
    }
  });

  it("puts an older page first without duplicates", () => {
    const timeline = new Timeline(everyone, "everything");
    timeline.beginRead(false);
    timeline.takeNewest({ messages: [message("b", 2), message("c", 3)], hasOlder: true }, 0);
    timeline.beginRead(true);
    timeline.takeOlder({ messages: [message("a", 1), message("b", 2)], hasOlder: false }, 0);
    expect(timeline.messages.map((m) => m.id)).toEqual(["a", "b", "c"]);
    expect(timeline.hasOlder).toBe(false);
    expect(timeline.isLoadingOlder).toBe(false);
  });

  it("takes only what belongs to its conversation and filter", () => {
    // This device is "mac"; "pc" and "phone" are the others.
    const cases: { name: string; timeline: Timeline; ids: string[] }[] = [
      { name: "All takes everything, direct messages too", timeline: new Timeline(everyone, "everything"), ids: ["t", "i", "toPc", "fromPc", "fromPhone"] },
      { name: "images in All", timeline: new Timeline(everyone, "images"), ids: ["i"] },
      { name: "a device's conversation is the direct messages both ways", timeline: new Timeline(withDevice("pc"), "everything"), ids: ["toPc", "fromPc"] },
      { name: "another device's", timeline: new Timeline(withDevice("phone"), "everything"), ids: ["fromPhone"] },
      { name: "a filter narrows a device's conversation too", timeline: new Timeline(withDevice("pc"), "images"), ids: [] },
    ];
    const added = [
      message("t", 1),
      imageMessage("i", 2),
      message("toPc", 3, { from: "mac", to: "pc" }),
      message("fromPc", 4, { to: "mac" }),
      message("fromPhone", 5, { from: "phone", to: "mac" }),
    ];
    for (const { name, timeline, ids } of cases) {
      timeline.beginRead(false);
      timeline.takeNewest({ messages: [], hasOlder: false }, 0);
      timeline.add(added, 1);
      expect(timeline.messages.map((m) => m.id), name).toEqual(ids);
    }
  });

  it("keeps the failure of a read and stops loading", () => {
    const timeline = new Timeline(everyone, "otherFiles");
    timeline.beginRead(false);
    timeline.failRead(false, "The database is locked.");
    expect(timeline.loadError).toBe("The database is locked.");
    expect(timeline.isLoaded).toBe(false);
  });
});
