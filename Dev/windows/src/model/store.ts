import type {
  Activity,
  AsOf,
  Conversation,
  Device,
  DeviceSettings,
  Event,
  FileCard,
  Filter,
  Firewall,
  HostEvent,
  InvitationView,
  Message,
  Nearby,
  Phase,
  RemovedFile,
  Totals,
} from "../bindings";
import type { Host } from "../host/host";
import { conversationKey, everyone, recipientName, recipientOf, sameConversation } from "./conversation";
import { counted, sent as sentWords } from "./format";
import { advance, type FileProgress, startProgress } from "./progress";
import { carried, clicked, type Modifiers, noSelection, type Selection, within } from "./selection";
import { Timeline } from "./timeline";
import { userText } from "./userText";

export type PageId = "chat" | "settings" | "addDevice";

/** Something the core or the host asked to show the user, until they dismiss it. */
export interface Problem {
  readonly id: number;
  readonly text: string;
}

/** Files from Explorer, or messages from the timeline, on their way to a sidebar entry. */
export type Dragging = { readonly what: "files" } | { readonly what: "messages"; readonly ids: readonly string[] };

/**
 * Everything the window shows, kept current by the host's events, and where the user is in it.
 *
 * It shows what the core decided and sends the user's actions back; it never works out what a
 * state means. Every change bumps one version that React reads through `useSyncExternalStore`.
 */
export class Store {
  static readonly pageSize = 60;
  static readonly searchLimit = 200;

  /** The open conversation and the kind of file it is narrowed to; `timeline` holds what they show. */
  conversation: Conversation = everyone;
  filter: Filter = "everything";
  timeline = new Timeline(everyone, "everything");
  selection: Selection = noSelection;

  phase: Phase = { kind: "opening" };
  devices: readonly Device[] = [];
  totals: Totals | null = null;
  settings: DeviceSettings | null = null;
  private settingsChanges: Promise<void> = Promise.resolve();
  removedFiles: readonly RemovedFile[] = [];
  nearby: readonly Nearby[] = [];
  invitation: InvitationView | null = null;
  /** Why the last invitation ended, or who used it. */
  invitationOutcome: string | null = null;
  invitePending = false;
  problems: readonly Problem[] = [];
  progress: ReadonlyMap<string, FileProgress> = new Map();
  activity: Activity | null = null;
  paused = false;
  /** Whether other devices get through Windows Firewall; `null` until first read. */
  firewall: Firewall | null = null;
  /** Windows' permission prompt is open. */
  allowingFirewall = false;
  /** Why the last allow failed, such as a declined prompt. */
  firewallError: string | null = null;

  page: PageId = "chat";
  search = "";
  /** The image or video open in the viewer, as it was when opened; `current` finds its newest state. */
  viewing: Message | null = null;
  /** Search results can be outside the timeline when files arrive or gain recognized text. */
  searchRevision = 0;
  /** A message the timeline brings into view once it is loaded. */
  focus: string | null = null;
  dragging: Dragging | null = null;
  /** The sidebar entry under the pointer while something is dragged. */
  dragOver: Conversation | null = null;

  private version = 0;
  private readonly listeners = new Set<() => void>();
  private readonly expiryListeners = new Set<(ids: readonly string[]) => void>();
  private notifying = false;
  private begun = false;
  private nextProblem = 1;
  /** The event number the shown activity is as of; a read as of an earlier one is older. */
  private activityAsOf = -1;
  private tickets = 0;
  private readonly applied = new Map<string, number>();
  private readonly olderReads = new Map<Timeline, Promise<void>>();
  private readonly newestReads = new Map<Timeline, Promise<void>>();
  private inviteCancelled = false;

  constructor(
    readonly host: Host,
    private readonly now: () => number = Date.now,
  ) {}

  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  getVersion = () => this.version;

  /** For what holds messages the timeline does not, such as search results, to drop the ones that expired. */
  onExpired = (listener: (ids: readonly string[]) => void) => {
    this.expiryListeners.add(listener);
    return () => {
      this.expiryListeners.delete(listener);
    };
  };

