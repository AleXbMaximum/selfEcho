import type { Message } from "../../bindings";
import { delivery, time } from "../../model/format";
import type { MessageGroup } from "../../model/grouping";
import { PlatformIcon } from "../controls/Icon";
import { MessageView } from "../messages/MessageView";
import { useStore } from "../useStore";

/** A sender's run of messages: their name and time above, or for this device, the time and delivery below. */
export function MessageGroupView({ group, found }: { group: MessageGroup; found: string | null }) {
  const store = useStore();
  const platform = store.devices.find((d) => d.id === group.from)?.platform;
  const footer = (message: Message, isLast: boolean) => {
    const waiting = delivery(message.waitingFor, store.deviceName);
    if (isLast) return waiting ? `${time(message.atMs)}. ${waiting}` : time(message.atMs);
    return waiting;
  };
  return (
    <section className={group.isMine ? "group is-mine" : "group"} aria-label={group.isMine ? "Sent from this device" : `From ${group.fromName}`}>
      {!group.isMine && (
        <header className={platform ? `group-header device-${platform}` : "group-header"}>
          {platform && <PlatformIcon platform={platform} size={14} />}
          <span className="group-name">{group.fromName}</span>
          <span className="group-time">{time(group.atMs)}</span>
        </header>
      )}
      {group.messages.map((message, index) => {
        const line = group.isMine ? footer(message, index === group.messages.length - 1) : null;
        return (
          <div className="group-item" key={message.id}>
            <MessageView message={message} found={found === message.id} />
            {line && <p className="message-footer">{line}</p>}
          </div>
        );
      })}
    </section>
  );
}
