import { useEffect, useState } from "react";
import type { Message } from "../../bindings";
import { day, directMark, time } from "../../model/format";
import { userText } from "../../model/userText";
import { Icon, type IconName } from "../controls/Icon";
import { EmptyState, InfoBar, InlineError, Menu, Spinner } from "../controls/controls";
import { copyActions, copyMenu, fileMenu, imageTextMenu } from "../messages/copy";
import { kindIcons } from "../messages/MessageView";
import { useAttempt, useStore } from "../useStore";

/** Waits for a pause in typing before asking the core. */
const typingPause = 200;

/** Messages, file names and text in images that contain every word, newest first. */
export function SearchPage({ words }: { words: string }) {
  const store = useStore();
  const [found, setFound] = useState<{ words: string; results: Message[] } | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    // A message that expires while the core searches can still be in its answer.
    const gone = new Set<string>();
    const stopListening = store.onExpired((ids) => ids.forEach((id) => gone.add(id)));
    const timer = setTimeout(() => {
      store.find(words).then(
        (results) => {
          if (!current) return;
          setFound({ words, results: results.filter((message) => !gone.has(message.id)) });
          setError(null);
        },
        (failure: unknown) => {
          if (current) {
            setFound(null);
            setError(userText(failure));
          }
        },
      );
    }, typingPause);
    return () => {
      current = false;
      clearTimeout(timer);
      stopListening();
    };
  }, [store, words, store.searchRevision]);

  useEffect(
    () =>
      store.onExpired((ids) =>
        setFound((now) =>
          now === null
            ? now
            : { ...now, results: now.results.filter((message) => !ids.includes(message.id)) },
        ),
      ),
    [store],
  );

  return (
    <div className="search-page">
      {error !== null && <InfoBar tone="error" text={error} onDismiss={() => setError(null)} />}
      {found === null && error === null && (
        <div className="older">
          <Spinner label="Searching" />
        </div>
      )}
      {found !== null && found.results.length === 0 && (
        <EmptyState icon="search" title={`No results for “${found.words}”`} text="Check the spelling or try other words." />
      )}
      {found !== null && found.results.length > 0 && (
        <>
          <p className="results-count" role="status">
            {found.results.length === 1 ? "1 result" : `${found.results.length} results`}
          </p>
          <ul className="rows" aria-label="Search results">
            {found.results.map((message) => (
              <li key={message.id}>
                <Result message={message} />
              </li>
            ))}
          </ul>
        </>
      )}
    </div>
  );
}

function Result({ message }: { message: Message }) {
  const store = useStore();
  const tries = useAttempt();
  const [menuAt, setMenuAt] = useState<{ x: number; y: number } | null>(null);
  const actions = [...copyMenu(copyActions(store, message), tries), ...fileMenu(store, message, tries), ...imageTextMenu(store, message, tries)];
  const content = message.content;
  let icon: IconName = "chat";
  let summary: string;
  let detail: string | null = null;
  let where = "Shows it in All";
  if (content.kind === "text") {
    summary = content.text;
  } else {
    const file = content.file;
    icon = kindIcons[file.kind];
    summary = file.name;
    detail = file.image?.text?.replaceAll("\n", " / ") ?? null;
    if (file.image) where = "Opens the image";
    else if (file.kind === "video") where = "Plays the video";
  }
  const mark = directMark(message);
  return (
    <>
      <button
        type="button"
        className="row result"
        title={where}
        onClick={() => void store.goTo(message)}
        onContextMenu={(e) => {
          e.preventDefault();
          if (actions.length > 0) setMenuAt({ x: e.clientX, y: e.clientY });
        }}
      >
        <Icon name={icon} size={20} className="file-icon" />
        <span className="row-text">
          <span className="result-meta">
            {message.fromName}, {day(message.atMs)} {time(message.atMs)}
            {mark !== null && <span className="direct-mark">, {mark}</span>}
          </span>
          <span className="result-summary">{summary}</span>
          {detail !== null && <span className="row-description result-detail">{detail}</span>}
        </span>
      </button>
      {menuAt && actions.length > 0 && (
        <Menu at={menuAt} label="Search result" sections={[{ items: actions }]} onClose={() => setMenuAt(null)} />
      )}
      {store.recognizing.has(message.id) && <span role="status">Recognizing text…</span>}
      <InlineError text={store.ocrErrors.get(message.id) ?? tries.error} />
    </>
  );
}