  /** One notification for a burst of changes, such as a page and the events that came with it. */
  private changed() {
    this.version += 1;
    if (this.notifying) return;
    this.notifying = true;
    queueMicrotask(() => {
      this.notifying = false;
      for (const listener of this.listeners) listener();
    });
  }

  get thisDevice() {
    return this.devices.find((d) => d.isThis);
  }

  get otherDevices() {
    return this.devices.filter((d) => !d.isThis);
  }

  deviceName = (id: string) => this.devices.find((d) => d.id === id)?.name;

  holderNames(file: FileCard) {
    return file.holders.map(this.deviceName).filter((name): name is string => name !== undefined);
  }

  /** The newest state of a message the timeline holds, or the one given when it does not. */
  current(message: Message) {
    return this.timeline.messages.find((m) => m.id === message.id) ?? message;
  }

  async start() {
    void this.refreshFirewall();
    try {
      this.enter(await this.host.subscribe((event) => this.receive(event)));
    } catch (error) {
      this.enter({ kind: "failed", text: userText(error) });
    }
  }

  /** The answer to `subscribe` can arrive after the event that moved past it. */
  private enter(phase: Phase) {
    if (phase.kind === "opening" && this.phase.kind !== "opening") return;
    this.phase = phase;
    if (phase.kind === "ready") {
      this.paused = phase.paused;
      this.begin();
    }
    this.changed();
  }

  private begin() {
    if (this.begun) return;
    this.begun = true;
    void this.refreshDevices();
    void this.refreshTotals();
    void this.refreshSettings();
    void this.refreshNearby();
    void this.refreshActivity();
    void this.loadNewest(this.timeline);
  }

  receive(event: HostEvent) {
    switch (event.kind) {
      case "ready":
        this.enter({ kind: "ready", paused: event.paused });
        return;
      case "failed":
        this.enter({ kind: "failed", text: event.text });
        return;
      case "core":
        this.apply(event.number, event.event);
        break;
      case "ocrStatus":
        if (event.running) this.recognizing.add(event.id);
        else this.recognizing.delete(event.id);
        if (event.error) this.ocrErrors.set(event.id, event.error);
        else this.ocrErrors.delete(event.id);
        break;
      case "go":
        this.go(event.to);
        break;
      case "problem":
        this.report(event.text);
        return;
    }
    this.changed();
  }

  private apply(number: number, event: Event) {
    switch (event.kind) {
      case "imageReady":
        break;
      case "added":
        this.searchRevision = number;
        this.timeline.add(event.messages, number);
        this.forgetFinishedProgress(event.messages);
        this.refreshViewing(event.messages);
        break;
      case "changed":
        this.searchRevision = number;
        this.timeline.change(event.messages, number);
        this.forgetFinishedProgress(event.messages);
        this.refreshViewing(event.messages);
        break;
      case "expired":
        for (const id of event.ids) this.ocrErrors.delete(id);
        this.timeline.expire(event.ids, number);
        for (const listener of this.expiryListeners) listener(event.ids);
        this.selection = within(this.selection, this.order());
        if (this.viewing && event.ids.includes(this.viewing.id)) this.viewing = null;
        break;
      case "activity":
        this.takeActivity(event.activity, number, true);
        break;
      case "devices":
        void this.refreshDevices();
        break;
      case "nearby":
        void this.refreshNearby();
        break;
      case "totals":
        void this.refreshTotals();
        break;
      case "progress": {
        const at = this.now();
        const known = this.progress.get(event.hash);
        const next = new Map(this.progress);
        next.set(event.hash, known ? advance(known, event.done, event.size, at) : startProgress(event.done, event.size, at));
        this.progress = next;
        break;
      }
      case "joined":
        this.invitation = null;
        this.invitationOutcome = `${event.device.name} joined.`;
        void this.refreshDevices();
        break;
      case "invitationEnded":
        this.invitation = null;
        this.invitationOutcome = event.reason;
        break;
      case "problem":
        this.report(event.text);
        break;
    }
  }

  private forgetFinishedProgress(messages: readonly Message[]) {
    let next: Map<string, FileProgress> | undefined;
    for (const message of messages) {
      if (message.content.kind !== "file") continue;
      const file = message.content.file;
      if (file.here.kind === "arriving" || !this.progress.has(file.hash)) continue;
      next ??= new Map(this.progress);
      next.delete(file.hash);
    }
    if (next) this.progress = next;
  }

