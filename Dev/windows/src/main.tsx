import { createRoot } from "react-dom/client";
import type { Host } from "./host/host";
import { tauriHost } from "./host/tauriHost";
import { Store } from "./model/store";
import { userText } from "./model/userText";
import { App, CouldNotStart } from "./views/App";
import "./styles/tokens.css";
import "./styles/base.css";
import "./styles/controls.css";
import "./styles/frame.css";
import "./styles/chat.css";
import "./styles/lists.css";
import "./styles/viewer.css";
import "./styles/settings.css";

async function connect(): Promise<Host> {
  // A production build replaces `import.meta.env.DEV` with false, which drops this branch and the
  // demo with it.
  if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
    const { demoHost } = await import("./host/demo/demoHost");
    return demoHost(new URLSearchParams(window.location.search));
  }
  return tauriHost();
}

const element = document.getElementById("root");
if (!element) throw new Error("index.html has no #root.");
const root = createRoot(element);

connect().then(
  (host) => {
    const store = new Store(host);
    root.render(<App store={store} />);
    void store.start();
  },
  (failure: unknown) => root.render(<CouldNotStart text={userText(failure)} />),
);
