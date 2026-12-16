import { Icon } from "../controls/Icon";
import { useStore } from "../useStore";

/**
 * While Windows Firewall keeps other devices out: why, and for the one case selfEcho can fix
 * itself, the button that asks Windows. It goes once the firewall reads open again.
 */
export function FirewallBanner() {
  const store = useStore();
  const firewall = store.firewall;
  if (firewall?.kind !== "blocked") return null;
  const waiting = store.allowingFirewall;
  return (
    <div className="firewall infobar infobar-warning" role="alert">
      <Icon name="shield" className="infobar-icon" />
      <div className="firewall-text">
        <p className="infobar-text selectable">{firewall.text}</p>
        {store.firewallError !== null && <p className="inline-error selectable">{store.firewallError}</p>}
      </div>
      {firewall.fix === "allow" && (
        <button type="button" className="button small accent" disabled={waiting} onClick={() => void store.allowFirewall()}>
          {waiting ? "Waiting for permission…" : "Allow"}
        </button>
      )}
    </div>
  );
}
