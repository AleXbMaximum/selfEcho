import { useEffect, useState } from "react";
import type { Message } from "../../bindings";
import { day, directMark, time } from "../../model/format";
import { userText } from "../../model/userText";
import { Icon, type IconName } from "../controls/Icon";
import { EmptyState, InfoBar, Spinner } from "../controls/controls";
import { kindIcons } from "../messages/MessageView";
import { useStore } from "../useStore";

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
          if (current) setError(userText(failure));
        },
      );
    }, typingPause);
    return () => {
      current = false;
      clearTimeout(timer);
      stopListening();
    };
  }, [store, words]);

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
    <button type="button" className="row result" title={where} onClick={() => void store.goTo(message)}>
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
  );
}