  private refreshViewing(messages: readonly Message[]) {
    const viewing = this.viewing;
    if (!viewing) return;
    const fresh = messages.find((m) => m.id === viewing.id);
    if (fresh) this.viewing = fresh;
  }

  /** An event moves the activity on when it is newer than what is shown; a read, when it began after the shown one's event. */
  private takeActivity(activity: Activity, number: number, isEvent: boolean) {
    if (isEvent ? number <= this.activityAsOf : number < this.activityAsOf) return;
    this.activityAsOf = number;
    this.activity = activity;
  }

  /**
   * Reads that overlap can finish in any order; a value replaces the shown one only when its read
   * started later than the read that produced it.
   */
  private async refresh<T>(key: string, read: () => Promise<T>, take: (value: T) => void) {
    const ticket = ++this.tickets;
    try {
      const value = await read();
      const shown = this.applied.get(key);
      if (shown !== undefined && shown > ticket) return;
      this.applied.set(key, ticket);
      take(value);
    } catch (error) {
      this.report(userText(error));
    }
    this.changed();
  }

  /** A conversation with a device that left the group gives way to All, since its entry is gone. */
  refreshDevices() {
    return this.refresh("devices", () => this.host.commands.devices(), (devices) => {
      this.devices = devices;
      const open = this.conversation;
      if (open.kind === "with" && !devices.some((d) => d.id === open.device && !d.isThis)) this.show(everyone, this.filter);
    });
  }

  refreshNearby() {
    return this.refresh("nearby", () => this.host.commands.nearby(), (v) => (this.nearby = v));
  }

  refreshSettings() {
    return this.refresh("settings", () => this.host.commands.settings(), (v) => (this.settings = v));
  }

  /** On each page load and each time the window comes forward: the user may have changed the network or the firewall meanwhile. */
  refreshFirewall() {
    return this.refresh("firewall", () => this.host.commands.firewallState(), (firewall) => {
      this.firewall = firewall;
      if (firewall.kind === "open") this.firewallError = null;
    });
  }

  /** Read again after, whatever the answer: on a public network the rule changes nothing. */
  async allowFirewall() {
    if (this.allowingFirewall) return;
    this.allowingFirewall = true;
    this.firewallError = null;
    this.changed();
    try {
      await this.host.commands.allowFirewall();
    } catch (error) {
      this.firewallError = userText(error);
    }
    this.allowingFirewall = false;
    await this.refreshFirewall();
  }

  async refreshActivity() {
    try {
      const read = await this.host.commands.activity();
      this.takeActivity(read.value, read.asOf, false);
    } catch (error) {
      this.report(userText(error));
    }
    this.changed();
  }

  refreshTotals() {
    return Promise.all([
      this.refresh("totals", () => this.host.commands.totals(), (v) => (this.totals = v)),
      this.refresh("removed", () => this.host.commands.removedFiles(), (v) => (this.removedFiles = v)),
    ]);
  }

  /** Shared by everyone who asks while it runs. */
  loadNewest(timeline: Timeline): Promise<void> {
    const running = this.newestReads.get(timeline);
    if (running) return running;
    timeline.beginRead(false);
    this.changed();
    const read = (async () => {
      try {
        const page = await this.host.commands.messages(timeline.conversation, timeline.filter, null, Store.pageSize);
        timeline.takeNewest(page.value, page.asOf);
      } catch (error) {
        timeline.failRead(false, userText(error));
      }
      this.newestReads.delete(timeline);
      this.changed();
    })();
    this.newestReads.set(timeline, read);
    return read;
  }

  /** Shared by everyone who asks while it runs. */
  loadOlder(timeline: Timeline): Promise<void> {
    const running = this.olderReads.get(timeline);
    if (running) return running;
    const first = timeline.messages[0];
    if (!timeline.isLoaded || !timeline.hasOlder || !first) return Promise.resolve();
    timeline.beginRead(true);
    this.changed();
    const read = (async () => {
      try {
        const page = await this.host.commands.messages(timeline.conversation, timeline.filter, first.id, Store.pageSize);
        timeline.takeOlder(page.value, page.asOf);
      } catch (error) {
        timeline.failRead(true, userText(error));
      }
      this.olderReads.delete(timeline);
      this.changed();
    })();
    this.olderReads.set(timeline, read);
    return read;
  }

