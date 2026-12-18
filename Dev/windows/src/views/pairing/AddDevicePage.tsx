import { useEffect, useId, useState } from "react";
import type { Invitation } from "../../bindings";
import { userText } from "../../model/userText";
import { InlineError, Spinner } from "../controls/controls";
import { useAttempt, useStore } from "../useStore";

type Mode = "invite" | "join";

/** Adding a device, from either side. Leaving the page stops showing the code. */
export function AddDevicePage() {
  const store = useStore();
  const [mode, setMode] = useState<Mode>("invite");
  const id = useId();

  useEffect(
    () => () => {
      store.stopInviting().catch((failure: unknown) => store.report(userText(failure)));
    },
    [store],
  );

  const choose = (next: Mode) => {
    setMode(next);
    if (next === "join") store.stopInviting().catch((failure: unknown) => store.report(userText(failure)));
  };

  const tabs: { mode: Mode; label: string }[] = [
    { mode: "invite", label: "Show a code" },
    { mode: "join", label: "Enter a code" },
  ];
  return (
    <div className="settings">
      <div className="settings-column pairing">
        <div className="selector" role="tablist" aria-label="Add a device">
          {tabs.map((tab) => (
            <button
              key={tab.mode}
              type="button"
              role="tab"
              id={`${id}-${tab.mode}`}
              aria-selected={mode === tab.mode}
              aria-controls={`${id}-panel`}
              tabIndex={mode === tab.mode ? 0 : -1}
              className="selector-item"
              onClick={() => choose(tab.mode)}
              onKeyDown={(e) => {
                if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
                  const next = mode === "invite" ? "join" : "invite";
                  choose(next);
                  document.getElementById(`${id}-${next}`)?.focus();
                }
              }}
            >
              {tab.label}
            </button>
          ))}
        </div>
        <div role="tabpanel" id={`${id}-panel`} aria-labelledby={`${id}-${mode}`}>
          {mode === "invite" ? <InviteView /> : <JoinView />}
        </div>
      </div>
    </div>
  );
}

function spaced(code: string) {
  return code.length === 6 ? `${code.slice(0, 3)} ${code.slice(3)}` : code;
}

