import { useState } from "react";
import type { Device } from "../../bindings";
import { deviceStatus } from "../../model/format";
import { PlatformIcon } from "../controls/Icon";
import { Dialog, InlineError } from "../controls/controls";
import { useAttempt, useStore } from "../useStore";

/** The other devices in the group, each of which can be taken out of it. */
export function DevicesSection() {
  const store = useStore();
  const tries = useAttempt();
  const [removing, setRemoving] = useState<Device | null>(null);
  const others = store.otherDevices;
  return (
    <section className="settings-section" aria-labelledby="devices">
      <h2 id="devices">Devices</h2>
      {others.length === 0 && <p className="row-description">No other devices yet. Add one from Add a device.</p>}
      <InlineError text={tries.error} />
      <ul className="rows">
        {others.map((device) => (
          <li className="row" key={device.id}>
            <PlatformIcon platform={device.platform} size={20} />
            <span className="row-text">
              <span className="row-title">{device.name}</span>
              <span className="row-description">{deviceStatus(device)}</span>
            </span>
            <button type="button" className="button danger" aria-label={`Remove ${device.name}`} onClick={() => setRemoving(device)}>
              Remove
            </button>
          </li>
        ))}
      </ul>
      {removing && (
        <Dialog label={`Remove ${removing.name}?`} className="confirm" onClose={() => setRemoving(null)}>
          <div className="confirm-body">
            <h2>Remove {removing.name}?</h2>
            <p>{removing.name} leaves the group on every device and gets no more messages. Messages it sent stay.</p>
          </div>
          <div className="confirm-buttons">
            <button
              type="button"
              className="button accent danger-fill"
              onClick={() => {
                const id = removing.id;
                setRemoving(null);
                tries.attempt(() => store.removeDevice(id));
              }}
            >
              Remove {removing.name}
            </button>
            <button type="button" className="button" data-autofocus onClick={() => setRemoving(null)}>
              Cancel
            </button>
          </div>
        </Dialog>
      )}
    </section>
  );
}
