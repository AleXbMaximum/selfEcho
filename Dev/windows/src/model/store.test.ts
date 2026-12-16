import { describe, expect, it } from "vitest";
import type { Device, DeviceSettings, HostEvent, Message, Phase } from "../bindings";
import type { Commands, Drag, Host } from "../host/host";
import { Store } from "./store";
import { card, fileMessage, message } from "./testMessages";

/** A host whose commands are the ones given; any other fails the test that calls it. */
function fakeHost(commands: Partial<Commands>, subscribe?: (onEvent: (e: HostEvent) => void) => Promise<Phase>) {
  let dragHandler: ((drag: Drag) => void) | undefined;
  const all = new Proxy(commands, {
    get: (target, key: string) => target[key as keyof Commands] ?? (() => Promise.reject(`${key} is not part of this test`)),
  }) as Commands;
  const host: Host = {
    info: { platform: "windows", version: "test", imageBase: "test:" },
    commands: all,
    subscribe: subscribe ?? (() => Promise.resolve({ kind: "opening" })),
    previewUrl: (id) => `test:${id}`,
    onDrag: (handler) => {
      dragHandler = handler;
      return Promise.resolve(() => undefined);
    },
  };
  return { host, drag: (drag: Drag) => dragHandler?.(drag) };
}

const device = (id: string): Device => ({ id, name: id, platform: "windows", isThis: false, online: true, behind: 0, lastSeenMs: null });

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((r) => (resolve = r));
  return { promise, resolve };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

const settings: DeviceSettings = {
  name: "Lab PC",
  folder: "C:\\Users\\me\\selfEcho",
  saveFiles: true,
  saveLimit: null,
  fileDays: 30,
  folderLimit: 20_000_000_000,
  messageDays: 365,
};

describe("Store", () => {
  it("keeps the newer of two overlapping reads, whichever finishes last", async () => {
    const first = deferred<Device[]>();
    const second = deferred<Device[]>();
    const reads = [first, second];
    const { host } = fakeHost({
      devices: () => {
        const next = reads.shift();
        if (!next) throw new Error("Only two reads were expected.");
        return next.promise;
      },
    });
    const store = new Store(host);
    const older = store.refreshDevices();
    const newer = store.refreshDevices();
    second.resolve([device("a"), device("b")]);
    await newer;
    first.resolve([device("a")]);
    await older;
    expect(store.devices.map((d) => d.id)).toEqual(["a", "b"]);
  });

  it("runs settings changes one at a time, each on top of the one before", async () => {
    let saved: DeviceSettings = settings;
    const sent: DeviceSettings[] = [];
    const firstSave = deferred<null>();
    const { host } = fakeHost({
      settings: () => Promise.resolve(saved),
      changeSettings: async (next) => {
        sent.push(next);
        if (sent.length === 1) await firstSave.promise;
        saved = next;
        return null;
      },
    });
    const store = new Store(host);
    await store.refreshSettings();
    const limit = store.changeSettings({ folderLimit: 5_000_000_000 });
    const days = store.changeSettings({ fileDays: 7 });
    await settle();
    expect(sent).toHaveLength(1);
    firstSave.resolve(null);
    await Promise.all([limit, days]);
    expect(saved).toMatchObject({ folderLimit: 5_000_000_000, fileDays: 7 });
  });

  it("stays ready when the answer to subscribe comes after the ready event", async () => {
    const { host } = fakeHost(
      {
        devices: () => Promise.resolve([]),
        nearby: () => Promise.resolve([]),
        settings: () => Promise.reject("not needed"),
        totals: () => Promise.reject("not needed"),
        removedFiles: () => Promise.resolve([]),
        messages: () => Promise.resolve({ value: { messages: [], hasOlder: false }, asOf: 0 }),
      },
      (onEvent) => {
        onEvent({ kind: "ready", paused: true });
        return Promise.resolve({ kind: "opening" });
      },
    );
    const store = new Store(host);
    await store.start();
    expect(store.phase).toEqual({ kind: "ready", paused: true });
    expect(store.paused).toBe(true);
  });

  it("says so when the files dropped are not files", () => {
    const { host, drag } = fakeHost({});
    const store = new Store(host);
    void store.start();
    drag({ kind: "enter" });
    expect(store.dragging).toBe(true);
    drag({ kind: "drop", paths: [] });
    expect(store.dragging).toBe(false);
    expect(store.problems.map((p) => p.text)).toEqual(["Only files can be dropped here."]);
  });

  it("forgets a file's progress once it is no longer arriving", () => {
    const { host } = fakeHost({});
    const store = new Store(host, () => 0);
    const file = card({ kind: "yes", path: "C:\\a.bin" }, { hash: "h1" });
    store.receive({ kind: "core", number: 1, event: { kind: "progress", hash: "h1", done: 10, size: 1000 } });
    expect(store.progress.get("h1")?.done).toBe(10);
    store.receive({ kind: "core", number: 2, event: { kind: "changed", messages: [fileMessage("m", 1, file)] } });
    expect(store.progress.has("h1")).toBe(false);
  });

  it("says who used the invitation and stops showing it", () => {
    const { host } = fakeHost({ devices: () => Promise.resolve([]) });
    const store = new Store(host);
    store.invitation = {
      invitation: { code: "123456", link: "selfecho://join", address: null, endsAtMs: 0 },
      qrSvg: "<svg/>",
    };
    store.receive({ kind: "core", number: 1, event: { kind: "joined", device: device("iPhone") } });
    expect(store.invitation).toBeNull();
    expect(store.invitationOutcome).toBe("iPhone joined.");
  });

  it("pages the chat back until a search result is in it", async () => {
    const all: Message[] = Array.from({ length: 150 }, (_, i) => message(`m${i}`, i));
    const { host } = fakeHost({
      messages: (_conversation, _filter, before, limit) => {
        const end = before === null ? all.length : all.findIndex((m) => m.id === before);
        const start = Math.max(0, end - limit);
        return Promise.resolve({ value: { messages: all.slice(start, end), hasOlder: start > 0 }, asOf: 0 });
      },
    });
    const store = new Store(host);
    const target = all[10];
    if (!target) throw new Error("The test needs 150 messages.");
    await store.goTo(target);
    await settle();
    expect(store.chat.messages.some((m) => m.id === "m10")).toBe(true);
    expect(store.focus).toBe("m10");
    expect(store.page).toBe("chat");
    expect(store.problems).toEqual([]);
  });
});
