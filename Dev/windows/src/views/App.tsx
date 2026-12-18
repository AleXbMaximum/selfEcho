import { useEffect, useRef } from "react";
import { everyone, recipientName, withDevice } from "../model/conversation";
import { counted } from "../model/format";
import type { Store } from "../model/store";
import { userText } from "../model/userText";
import { ChatPage } from "./chat/ChatPage";
import { followPointer } from "./chat/messageDrag";
import { Icon } from "./controls/Icon";
import { InfoBar, Spinner } from "./controls/controls";
import { entryAt } from "./frame/dropPlace";
import { Header, searchFieldId } from "./frame/Header";
import { selectionCopy } from "./messages/copy";
import { entryShortcuts, Sidebar } from "./frame/Sidebar";
import { AddDevicePage } from "./pairing/AddDevicePage";
import { SearchPage } from "./search/SearchPage";
import { SettingsPage } from "./settings/SettingsPage";
import { StoreContext, useStore } from "./useStore";
import { Viewer } from "./viewer/Viewer";

export function App({ store }: { store: Store }) {
  return (
    <StoreContext.Provider value={store}>
      <Phases />
    </StoreContext.Provider>
  );
}

function Phases() {
  const store = useStore();
  switch (store.phase.kind) {
    case "opening":
      return (
        <div className="phase">
          <Spinner label="Starting…" />
        </div>
      );
    case "failed":
      return <CouldNotStart text={store.phase.text} />;
    case "ready":
      return <Main />;
  }
}

/** Also shown when the window cannot reach the host at all. */
export function CouldNotStart({ text }: { text: string }) {
  return (
    <div className="phase">
      <div className="phase-failed" role="alert">
        <Icon name="warning" size={32} className="phase-icon" />
        <h1>selfEcho could not start</h1>
        <p className="selectable">{text}</p>
      </div>
    </div>
  );
}

function Page() {
  const store = useStore();
  const words = store.search.trim();
  if (words !== "") return <SearchPage words={words} />;
  switch (store.page) {
    case "chat":
      return <ChatPage />;
    case "settings":
      return <SettingsPage />;
    case "addDevice":
      return <AddDevicePage />;
  }
}

function Problems() {
  const store = useStore();
  if (store.problems.length === 0) return null;
  return (
    <div className="problems">
      {store.problems.map((problem) => (
        <InfoBar key={problem.id} text={problem.text} onDismiss={() => store.dismiss(problem)} />
      ))}
    </div>
  );
}

/** Follows the pointer while messages are dragged, saying what goes. */
function DragGhost() {
  const store = useStore();
  const ghost = useRef<HTMLDivElement>(null);
  const dragging = store.dragging;
  const messages = dragging?.what === "messages";
  useEffect(() => {
    if (!messages) return;
    return followPointer((at) => {
      const el = ghost.current;
      if (el) el.style.transform = `translate(${at.x + 14}px, ${at.y + 10}px)`;
    });
  }, [messages]);
  if (dragging?.what !== "messages") return null;
  const first = dragging.ids[0];
  const one = dragging.ids.length === 1 ? store.timeline.messages.find((m) => m.id === first) : undefined;
  const label = one ? (one.content.kind === "text" ? one.content.text : one.content.file.name) : counted(dragging.ids.length, "message", "messages");
  return (
    <div className="drag-ghost" ref={ghost} aria-hidden="true">
      <Icon name={dragging.ids.length > 1 ? "copy" : "chat"} />
      <span className="drag-ghost-label">{label}</span>
    </div>
  );
}

/** Over the page while files from Explorer are dragged anywhere but a sidebar entry. */
function DropOverlay() {
  const store = useStore();
  if (store.dragging?.what !== "files" || store.dragOver !== null) return null;
  return (
    <div className="drop" aria-hidden="true">
      <span className="drop-label">
        <Icon name="drop" size={20} />
        <span>
          Send to {recipientName(store.conversation, store.devices)}
          {store.conversation.kind === "with" && " · " + store.conversation.device.slice(0, 8)}
        </span>
      </span>
    </div>
  );
}

function useShortcuts(store: Store) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented && store.selection.ids.size > 0 && !document.querySelector("dialog[open]")) {
        store.clearSelection();
        return;
      }
      if (!e.ctrlKey || e.altKey || e.metaKey || e.defaultPrevented || e.isComposing) return;
      if (document.querySelector("dialog[open], [role=menu]")) return;
      const key = e.key.toLowerCase();
      if (key === "c" && !e.shiftKey && store.page === "chat" && !store.search.trim()) {
        if (window.getSelection()?.toString()) return;
        if (e.target instanceof Element && e.target.closest("input, textarea, [contenteditable]")) return;
        const action = selectionCopy(store);
        if (!action) return;
        e.preventDefault();
        action.copy().catch((error: unknown) => store.report(userText(error)));
        return;
      }
      const digit = Number(key);
      if (key === "f") {
        e.preventDefault();
        document.getElementById(searchFieldId)?.focus();
      } else if (key === "o") {
        e.preventDefault();
        store.go("chat");
        store.attachFiles().catch((failure: unknown) => store.report(userText(failure)));
      } else if (Number.isInteger(digit) && digit >= 1 && digit <= entryShortcuts) {
        const device = store.otherDevices[digit - 2];
        if (digit !== 1 && !device) return;
        e.preventDefault();
        store.open(device ? withDevice(device.id) : everyone);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [store]);
}

/** Files from Explorer go to the targeted conversation or, outside the entries, to the open one. */
function useFileDrops(store: Store) {
  useEffect(() => {
    let stop: (() => void) | undefined;
    let gone = false;
    store.host
      .onDrag((drag) => {
        if (store.draggingOut) return;
        if (drag.kind === "leave") return store.endDrag();
        const place = entryAt(drag.at.x, drag.at.y);
        if (place.kind === "thisDevice") return store.endDrag();
        const target = place.kind === "conversation" ? place.conversation : null;
        if (drag.kind === "over") store.dragFilesOver(target);
        else void store.dropFiles(drag.paths, target);
      })
      .then(
        (unlisten) => {
          if (gone) unlisten();
          else stop = unlisten;
        },
        (failure: unknown) => store.report(`Files dropped on the window cannot be sent. ${userText(failure)}`),
      );
    return () => {
      gone = true;
      stop?.();
    };
  }, [store]);
}

/** The user may have changed the network or the firewall while the window was in the background. */
function useFirewallOnFocus(store: Store) {
  useEffect(() => {
    const onFocus = () => void store.refreshFirewall();
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [store]);
}

function Main() {
  const store = useStore();
  useShortcuts(store);
  useFileDrops(store);
  useFirewallOnFocus(store);
  const classes = ["window", store.dragging?.what === "messages" ? "is-dragging-messages" : ""].filter(Boolean).join(" ");
  return (
    <div className={classes}>
      <Sidebar />
      <main className="main">
        <Header />
        <Problems />
        <div className="page">
          <Page />
        </div>
        <DropOverlay />
      </main>
      {store.viewing && <Viewer />}
      <DragGhost />
    </div>
  );
}
