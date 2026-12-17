import { describe, expect, it } from "vitest";
import type { Activity, AsOf, Conversation, Device, DeviceSettings, Firewall, HostEvent, Message, Page, Phase } from "../bindings";
import type { Commands, Host } from "../host/host";
import { everyone, sendTargets, withDevice } from "./conversation";
import { Store } from "./store";
import { card, fileMessage, imageMessage, message } from "./testMessages";

/** A host whose commands are the ones given; any other fails the test that calls it. */
function fakeHost(commands: Partial<Commands>, subscribe?: (onEvent: (e: HostEvent) => void) => Promise<Phase>) {
  const all = new Proxy(commands, {
    get: (target, key: string) => target[key as keyof Commands] ?? (() => Promise.reject(`${key} is not part of this test`)),
  }) as Commands;
  const host: Host = {
    info: { platform: "windows", version: "test", mediaBase: "test:" },
    commands: all,
    subscribe: subscribe ?? (() => Promise.resolve({ kind: "opening" })),
    previewUrl: (id) => `test:preview/${id}`,
    fileUrl: (id) => `test:file/${id}`,
    onDrag: () => Promise.resolve(() => undefined),
  };
  return { host };
}

const names: Record<string, string> = { mac: "MacBook Pro", pc: "Lab PC", phone: "iPhone" };
const device = (id: string, isThis = false): Device => ({ id, name: names[id] ?? id, platform: "windows", isThis, online: true, ip: null, behind: 0, lastSeenMs: null });
const page = (messages: Message[], asOf = 0): AsOf<Page> => ({ value: { messages, hasOlder: false }, asOf });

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

  it("sends dropped files where they land and reports errors only", async () => {
    const devices = [device("mac", true), device("pc"), device("phone")];
    const cases: { name: string; paths: string[]; on: Conversation | null; sent: string[]; problem: string | null }[] = [
      { name: "not files", paths: [], on: null, sent: [], problem: "Only files can be dropped here." },
      { name: "on the timeline", paths: ["a.pdf", "b.png"], on: null, sent: ["a.pdf>pc", "b.png>pc"], problem: null },
      { name: "on another entry", paths: ["a.pdf", "b.png"], on: withDevice("phone"), sent: ["a.pdf>phone", "b.png>phone"], problem: null },
      { name: "on All", paths: ["a.pdf"], on: everyone, sent: ["a.pdf>all"], problem: null },
    ];
    for (const testCase of cases) {
      const sent: string[] = [];
      const { host } = fakeHost({
        devices: () => Promise.resolve(devices),
        messages: () => Promise.resolve(page([])),
        sendFiles: (paths, to) => {
          sent.push(...paths.map((path) => `${path}>${to ?? "all"}`));
          return Promise.resolve([]);
        },
      });
      const store = new Store(host);
      await store.refreshDevices();
      store.open(withDevice("pc"));
      store.dragFilesOver(testCase.on);
      expect(store.dragging, testCase.name).toEqual({ what: "files" });
      await store.dropFiles(testCase.paths, testCase.on);
      expect(store.dragging, testCase.name).toBeNull();
      expect(sent, testCase.name).toEqual(testCase.sent);
      expect(store.problems.at(0)?.text ?? null, testCase.name).toBe(testCase.problem);
    }
  });

  it("shows the conversation opened last, whichever read finishes last", async () => {
    const reads = new Map<string, ReturnType<typeof deferred<AsOf<Page>>>>();
    const { host } = fakeHost(
      {
        devices: () => Promise.resolve([device("mac", true), device("pc")]),
        nearby: () => Promise.resolve([]),
        settings: () => Promise.reject("not needed"),
        totals: () => Promise.reject("not needed"),
        removedFiles: () => Promise.resolve([]),
        activity: () => Promise.reject("not needed"),
        messages: (conversation) => {
          const read = deferred<AsOf<Page>>();
          reads.set(conversation.kind === "all" ? "all" : conversation.device, read);
          return read.promise;
        },
      },
      () => Promise.resolve({ kind: "ready", paused: false }),
    );
    const store = new Store(host);
    await store.start();
    store.open(withDevice("pc"));
    const toEveryone = message("everyone", 1);
    const fromPc = message("fromPc", 2, { to: "mac" });
    // An event while both reads are out: only the open conversation takes it.
    store.receive({ kind: "core", number: 1, event: { kind: "added", messages: [toEveryone, fromPc] } });
    reads.get("pc")?.resolve(page([], 0));
    await settle();
    reads.get("all")?.resolve(page([message("stale", 0)], 0));
    await settle();
    expect(store.conversation).toEqual(withDevice("pc"));
    expect(store.timeline.messages.map((m) => m.id)).toEqual(["fromPc"]);
    expect(store.timeline.isLoaded).toBe(true);
  });

  it("forwards selected messages to a conversation, lets go of them, and reports only failures", async () => {
    const devices = [device("mac", true), device("pc"), device("phone")];
    const cases: { name: string; open: Conversation; to: Conversation; fails?: string; sent: string[]; problem: string | null }[] = [
      { name: "two to a device", open: everyone, to: withDevice("pc"), sent: ["a>pc", "b>pc"], problem: null },
      { name: "to everyone from a device's conversation", open: withDevice("pc"), to: everyone, sent: ["a>all", "b>all"], problem: null },
      { name: "onto the open conversation, nothing", open: withDevice("pc"), to: withDevice("pc"), sent: [], problem: null },
      {
        name: "the second fails",
        open: everyone,
        to: withDevice("phone"),
        fails: "b",
        sent: ["a>phone"],
        problem: "Sent 1 of 2 messages to iPhone. The rest were not sent: That message is no longer here.",
      },
      { name: "the first fails", open: everyone, to: withDevice("phone"), fails: "a", sent: [], problem: "Nothing was sent to iPhone. That message is no longer here." },
    ];
    for (const testCase of cases) {
      const sent: string[] = [];
      const { host } = fakeHost({
        devices: () => Promise.resolve(devices),
        messages: () => Promise.resolve(page([])),
        forward: (id, to) => {
          if (id === testCase.fails) return Promise.reject("That message is no longer here.");
          sent.push(`${id}>${to ?? "all"}`);
          return Promise.resolve({ value: message(`fwd-${id}`, 9, { from: "mac", to: to ?? undefined }), asOf: 0 });
        },
      });
      const store = new Store(host);
      await store.refreshDevices();
      store.open(testCase.open);
      for (const id of ["a", "b"]) store.select(id, { toggle: true, range: false });
      await store.dropMessages(["a", "b"], testCase.to);
      expect(sent, testCase.name).toEqual(testCase.sent);
      expect(store.selection.ids.size, testCase.name).toBe(testCase.sent.length === 0 && testCase.problem === null ? 2 : 0);
      expect(store.problems.at(0)?.text ?? null, testCase.name).toBe(testCase.problem);
      expect(store.dragging, testCase.name).toBeNull();
    }
  });

  it("recalls only the selected sends and closes a recalled preview", async () => {
    const recalled: string[] = [];
    const preview = imageMessage("c", 3);
    const { host } = fakeHost({
      messages: () => Promise.resolve(page([message("a", 1), message("b", 2), preview])),
      recall: (id) => {
        recalled.push(id);
        return Promise.resolve(null);
      },
    });
    const store = new Store(host);
    await store.loadNewest(store.timeline);
    for (const id of ["a", "c"]) store.select(id, { toggle: true, range: false });
    store.view(preview);
    await store.recall(store.carried("a"));
    expect(recalled).toEqual(["a", "c"]);
    store.receive({ kind: "core", number: 2, event: { kind: "expired", ids: recalled } });
    expect(store.timeline.messages.map((m) => m.id)).toEqual(["b"]);
    expect(store.viewing).toBeNull();
    expect(store.selection.ids.size).toBe(0);
  });

  it("tells the listeners which messages expired, and stops when one lets go", () => {
    const { host } = fakeHost({});
    const store = new Store(host);
    const heard: (readonly string[])[] = [];
    const stop = store.onExpired((ids) => heard.push(ids));
    store.receive({ kind: "core", number: 1, event: { kind: "expired", ids: ["a"] } });
    stop();
    store.receive({ kind: "core", number: 2, event: { kind: "expired", ids: ["b"] } });
    expect(heard).toEqual([["a"]]);
  });

  it("recalls in order and says how many went before a failure", async () => {
    const recalled: string[] = [];
    const { host } = fakeHost({
      recall: (id) => {
        if (id === "c") return Promise.reject("This device is offline.");
        recalled.push(id);
        return Promise.resolve(null);
      },
    });
    const store = new Store(host);
    await store.recall(["a", "b", "c", "d"]);
    await store.recall(["c"]);
    expect(recalled).toEqual(["a", "b"]);
    expect(store.problems.map((p) => p.text)).toEqual([
      "Recalled 2 of 4 messages. The rest were not recalled: This device is offline.",
      "Nothing was recalled. This device is offline.",
    ]);
  });

  it("offers every conversation but the open one to send to", () => {
    const devices = [device("mac", true), device("pc"), device("phone")];
    const cases: [string, Conversation, Conversation[]][] = [
      ["from All", everyone, [withDevice("pc"), withDevice("phone")]],
      ["from a device", withDevice("pc"), [everyone, withDevice("phone")]],
      ["alone", everyone, []],
    ];
    for (const [name, open, targets] of cases) {
      expect(sendTargets(name === "alone" ? [device("mac", true)] : devices, open), name).toEqual(targets);
    }
  });

  it("takes a message drop only onto another conversation, and files onto any", () => {
    const { host } = fakeHost({});
    const store = new Store(host);
    store.beginDrag({ what: "messages", ids: ["a"] });
    expect(store.takesDrop(everyone)).toBe(false);
    expect(store.takesDrop(withDevice("pc"))).toBe(true);
    store.endDrag();
    store.dragFilesOver(everyone);
    expect(store.takesDrop(everyone)).toBe(true);
  });

  it("shows the newer of an activity read and the events around it", async () => {
    const idle = { files: 0, doneBytes: 0, totalBytes: 0 };
    const waiting = (undelivered: number): Activity => ({ receiving: idle, sending: idle, undelivered });
    const cases: { name: string; readAsOf: number; event: number; first: "read" | "event"; undelivered: number }[] = [
      { name: "a read after the event wins", readAsOf: 3, event: 3, first: "event", undelivered: 1 },
      { name: "an event after the read wins", readAsOf: 2, event: 3, first: "read", undelivered: 2 },
      { name: "an event that arrives after a newer read loses", readAsOf: 3, event: 3, first: "read", undelivered: 1 },
      { name: "a read that arrives after a newer event loses", readAsOf: 2, event: 3, first: "event", undelivered: 2 },
    ];
    for (const testCase of cases) {
      const read = deferred<AsOf<Activity>>();
      const { host } = fakeHost({ activity: () => read.promise });
      const store = new Store(host);
      const event = () => store.receive({ kind: "core", number: testCase.event, event: { kind: "activity", activity: waiting(2) } });
      const reading = store.refreshActivity();
      if (testCase.first === "event") event();
      read.resolve({ value: waiting(1), asOf: testCase.readAsOf });
      await reading;
      if (testCase.first === "read") event();
      expect(store.activity?.undelivered, testCase.name).toBe(testCase.undelivered);
    }
  });

  it("asks Windows one prompt at a time, keeps a declined prompt's words, and reads the firewall again", async () => {
    const blocked: Firewall = { kind: "blocked", fix: "allow", text: "Windows Firewall blocks other devices." };
    const answers: Firewall[] = [blocked, blocked, { kind: "open" }];
    const prompt = deferred<null>();
    let prompts = 0;
    const { host } = fakeHost({
      firewallState: () => Promise.resolve(answers.shift() ?? blocked),
      allowFirewall: () => {
        prompts += 1;
        return prompts === 1 ? Promise.reject("You did not allow selfEcho through Windows Firewall.") : prompt.promise;
      },
    });
    const store = new Store(host);
    await store.refreshFirewall();
    expect(store.firewall).toEqual(blocked);
    await store.allowFirewall();
    expect(store.firewallError).toBe("You did not allow selfEcho through Windows Firewall.");
    expect(store.firewall).toEqual(blocked);
    const second = store.allowFirewall();
    expect(store.allowingFirewall).toBe(true);
    expect(store.firewallError).toBeNull();
    void store.allowFirewall();
    prompt.resolve(null);
    await second;
    expect(prompts).toBe(2);
    expect(store.allowingFirewall).toBe(false);
    expect(store.firewall).toEqual({ kind: "open" });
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
    expect(store.timeline.messages.some((m) => m.id === "m10")).toBe(true);
    expect(store.focus).toBe("m10");
    expect(store.page).toBe("chat");
    expect(store.problems).toEqual([]);
  });
});
