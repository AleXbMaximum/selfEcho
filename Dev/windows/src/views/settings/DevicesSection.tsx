import { useState } from "react";
import type { Device } from "../../bindings";
import { deviceDetails } from "../../model/format";
import { PlatformIcon } from "../controls/Icon";
import { RemoveDeviceDialog } from "../pairing/RemoveDeviceDialog";
import { useStore } from "../useStore";

function DeviceRow({ device }: { device: Device }) {
  const [removing, setRemoving] = useState(false);
  return (
    <li className="row">
      <PlatformIcon platform={device.platform} size={20} />
      <span className="row-text">
        <span className="row-title">{device.name}</span>
        <span className="row-description device-details">{deviceDetails(device)}</span>
      </span>
      <button
        type="button"
        className="button danger"
        aria-label={`Remove ${device.name}`}
        aria-description={deviceDetails(device)}
        onClick={() => setRemoving(true)}
      >
        Remove
      </button>
      {removing && <RemoveDeviceDialog device={device} onClose={() => setRemoving(false)} />}
    </li>
  );
}

/** The other devices in the group, each of which can be taken out of it. */
export function DevicesSection() {
  const others = useStore().otherDevices;
  return (
    <section className="settings-section" aria-labelledby="devices">
      <h2 id="devices">Devices</h2>
      {others.length === 0 && <p className="row-description">No other devices yet. Add one from Add a device.</p>}
      <ul className="rows">
        {others.map((device) => <DeviceRow device={device} key={device.id} />)}
      </ul>
    </section>
  );
}
