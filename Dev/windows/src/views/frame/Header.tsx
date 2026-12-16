import { groupSummary, spaceUsed } from "../../model/format";
import type { Store } from "../../model/store";
import { userText } from "../../model/userText";
import { Icon } from "../controls/Icon";
import { useStore } from "../useStore";

export const searchFieldId = "search";

function heading(store: Store): { title: string; subtitle: string | null } {
  if (store.search.trim() !== "") return { title: "Search", subtitle: null };
  switch (store.page) {
    case "chat":
      return { title: "Everyone", subtitle: store.devices.length > 0 ? groupSummary(store.devices) : null };
    case "images": {
      const count = store.totals?.images;
      return { title: "Images", subtitle: count === undefined ? null : count === 1 ? "1 image" : `${count} images` };
    }
    case "files":
      return {
        title: "Files",
        subtitle: store.totals ? spaceUsed(store.totals, store.settings, store.thisDevice?.platform) : null,
      };
    case "settings":
      return { title: "Settings", subtitle: null };
    case "addDevice":
      return { title: "Add a device", subtitle: null };
  }
}

export function Header() {
  const store = useStore();
  const { title, subtitle } = heading(store);
  return (
    <header className="header">
      <div className="header-titles">
        <h1 className="header-title">{title}</h1>
        {subtitle !== null && <span className="header-subtitle">{subtitle}</span>}
      </div>
      <label className="search">
        <Icon name="search" className="search-icon" />
        <input
          id={searchFieldId}
          type="search"
          value={store.search}
          placeholder="Messages, files, text in images"
          aria-label="Search messages, files and text in images"
          autoComplete="off"
          spellCheck={false}
          onChange={(e) => store.setSearch(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape" && store.search !== "") {
              e.preventDefault();
              store.setSearch("");
            }
          }}
        />
      </label>
      <button
        type="button"
        className="button header-folder"
        title="Open the folder where selfEcho saves files"
        aria-label="Open folder"
        onClick={() => store.openFolder().catch((failure: unknown) => store.report(userText(failure)))}
      >
        <Icon name="folder" />
        <span className="wide-only">Open folder</span>
      </button>
    </header>
  );
}
