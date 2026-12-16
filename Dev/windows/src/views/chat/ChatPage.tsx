import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { day, platformName } from "../../model/format";
import { sections } from "../../model/grouping";
import { EmptyState, InfoBar, Spinner } from "../controls/controls";
import { Icon } from "../controls/Icon";
import { useStore } from "../useStore";
import { Composer } from "./Composer";
import { MessageGroupView } from "./MessageGroupView";

/** Within this many pixels of the end counts as at the end. */
const nearEnd = 40;
/** Older messages are asked for this far before the top comes into view. */
const olderMargin = 240;

function messageNode(scroller: HTMLElement, id: string) {
  return scroller.querySelector<HTMLElement>(`[data-message-id="${CSS.escape(id)}"]`);
}

/**
 * The conversation. It follows new messages while the user is at the bottom and stays put when they
 * have scrolled up, offering a way back down instead. Older pages load at the top without moving
 * what is in view.
 */
export function ChatPage() {
  const store = useStore();
  const timeline = store.chat;
  const scroller = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const atBottom = useRef(true);
  /** Paging back waits until the first page has been shown from its bottom. */
  const settled = useRef(false);
  const shown = useRef<{ firstId?: string; lastId?: string; lastAt?: number }>({});
  /** The message that was first in view when older ones were asked for, and how far down it was. */
  const anchor = useRef<{ id: string; offset: number } | null>(null);
  const [away, setAway] = useState(false);
  const [unseen, setUnseen] = useState(0);
  const [found, setFound] = useState<string | null>(null);
  const days = useMemo(() => sections(timeline.messages), [timeline.messages]);

  const measure = () => {
    const el = scroller.current;
    if (!el) return;
    const bottom = el.scrollHeight - el.scrollTop - el.clientHeight < nearEnd;
    atBottom.current = bottom;
    setAway(!bottom);
    if (bottom) setUnseen(0);
  };

  const loadOlderIfNear = () => {
    const el = scroller.current;
    if (!el || !settled.current || store.focus !== null) return;
    if (!timeline.isLoaded || !timeline.hasOlder || timeline.isLoadingOlder || timeline.loadError !== null) return;
    if (el.scrollTop > olderMargin) return;
    const first = timeline.messages[0];
    const node = first && messageNode(el, first.id);
    if (first && node) {
      anchor.current = { id: first.id, offset: node.getBoundingClientRect().top - el.getBoundingClientRect().top };
    }
    void store.loadOlder(timeline);
  };

  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const messages = timeline.messages;
    const first = messages[0];
    const last = messages.at(-1);
    const before = shown.current;
    if (!settled.current) {
      if (timeline.isLoaded) {
        if (store.focus === null) el.scrollTop = el.scrollHeight;
        settled.current = true;
      }
    } else {
      const kept = anchor.current;
      if (kept && first?.id !== before.firstId) {
        const node = messageNode(el, kept.id);
        if (node) el.scrollTop += node.getBoundingClientRect().top - el.getBoundingClientRect().top - kept.offset;
      }
      if (!timeline.isLoadingOlder) anchor.current = null;
      if (last && before.lastAt !== undefined && last.id !== before.lastId && last.atMs >= before.lastAt) {
        if (atBottom.current || last.isMine) el.scrollTop = el.scrollHeight;
        else setUnseen((n) => n + 1);
      }
    }
    shown.current = { firstId: first?.id, lastId: last?.id, lastAt: last?.atMs };
  }, [timeline.messages, timeline.isLoaded, timeline.isLoadingOlder, store.focus]);

  // A card that grows, an image row that appears or a taller message field keeps the end in view.
  useEffect(() => {
    const el = scroller.current;
    const inner = content.current;
    if (!el || !inner) return;
    const observer = new ResizeObserver(() => {
      if (atBottom.current && settled.current) el.scrollTop = el.scrollHeight;
    });
    observer.observe(el);
    observer.observe(inner);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    loadOlderIfNear();
  });

  useEffect(() => {
    const id = store.focus;
    const el = scroller.current;
    if (id === null || !el) return;
    const node = messageNode(el, id);
    if (!node) return;
    node.scrollIntoView({ block: "center" });
    settled.current = true;
    setFound(id);
    store.focused();
  }, [store, store.focus, timeline.messages]);

  useEffect(() => {
    if (found === null) return;
    const timer = setTimeout(() => setFound(null), 2000);
    return () => clearTimeout(timer);
  }, [found]);

  const toBottom = () => {
    const el = scroller.current;
    if (el) el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
  };

  const alone = store.devices.length === 1;
  const thisPlatform = store.thisDevice?.platform;
  return (
    <div className="chat">
      <div className="chat-view">
        <div
          className="chat-scroll"
          ref={scroller}
          onScroll={() => {
            measure();
            loadOlderIfNear();
          }}
          tabIndex={-1}
        >
          <div className="chat-content" ref={content} role="region" aria-label="Messages">
            {alone && thisPlatform && (
              <div className="card first-run">
                <Icon name="devices" size={32} className="first-run-icon" />
                <div className="first-run-text">
                  <h2>Only this {platformName(thisPlatform)} so far</h2>
                  <p>
                    Add your other computers and your phone. Everything you send here then arrives on all of them, and
                    messages already here go to them too.
                  </p>
                  <button type="button" className="button accent" onClick={() => store.go("addDevice")}>
                    Add a device
                  </button>
                </div>
              </div>
            )}
            {timeline.isLoadingOlder && (
              <div className="older">
                <Spinner label="Loading older messages" />
              </div>
            )}
            {timeline.loadError !== null && (
              <InfoBar
                tone="error"
                text={timeline.loadError}
                onDismiss={() => store.clearLoadError(timeline)}
                action={{
                  label: "Try again",
                  run: () => {
                    store.clearLoadError(timeline);
                    void (timeline.isLoaded ? store.loadOlder(timeline) : store.loadNewest(timeline));
                  },
                }}
              />
            )}
            {!timeline.isLoaded && timeline.loadError === null && (
              <div className="older">
                <Spinner label="Loading messages" />
              </div>
            )}
            {timeline.isLoaded && timeline.messages.length === 0 && !alone && (
              <EmptyState icon="chat" title="No messages yet" text="Everything you send here arrives on every device." />
            )}
            {days.map((section) => (
              <section className="day" key={section.id} aria-label={day(section.dayMs)}>
                <h2 className="day-title">{day(section.dayMs)}</h2>
                {section.groups.map((group) => (
                  <MessageGroupView key={group.id} group={group} found={found} />
                ))}
              </section>
            ))}
          </div>
        </div>
        {away && (
          <button type="button" className="button accent newest" title="Go to the newest message" onClick={toBottom}>
            <Icon name="down" />
            {unseen > 0 ? `${unseen} new` : "Latest"}
          </button>
        )}
      </div>
      <Composer />
    </div>
  );
}