  clearLoadError(timeline: Timeline) {
    timeline.loadError = null;
    this.changed();
  }

  find(words: string) {
    return this.host.commands.search(words, Store.searchLimit);
  }

  private place(sent: AsOf<Message>) {
    this.timeline.place(sent.value, sent.asOf);
    this.changed();
  }

  /** Sends to the open conversation, or to `to`; the recipient is fixed when the call is made. */
  readonly recognizing = new Set<string>();
  readonly ocrErrors = new Map<string, string>();

  async recognize(id: string) {
    if (this.recognizing.has(id)) return;
    this.recognizing.add(id);
    this.ocrErrors.delete(id);
    this.changed();
    try {
      await this.host.commands.recognizeImage(id);
    } catch (error) {
      this.ocrErrors.set(id, userText(error));
    } finally {
      this.recognizing.delete(id);
      this.changed();
    }
  }

  private readonly drafts = new Map<string, string>();
  private readonly sendingDrafts = new Set<string>();

  get draft() { return this.drafts.get(conversationKey(this.conversation)) ?? ""; }
  get sendingDraft() { return this.sendingDrafts.has(conversationKey(this.conversation)); }

  // A controlled field needs its new value synchronously, without redrawing the whole timeline.
  private readonly draftListeners = new Set<() => void>();
  subscribeDraft = (listener: () => void) => {
    this.draftListeners.add(listener);
    return () => { this.draftListeners.delete(listener); };
  };
  getDraft = () => this.draft;

  setDraft(text: string) {
    const key = conversationKey(this.conversation);
    if (text) this.drafts.set(key, text);
    else this.drafts.delete(key);
    for (const listener of this.draftListeners) listener();
  }

  async sendDraft() {
    const to = this.conversation;
    const key = conversationKey(to);
    const draft = this.draft;
    if (!draft.trim() || this.sendingDraft) return;
    this.sendingDrafts.add(key);
    this.changed();
    try {
      await this.sendText(draft.trim(), to);
      if (this.drafts.get(key) === draft) this.drafts.delete(key);
    } finally {
      this.sendingDrafts.delete(key);
      this.changed();
    }
  }

  async sendText(text: string, to: Conversation = this.conversation) {
    this.place(await this.host.commands.sendText(text, recipientOf(to)));
  }

  async sendFiles(paths: string[], to: Conversation = this.conversation) {
    for (const sent of await this.host.commands.sendFiles(paths, recipientOf(to))) this.place(sent);
  }

  async sendClipboard(to: Conversation = this.conversation) {
    for (const sent of await this.host.commands.sendClipboard(recipientOf(to))) this.place(sent);
  }

  /** Asks for files and sends them; nothing happens when the user cancels. */
  async attachFiles(to: Conversation = this.conversation) {
    const paths = await this.host.commands.pickFiles(recipientOf(to));
    if (paths.length > 0) await this.sendFiles(paths, to);
  }

  /**
   * Sends messages on as new ones, oldest first. Stops at the first that
   * fails, and says how many went before it. Sending the selection on lets go of it, as on the Mac.
   */
  async sendOn(ids: readonly string[], to: Conversation) {
    const name = recipientName(to, this.devices);
    if (ids.some((id) => this.selection.ids.has(id))) this.clearSelection();
    let sent = 0;
    try {
      for (const id of ids) {
        this.place(await this.host.commands.forward(id, recipientOf(to)));
        sent += 1;
      }
    } catch (error) {
      const why = userText(error);
      this.report(
        sent === 0 ? `Nothing was sent to ${name}. ${why}` : `${sentWords(sent, ids.length, "messages", name)}. The rest were not sent: ${why}`,
      );
    }
  }

  /** What a drag or a Send to that starts on this message carries: the selection when it holds the message. */
  carried(id: string) {
    return carried(this.selection, id, this.order());
  }

