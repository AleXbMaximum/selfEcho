import { useEffect, useState } from "react";
import type { DeviceSettings } from "../../bindings";
import { moment, platformName, size } from "../../model/format";
import { userText } from "../../model/userText";
import { FileName, InlineError, ProgressBar, Select } from "../controls/controls";
import { useAttempt, useStore } from "../useStore";
import { choices, chosen, none } from "./choices";
import { Row } from "./Row";
import { useSettingsChange } from "./useSettingsChange";

const gigabyte = 1_000_000_000;
const retentionDays = [30, 90, 180, 365, 730];

function messageDays(days: number) {
  switch (days) {
    case 30:
      return "1 month";
    case 90:
      return "3 months";
    case 180:
      return "6 months";
    case 365:
      return "1 year";
    case 730:
      return "2 years";
    default:
      return `${days} days`;
  }
}

/** When files and messages are cleaned up, and what was removed that can still be put back. */
export function CleanupSection({ settings }: { settings: DeviceSettings }) {
  const store = useStore();
  const settingsChange = useSettingsChange(settings);
  const [expiring, setExpiring] = useState<ReadonlyMap<number, number>>(new Map());
  const [previewError, setPreviewError] = useState<string | null>(null);
  const current = settings.messageDays;
  useEffect(() => {
    let active = true;
    setExpiring(new Map());
    setPreviewError(null);
    const shorter = retentionDays.filter((days) => current === null || days < current);
    void Promise.all(shorter.map(async (days) => [days, await store.host.commands.expiringCount(days)] as const))
      .then(
        (counts) => { if (active) setExpiring(new Map(counts)); },
        (error: unknown) => { if (active) setPreviewError(userText(error)); },
      );
    return () => { active = false; };
  }, [store, current]);

  const retentionLabel = (days: number) => {
    const count = expiring.get(days);
    if (count === undefined || (current !== null && days >= current)) return messageDays(days);
    return `${messageDays(days)} · ${count} ${count === 1 ? "expires" : "expire"} here`;
  };
  const [reviewing, setReviewing] = useState(false);
  const totals = store.totals;
  const self = store.thisDevice;
  const place = self ? `this ${platformName(self.platform)}` : "this device";
  const used = totals ? size(totals.folderBytes) : null;
  const removedSummary =
    totals === null
      ? null
      : totals.removedFiles === 0
        ? "Nothing was removed lately."
        : `${totals.removedFiles === 1 ? "1 file" : `${totals.removedFiles} files`}, ${size(totals.removedBytes)}. Each can be put back for 7 days.`;
  return (
    <section className="settings-section" aria-labelledby="cleanup">
      <div className="section-heading">
        <h2 id="cleanup">Automatic cleanup</h2>
        {used !== null && (
          <span className="section-note">{settings.folderLimit === null ? `${used} used` : `${used} of ${size(settings.folderLimit)} used`}</span>
        )}
      </div>
      {totals && settings.folderLimit !== null && settings.folderLimit > 0 && (
        <ProgressBar value={totals.folderBytes / settings.folderLimit} label="Space used" />
      )}
            <Row title={`Remove files from ${place} after`} description="Files you keep or have edited are never removed." error={settingsChange.errorOf("fileDays")}>
        <Select
          label={`Remove files from ${place} after`}
          value={settings.fileDays === null ? none : String(settings.fileDays)}
          choices={choices([7, 14, 30, 60, 90], settings.fileDays, (d) => `${d} days`, "Never")}
          onChange={(v) => settingsChange.change("fileDays", { fileDays: chosen(v) })}
        />
      </Row>
      <Row title="Keep the folder under" description="When it fills up, the oldest files go first." error={settingsChange.errorOf("folderLimit")}>
        <Select
          label="Keep the folder under"
          value={settings.folderLimit === null ? none : String(settings.folderLimit)}
          choices={choices([5, 10, 20, 50, 100].map((g) => g * gigabyte), settings.folderLimit, size, "No limit")}
          onChange={(v) => settingsChange.change("folderLimit", { folderLimit: chosen(v) })}
        />
      </Row>
      <Row
        title="Keep messages for"
        description="Applies immediately on every device. Expired messages cannot be restored. Kept messages stay."
        error={settingsChange.errorOf("messageDays") ?? previewError}
      >
        <Select
          label="Keep messages for"
          value={settings.messageDays === null ? none : String(settings.messageDays)}
          choices={choices(retentionDays, current, retentionLabel, "Forever")}
          onChange={(v) => settingsChange.change("messageDays", { messageDays: chosen(v) })}
        />
      </Row>
      <div className="row-group">
        <Row title="Recently removed" description={removedSummary}>
          <button
            type="button"
            className="button"
            aria-expanded={reviewing}
            disabled={store.removedFiles.length === 0}
            onClick={() => setReviewing(!reviewing)}
          >
            {reviewing ? "Hide" : "Review"}
          </button>
        </Row>
        {reviewing && store.removedFiles.length > 0 && <RemovedFiles place={place} />}
      </div>
    </section>
  );
}

function RemovedFiles({ place }: { place: string }) {
  const store = useStore();
  return (
    <div className="removed">
      <p className="row-description">Cleanup removed these files from {place}. Each can be put back until the date shown.</p>
      <ul className="removed-list">
        {store.removedFiles.map((file) => (
          <RemovedFileRow key={file.hash} hash={file.hash} name={file.name} line={`${size(file.size)}. Put back until ${moment(file.deletesAtMs)}`} />
        ))}
      </ul>
    </div>
  );
}

function RemovedFileRow({ hash, name, line }: { hash: string; name: string; line: string }) {
  const store = useStore();
  const tries = useAttempt();
  return (
    <li className="removed-item">
      <span className="row-text">
        <FileName name={name} />
        <span className="row-description">{line}</span>
        <InlineError text={tries.error} />
              </span>
      <button type="button" className="button small" aria-label={`Put back ${name}`} onClick={() => tries.attempt(() => store.putBack(hash))}>
        Put back
      </button>
    </li>
  );
}