function timeLeft(endsAtMs: number, now: number) {
  const seconds = Math.max(0, Math.ceil((endsAtMs - now) / 1000));
  return `Ends in ${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

function InviteView() {
  const store = useStore();
  const tries = useAttempt();
  const invitation = store.invitation;

  useEffect(() => {
    if (!store.invitation && !store.invitePending) tries.attempt(() => store.invite());
  }, [store, tries.attempt]);

  if (invitation) return <ShowingCode invitation={invitation.invitation} qrSvg={invitation.qrSvg} />;
  return (
    <div className="card pairing-card">
      {store.invitationOutcome !== null && <p className="pairing-outcome selectable">{store.invitationOutcome}</p>}
      <p className="row-description">Show a code here, then scan it with your iPhone or type it on your other computer.</p>
      <div>
        {store.invitePending ? (
          <Spinner label="Making a code" />
        ) : (
          <button type="button" className="button accent" onClick={() => tries.attempt(() => store.invite())}>
            Show a code
          </button>
        )}
      </div>
      <InlineError text={tries.error} />
    </div>
  );
}

function ShowingCode({ invitation, qrSvg }: { invitation: Invitation; qrSvg: string }) {
  const store = useStore();
  const [now, setNow] = useState(() => Date.now());
  const tries = useAttempt();

  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);

  return (
    <div className="pairing-showing">
      <div className="card code-card">
        <div className="qr" role="img" aria-label="QR code to join" dangerouslySetInnerHTML={{ __html: qrSvg }} />
        <p className="code selectable" aria-label={`Code ${invitation.code.split("").join(" ")}`}>
          {spaced(invitation.code)}
        </p>
        <p className="code-time" aria-live="off">
          {timeLeft(invitation.endsAtMs, now)}
        </p>
      </div>
      <p className="row-description">
        On iPhone, scan the code. On a computer, type the six digits. Pairing one device introduces it to all the others.
      </p>
      {invitation.address !== null && (
        <p className="row-description selectable">
          If the other device does not find this one, type this address there: <span className="mono">{invitation.address}</span>
        </p>
      )}
      <div>
        <button type="button" className="button" onClick={() => tries.attempt(() => store.stopInviting())}>
          Stop showing the code
        </button>
      </div>
      <InlineError text={tries.error} />
    </div>
  );
}

const atAddress = "address";

function JoinView() {
  const store = useStore();
  const [picked, setPicked] = useState<string | null>(null);
  const [code, setCode] = useState("");
  const [address, setAddress] = useState("");
  const [joining, setJoining] = useState(false);
  const [joined, setJoined] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const name = useId();

  // Every nearby device, not only those known to show a code: Windows does not pass on the change
  // when another device starts showing one. The core lists those that do first.
  const nearby = store.nearby;
  const target =
    picked !== null && (picked === atAddress || nearby.some((n) => n.id === picked)) ? picked : (nearby[0]?.id ?? atAddress);
  const digits = code.replace(/[０-９]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0xfee0)).replace(/\s/g, "");
  const invalid = /[^0-9]/.test(digits) || digits.length > 6;
  const canJoin = !joining && !invalid && digits.length === 6 && (target !== atAddress || address.trim() !== "");

  const join = () => {
    if (!canJoin) return;
    setJoining(true);
    setError(null);
    setJoined(null);
    const attempt = target === atAddress ? store.joinAddress(address.trim(), digits) : store.join(target, digits);
    attempt
      .then(
        (device) => {
          setJoined(`Joined ${device.name}'s group. Messages from the group arrive now.`);
          setCode("");
        },
        (failure: unknown) => setError(userText(failure)),
      )
      .finally(() => setJoining(false));
  };

  return (
    <form
      className="card pairing-card"
      onSubmit={(e) => {
        e.preventDefault();
        join();
      }}
    >
      <p className="row-description">
        On the device that is already in the group, open Add a device and show a code. Then choose that device here.
      </p>
      {nearby.length === 0 ? (
        <Spinner label="Looking for selfEcho on this network…" />
      ) : (
        <fieldset className="choices">
          <legend className="visually-hidden">Device to join</legend>
          {nearby.map((device) => (
            <label key={device.id} className="choice">
              <input type="radio" name={name} checked={target === device.id} onChange={() => setPicked(device.id)} />
              {device.isInviting ? `${device.name}, showing a code` : device.name}
            </label>
          ))}
          <label className="choice">
            <input type="radio" name={name} checked={target === atAddress} onChange={() => setPicked(atAddress)} />
            A device at an address
          </label>
        </fieldset>
      )}
      {target === atAddress && (
        <label className="labelled">
          <span>Address</span>
          <input
            className="field"
            value={address}
            placeholder="Such as 192.168.1.20"
            autoComplete="off"
            spellCheck={false}
            onChange={(e) => setAddress(e.target.value)}
          />
        </label>
      )}
      <label className="labelled">
        <span>Code</span>
        <input
          className="field code-field"
          value={code}
          placeholder="Six digits"
          inputMode="numeric"
          autoComplete="one-time-code"
          aria-invalid={invalid}
          onChange={(e) => setCode(e.target.value)}
        />
      </label>
      {invalid && <p role="alert">Enter six digits. Spaces and full-width digits are accepted.</p>}
      <div className="pairing-actions">
        <button type="submit" className="button accent" disabled={!canJoin}>
          Join
        </button>
        {joining && <Spinner label="Joining…" />}
      </div>
      {joined !== null && (
        <p className="pairing-outcome" role="status">
          {joined}
        </p>
      )}
      <InlineError text={error} />
    </form>
  );
}
