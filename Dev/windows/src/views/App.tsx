import { useEffect } from "react";
import type { Store } from "../model/store";
import { userText } from "../model/userText";
import { ChatPage } from "./chat/ChatPage";
import { Icon } from "./controls/Icon";
import { InfoBar, Spinner } from "./controls/controls";
import { Header, searchFieldId } from "./frame/Header";
import { Sidebar } from "./frame/Sidebar";
import { FilesPage } from "./library/FilesPage";
import { ImagesPage } from "./library/ImagesPage";
import { Viewer } from "./library/Viewer";
import { AddDevicePage } from "./pairing/AddDevicePage";
import { SearchPage } from "./search/SearchPage";
import { SettingsPage } from "./settings/SettingsPage";
import { StoreContext, useStore } from "./useStore";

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
    case "images":
      return <ImagesPage />;
    case "files":
      return <FilesPage />;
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

function useShortcuts(store: Store) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!e.ctrlKey || e.altKey || e.metaKey) return;
      const key = e.key.toLowerCase();
      if (key === "f") {
        e.preventDefault();
        document.getElementById(searchFieldId)?.focus();
      } else if (key === "o") {
        e.preventDefault();
        store.go("chat");
        store.attachFiles().catch((failure: unknown) => store.report(userText(failure)));
      } else if (key === "1" || key === "2" || key === "3") {
        e.preventDefault();
        store.go(key === "1" ? "chat" : key === "2" ? "images" : "files");
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [store]);
}

function Main() {
  const store = useStore();
  useShortcuts(store);
  return (
    <div className="window">
      <Sidebar />
      <main className="main">
        <Header />
        <Problems />
        <div className="page">
          <Page />
        </div>
        {store.dragging && (
          <div className="drop" aria-hidden="true">
            <span className="drop-label">
              <Icon name="drop" size={20} />
              Send to every device
            </span>
          </div>
        )}
      </main>
      {store.viewing && <Viewer />}
    </div>
  );
}