  private order() {
    return this.timeline.messages.map((m) => m.id);
  }

  select(id: string, modifiers: Modifiers) {
    this.selection = clicked(this.selection, id, modifiers, this.order());
    this.changed();
  }

  clearSelection() {
    if (this.selection.ids.size === 0) return;
    this.selection = noSelection;
    this.changed();
  }

  /** Files take any entry; messages only one other than the conversation they are in. */
  takesDrop(target: Conversation) {
    if (this.dragging === null) return false;
    return this.dragging.what === "files" || !sameConversation(target, this.conversation);
  }

  beginDrag(dragging: Dragging) {
    this.dragging = dragging;
    this.dragOver = null;
    this.changed();
  }

  /**
   * Files from Explorer report only where they are, many times a second, so the first report
   * begins their drag and the rest change something only when they reach another entry.
   */
  dragFilesOver(target: Conversation | null) {
    if (this.dragging === null) {
      this.dragging = { what: "files" };
      this.changed();
    }
    this.dragOverEntry(target);
  }

  dragOverEntry(target: Conversation | null) {
    const same = target === null || this.dragOver === null ? target === this.dragOver : sameConversation(target, this.dragOver);
    if (same) return;
    this.dragOver = target;
    this.changed();
  }

  endDrag() {
    if (this.dragging === null && this.dragOver === null) return;
    this.dragging = null;
    this.dragOver = null;
    this.changed();
  }

  /** Onto a sidebar entry; the conversation they are in already has them, so it gets nothing. */
  async dropMessages(ids: readonly string[], target: Conversation) {
    const open = this.conversation;
    this.endDrag();
    if (sameConversation(target, open)) return;
    await this.sendOn(ids, target);
  }

  draggingOut = false;

  async dragFile(id: string) {
    if (this.draggingOut) return;
    this.draggingOut = true;
    try {
      await this.host.commands.dragFile(id);
    } finally {
      this.draggingOut = false;
    }
  }

  /** Onto a sidebar entry, or anywhere else for the open conversation. */
  async dropFiles(paths: string[], target: Conversation | null) {
    this.endDrag();
    if (paths.length === 0) {
      this.report("Only files can be dropped here.");
      return;
    }
    const to = target ?? this.conversation;
    try {
      await this.sendFiles(paths, to);
    } catch (error) {
      this.report(userText(error));
      return;
    }
  }

  /** Recalls in order and stops at the first that fails, saying how many went before it. */
  async recall(ids: readonly string[]) {
    let recalled = 0;
    try {
      for (const id of ids) {
        await this.host.commands.recall(id);
        recalled += 1;
      }
    } catch (error) {
      const why = userText(error);
      this.report(
        recalled === 0
          ? `Nothing was recalled. ${why}`
          : `Recalled ${recalled} of ${counted(ids.length, "message", "messages")}. The rest were not recalled: ${why}`,
      );
    }
  }

  getFile(hash: string) {
    return this.host.commands.getFile(hash);
  }

  stopFile(hash: string) {
    return this.host.commands.stopFile(hash);
  }

  setKept(message: Message, kept: boolean) {
    return this.host.commands.setKept(message.id, kept);
  }

  async putBack(hash: string) {
    await this.host.commands.putBack(hash);
    await this.refreshTotals();
  }

  async removeDevice(id: string) {
    try {
      await this.host.commands.removeDevice(id);
      await this.refreshDevices();
    } catch (error) {
      this.report(userText(error));
    }
  }

  async invite() {
    if (this.invitePending) return;
    this.invitePending = true;
    this.inviteCancelled = false;
    this.invitationOutcome = null;
    this.changed();
    try {
      const view = await this.host.commands.invite();
      if (this.inviteCancelled) {
        await this.host.commands.stopInviting();
      } else {
        this.invitation = view;
      }
    } finally {
      this.invitePending = false;
      this.changed();
    }
  }

  /** Also when a code is still being made: it stops as soon as it exists. */
  async stopInviting() {
    if (this.invitePending) this.inviteCancelled = true;
    if (!this.invitation) return;
    this.invitation = null;
    this.changed();
    await this.host.commands.stopInviting();
  }

