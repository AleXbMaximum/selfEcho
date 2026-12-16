import type { Device } from "../../bindings";
import { deviceStatus } from "../../model/format";
import type { PageId } from "../../model/store";
import { Icon, type IconName, PlatformIcon } from "../controls/Icon";
import { FileName, InlineError } from "../controls/controls";
import { useAttempt, useStore } from "../useStore";

function NavItem({ page, icon, label, count }: { page: PageId; icon: IconName; label: string; count?: number }) {
  const store = useStore();
  const current = store.page === page && store.search.trim() === "";
  return (
    <button
      type="button"
      className="nav-item"
      aria-current={current ? "page" : undefined}
      onClick={() => store.go(page)}
    >
      <Icon name={icon} />
      <span className="nav-label">{label}</span>
      {count !== undefined && <span className="nav-count">{count}</span>}
    </button>
  );
}

/** A dot for the state the core reports: here or online, away with messages to catch up, or away. */
function dotClass(device: Device) {
  if (device.isThis || device.online) return "dot dot-online";
  return device.behind > 0 ? "dot dot-behind" : "dot dot-away";
}

function DeviceRow({ device, folder }: { device: Device; folder: string | null }) {
  return (
    <li className="device">
      <PlatformIcon platform={device.platform} />
      <span className="device-text">
        <span className="device-name">{device.name}</span>
        <span className="device-status">
          <span className={dotClass(device)} aria-hidden="true" />
          {deviceStatus(device)}
        </span>
        {folder !== null && <FileName name={folder} className="mono device-folder" />}
      </span>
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

export function Sidebar() {
  const store = useStore();
  const totals = store.totals;
  return (
    <nav className="sidebar" aria-label="selfEcho">
      <div className="nav-group">
        <NavItem page="chat" icon="chat" label="Chat" />
        <NavItem page="images" icon="image" label="Images" count={totals?.images} />
        <NavItem page="files" icon="folder" label="Files" count={totals?.otherFiles} />
      </div>
      <h2 className="nav-heading">Devices</h2>
      <ul className="devices" aria-label="Devices">
        {store.devices.map((device) => (
          <DeviceRow key={device.id} device={device} folder={device.isThis ? (store.settings?.folder ?? null) : null} />
        ))}
      </ul>
      <div className="sidebar-end">
        {store.paused && <PausedLine />}
        <NavItem page="addDevice" icon="plus" label="Add a device" />
        <NavItem page="settings" icon="settings" label="Settings" />
      </div>
    </nav>
  );
}
