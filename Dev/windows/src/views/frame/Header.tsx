import type { Activity, Filter } from "../../bindings";
import { conversationTitle } from "../../model/conversation";
import { activityPhrase, deviceStatus, filterName, spaceUsed } from "../../model/format";
import type { Store } from "../../model/store";
import { userText } from "../../model/userText";
import { Icon, type IconName } from "../controls/Icon";
import { useStore } from "../useStore";
import { dotClass } from "./Sidebar";

export const searchFieldId = "search";

const filters: readonly Filter[] = ["everything", "images", "videos", "pdfs", "otherFiles"];

function title(store: Store) {
  if (store.search.trim() !== "") return "Search";
  switch (store.page) {
    case "chat":
      return conversationTitle(store.conversation, store.devices) ?? "All";
    case "settings":
      return "Settings";
    case "addDevice":
      return "Add a device";
  }
}

/** The picture beside the phrase: what moves, what waits, or that nothing does. */
function activityIcon(activity: Activity, paused: boolean): IconName {
  if (activity.receiving.files > 0 || activity.sending.files > 0) return "transfer";
  if (paused) return "pause";
  return activity.undelivered > 0 ? "clock" : "check";
}

/** What this device is doing for the group, and the space its files take. Both are about this device, whichever conversation is open. */
function Facts() {
  const store = useStore();
  const activity = store.activity;
  const phrase = activity === null ? null : activityPhrase(activity, store.paused);
  const space = store.totals && store.settings ? spaceUsed(store.totals.folderBytes, store.settings.folderLimit) : null;
  if (activity === null && space === null) return null;
  return (
    <p className="facts">
      {activity !== null && phrase !== null && (
        <span className="fact fact-activity" title={phrase}>
          <Icon name={activityIcon(activity, store.paused)} size={14} />
          <span className="fact-text">{phrase}</span>
        </span>
      )}
      {space !== null && (
        <span className="fact" title={`Space selfEcho's files take in its folder on this device: ${space}`}>
          <Icon name="drive" size={14} />
          <span className="fact-text">{space}</span>
        </span>
      )}
    </p>
  );
}

function FilterBar() {
  const store = useStore();
  return (
    <div className="selector filter-bar" role="group" aria-label="Show">
      {filters.map((filter) => (
        <button
          key={filter}
          type="button"
          className="selector-item"
          aria-pressed={store.filter === filter}
          onClick={() => store.setFilter(filter)}
        >
          {filterName(filter)}
        </button>
      ))}
    </div>
  );
}

export function Header() {
  const store = useStore();
  const onTimeline = store.page === "chat" && store.search.trim() === "";
  const open = store.conversation;
  const device = onTimeline && open.kind === "with" ? store.devices.find((d) => d.id === open.device) : undefined;
  return (
    <header className="header">
      <div className="header-row">
        <div className="header-heading">
          <h1 className="header-title">{title(store)}</h1>
          {device && (
            <span className="header-status">
              <span className={dotClass(device)} aria-hidden="true" />
              {deviceStatus(device)}
            </span>
          )}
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
      </div>
      <Facts />
      {onTimeline && <FilterBar />}
    </header>
  );
}