  clearInvitationOutcome() {
    this.invitationOutcome = null;
    this.changed();
  }

  join(device: string, code: string) {
    return this.host.commands.join(device, code);
  }

  joinAddress(address: string, code: string) {
    return this.host.commands.joinAddress(address, code);
  }

  /**
   * The core takes the settings whole, so changes run one at a time, each on top of what the one
   * before left; two at once would each send the other's field as it was.
   */
  changeSettings(edit: Partial<DeviceSettings>): Promise<void> {
    const change = this.settingsChanges.then(async () => {
      const current = this.settings;
      if (!current) throw new Error("The settings have not been read yet.");
      await this.host.commands.changeSettings({ ...current, ...edit });
      await this.refreshSettings();
    });
    // The caller hears of a failure; the next change still runs.
    this.settingsChanges = change.then(
      () => undefined,
      () => undefined,
    );
    return change;
  }

  pickFolder() {
    return this.host.commands.pickFolder();
  }

  async setPaused(paused: boolean) {
    this.paused = await this.host.commands.setPaused(paused);
    this.changed();
  }

  startAtLogin() {
    return this.host.commands.startAtLogin();
  }

  setStartAtLogin(on: boolean) {
    return this.host.commands.setStartAtLogin(on);
  }

  openFolder() {
    return this.host.commands.openFolder();
  }

  openFile(message: string) {
    return this.host.commands.openFile(message);
  }

  reveal(path: string) {
    return this.host.commands.reveal(path);
  }

  copy(text: string) {
    return this.host.commands.copyText(text);
  }

  previewUrl(message: Message) {
    return this.host.previewUrl(message.id);
  }

  fileUrl(message: Message) {
    return this.host.fileUrl(message.id);
  }

  report(text: string) {
    this.problems = [...this.problems, { id: this.nextProblem++, text }];
    this.changed();
  }

  dismiss(problem: Problem) {
    this.problems = this.problems.filter((p) => p.id !== problem.id);
    this.changed();
  }

  /** Choosing a page leaves search, as a sidebar does. */
  go(page: PageId) {
    this.page = page;
    this.search = "";
    this.changed();
  }

  /** Opens a conversation's timeline, under the same filter. */
  open(conversation: Conversation) {
    this.page = "chat";
    this.search = "";
    this.show(conversation, this.filter);
    this.changed();
  }

  setFilter(filter: Filter) {
    this.show(this.conversation, filter);
    this.changed();
  }

  /**
   * A new timeline for another conversation or filter, read afresh. A read the old one started
   * finishes into the old one, which nothing shows any more.
   */
  private show(conversation: Conversation, filter: Filter) {
    if (sameConversation(conversation, this.conversation) && filter === this.filter) return;
    this.conversation = conversation;
    this.filter = filter;
    this.timeline = new Timeline(conversation, filter);
    this.selection = noSelection;
    this.focus = null;
    if (this.begun) void this.loadNewest(this.timeline);
  }

  setSearch(words: string) {
    this.search = words;
    this.changed();
  }

  view(message: Message | null) {
    this.viewing = message;
    this.changed();
  }

  /** Opens an image or a video; anything else is found in All, paging back as far as it takes. */
  async goTo(message: Message) {
    if (message.content.kind === "file" && (message.content.file.image || message.content.file.kind === "video")) {
      this.view(message);
      return;
    }
    this.page = "chat";
    this.search = "";
    this.show(everyone, "everything");
    this.focus = message.id;
    this.changed();
    const timeline = this.timeline;
    if (!timeline.isLoaded) await this.loadNewest(timeline);
    const has = () => timeline.messages.some((m) => m.id === message.id);
    const mayBeOlder = () => {
      const first = timeline.messages[0];
      return (
        this.timeline === timeline && timeline.hasOlder && timeline.loadError === null && first !== undefined && first.atMs >= message.atMs
      );
    };
    while (!has() && mayBeOlder()) await this.loadOlder(timeline);
    if (!has() && timeline.loadError === null && this.focus === message.id) {
      this.focus = null;
      this.report("That message is no longer in the chat.");
    }
  }

  focused() {
    this.focus = null;
    this.changed();
  }
}
