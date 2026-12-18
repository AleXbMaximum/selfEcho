import { useState } from "react";
import type { Conversation, Device } from "../../bindings";
import { conversationKey, everyone, sameConversation, withDevice } from "../../model/conversation";
import { deviceDetails, deviceIP, deviceStatus } from "../../model/format";
import type { PageId } from "../../model/store";
import { Icon, type IconName, PlatformIcon } from "../controls/Icon";
import { InlineError, Menu } from "../controls/controls";
import { RemoveDeviceDialog } from "../pairing/RemoveDeviceDialog";
import { useAttempt, useStore } from "../useStore";

/** Ctrl and a digit open the entries in order: Ctrl+1 is All, Ctrl+2 the first peer. */
export const entryShortcuts = 9;

function NavItem({ page, icon, label }: { page: PageId; icon: IconName; label: string }) {
  const store = useStore();
  const current = store.page === page && store.search.trim() === "";
  return (
    <button type="button" className="nav-item" aria-current={current ? "page" : undefined} onClick={() => store.go(page)}>
      <Icon name={icon} />
      <span className="nav-label">{label}</span>
    </button>
  );
}

/** A dot for the state the core reports: online, away with messages to catch up, or away. */
export function dotClass(device: Device) {
  if (device.online) return "dot dot-online";
  return device.behind > 0 ? "dot dot-behind" : "dot dot-away";
}

function EntryLabel({ device, target = false }: { device: Device | null; target?: boolean }) {
  const status = target ? (device ? "Drop to send · " + device.id.slice(0, 8) : "Drop to send to everyone") : device ? deviceStatus(device) : null;
  return (
    <>
      <span className="entry-icon">
        {device ? <PlatformIcon platform={device.platform} size={20} /> : <Icon name="chat" size={20} />}
        {device && <span className={`${dotClass(device)} entry-dot`} aria-hidden="true" />}
      </span>
      <span className="entry-text">
        <span className="entry-name">{device?.name ?? "All"}</span>
        {status !== null && <span className="entry-status">{status}</span>}
        {device && <span className="entry-ip">{deviceIP(device)}</span>}
      </span>
    </>
  );
}

/**
 * Opens its conversation, and takes what is dragged onto it: files for that device, or messages
 * from another conversation. `device` is `null` for All.
 */
function Entry({ conversation, device, position }: { conversation: Conversation; device: Device | null; position: number }) {
  const store = useStore();
  const [menuAt, setMenuAt] = useState<{ x: number; y: number } | null>(null);
  const tries = useAttempt();
  const [removing, setRemoving] = useState(false);
  const open = store.page === "chat" && store.search.trim() === "" && sameConversation(store.conversation, conversation);
  const dragging = store.dragging !== null;
  const takes = dragging && store.takesDrop(conversation);
  const target = takes && store.dragOver !== null && sameConversation(store.dragOver, conversation);
  const classes = ["entry", target ? "is-target" : "", dragging && !takes ? "refuses" : ""].filter(Boolean).join(" ");
  const shortcut = position < entryShortcuts ? ` (Ctrl+${position + 1})` : "";
  return (
    <li className={device ? "peer-entry" : undefined} data-conversation={conversationKey(conversation)}>
      <button
        type="button"
        className={classes}
        aria-current={open ? "page" : undefined}
        title={device ? `Messages with ${device.name} only${shortcut}` : `Everything, to and from every device${shortcut}`}
        onClick={() => store.open(conversation)}
        onContextMenu={(e) => {
          if (!device) return;
          e.preventDefault();
          setMenuAt({ x: e.clientX, y: e.clientY });
        }}
      >
        <EntryLabel device={device} target={target} />
      </button>
      {device && (
        <button
          type="button"
          className="icon-button small entry-more"
          aria-label={`Manage ${device.name}`}
          aria-description={deviceDetails(device)}
          title={`Manage ${device.name}\n${deviceDetails(device)}`}
          aria-haspopup="menu"
          aria-expanded={menuAt !== null}
          onClick={(e) => {
            const box = e.currentTarget.getBoundingClientRect();
            setMenuAt({ x: box.left, y: box.bottom });
          }}
        >
          <Icon name="more" />
        </button>
      )}
      {device && menuAt && (
        <Menu
          at={menuAt}
          label={device.name}
          sections={[
            { items: [
              ...(device.ip ? [{ label: device.online ? "Copy IP address" : "Copy last IP address", run: () => tries.attempt(() => store.copy(device.ip!)) }] : []),
              { label: "Copy device ID", run: () => tries.attempt(() => store.copy(device.id)) },
            ] },
            { items: [{ label: "Remove device…", danger: true, run: () => setRemoving(true) }] },
          ]}
          onClose={() => setMenuAt(null)}
        />
      )}
      <InlineError text={tries.error} />
      {device && removing && <RemoveDeviceDialog device={device} onClose={() => setRemoving(false)} />}
    </li>
  );
}

function PausedLine() {
  const store = useStore();
  const tries = useAttempt();
  return (
    <div className="paused" role="status">
      <p className="paused-text">
        <Icon name="pause" className="paused-icon" />
        Paused. Messages you send go out when you resume.
      </p>
      <button type="button" className="button small" onClick={() => tries.attempt(() => store.setPaused(false))}>
        Resume
      </button>
      <InlineError text={tries.error} />
    </div>
  );
}

/** Only conversations take drops and have keyboard shortcuts. */
export function Sidebar() {
  const store = useStore();
  const local = store.thisDevice;
  const others = store.otherDevices;
  return (
    <nav className="sidebar" aria-label="Conversations">
      <ul className="entries">
        <Entry conversation={everyone} device={null} position={0} />
      </ul>
      {store.devices.length > 0 && (
        <>
          <h2 className="nav-heading" id="devices-heading">
            Devices
          </h2>
          <ul className="entries" aria-labelledby="devices-heading">
            {local && (
              <li className="entry" data-this-device title={`${local.name}\n${deviceDetails(local)}`}>
                <EntryLabel device={local} />
              </li>
            )}
            {others.map((device, index) => (
              <Entry key={device.id} conversation={withDevice(device.id)} device={device} position={index + 1} />
            ))}
          </ul>
        </>
      )}
      <div className="sidebar-end">
        {store.paused && <PausedLine />}
        <NavItem page="addDevice" icon="plus" label="Add a device" />
        <NavItem page="settings" icon="settings" label="Settings" />
      </div>
    </nav>
  );
}
