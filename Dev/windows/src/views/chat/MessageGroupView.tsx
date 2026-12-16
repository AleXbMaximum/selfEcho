import type { Message } from "../../bindings";
import { delivery, directMark, time } from "../../model/format";
import type { MessageGroup } from "../../model/grouping";
import { PlatformIcon } from "../controls/Icon";
import { MessageView } from "../messages/MessageView";
import { useStore } from "../useStore";

/**
 * A sender's run of messages to the same recipients: the sender's name and time above, or for this
 * device, the time and delivery below. Where everyone's messages show, a direct run says whom it
 * is for; `marked` is that case.
 */
export function MessageGroupView({ group, found, marked }: { group: MessageGroup; found: string | null; marked: boolean }) {
  const store = useStore();
  const platform = store.devices.find((d) => d.id === group.from)?.platform;
  const first = group.messages[0];
  const mark = marked && first ? directMark(first) : null;
  const footer = (message: Message, isLast: boolean) => {
    const parts = isLast ? [time(message.atMs), mark] : [];
    parts.push(delivery(message.waitingFor, store.deviceName));
    const line = parts.filter((part): part is string => part !== null);
    return line.length === 0 ? null : line;
  };
  return (
    <section className={group.isMine ? "group is-mine" : "group"} aria-label={group.isMine ? "Sent from this device" : `From ${group.fromName}`}>
      {!group.isMine && (
        <header className={platform ? `group-header device-${platform}` : "group-header"}>
          {platform && <PlatformIcon platform={platform} size={14} />}
          <span className="group-name">{group.fromName}</span>
          <span className="group-time">{time(group.atMs)}</span>
          {mark !== null && <span className="direct-mark">{mark}</span>}
        </header>
      )}
      {group.messages.map((message, index) => {
        const line = group.isMine ? footer(message, index === group.messages.length - 1) : null;
        return (
          <div className="group-item" key={message.id}>
            <MessageView message={message} found={found === message.id} />
            {line && (
              <p className="message-footer">
                {line.map((part) => (
                  <span key={part} className={part === mark ? "direct-mark" : undefined}>
                    {part}
                  </span>
                ))}
              </p>
            )}
          </div>
        );
      })}
    </section>
  );
}
