import type { Device } from "../../bindings";
import { deviceDetails } from "../../model/format";
import { userText } from "../../model/userText";
import { Dialog } from "../controls/controls";
import { useStore } from "../useStore";

export function RemoveDeviceDialog({ device, onClose }: { device: Device; onClose: () => void }) {
  const store = useStore();
  const title = `Remove ${device.name} from the group?`;
  const remove = () => {
    onClose();
    store.removeDevice(device.id).catch((failure: unknown) => store.report(userText(failure)));
  };
  return (
    <Dialog label={title} className="confirm" onClose={onClose}>
      <div className="confirm-body">
        <h2>{title}</h2>
        <p className="device-details">{deviceDetails(device)}</p>
        <p>It will stop syncing with the group. Existing messages and files will stay. You can pair it again with a new code.</p>
      </div>
      <div className="confirm-buttons">
        <button type="button" className="button accent danger-fill" onClick={remove}>Remove</button>
        <button type="button" className="button" data-autofocus onClick={onClose}>Cancel</button>
      </div>
    </Dialog>
  );
}
