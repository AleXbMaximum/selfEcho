import { useState } from "react";
import type { FileCard, Message } from "../../bindings";
import { Icon } from "../controls/Icon";
import { Preview } from "../messages/fileParts";
import { type Attempts, useStore } from "../useStore";

/** What the viewer's stage shows for a message: the video, or the image with its preview beneath. Key it by message id. */
export function ViewerStage({ message, file, tries }: { message: Message; file: FileCard; tries: Attempts }) {
  if (file.kind === "video") return <VideoStage message={message} file={file} tries={tries} />;
  return file.here.kind === "yes" ? <OriginalImage message={message} name={file.name} /> : <Preview message={message} name={file.name} fit="contain" />;
}

/**
 * The preview at once, and the original over it as it loads. When the original cannot be opened,
 * the preview stays, with a line saying so.
 */
function OriginalImage({ message, name }: { message: Message; name: string }) {
  const store = useStore();
  const [original, setOriginal] = useState<"loading" | "shown" | "failed">("loading");
  return (
    <div className="viewer-original">
      <Preview message={message} name={name} fit="contain" />
      {original !== "failed" && (
        <img
          className={original === "shown" ? "viewer-image is-loaded" : "viewer-image"}
          src={store.fileUrl(message)}
          alt={name}
          decoding="async"
          onLoad={() => setOriginal("shown")}
          onError={() => setOriginal("failed")}
        />
      )}
      {original === "failed" && (
        <p className="viewer-notice" role="status">
          The original could not be opened, so the preview is shown.
        </p>
      )}
    </div>
  );
}

/**
 * The video from the host once it is here, and until then its poster. What WebView2 cannot decode,
 * such as HEVC from an iPhone without the codec installed, opens in the default player instead.
 */
function VideoStage({ message, file, tries }: { message: Message; file: FileCard; tries: Attempts }) {
  const store = useStore();
  const [cannotPlay, setCannotPlay] = useState(false);
  const here = file.here;
  if (here.kind !== "yes") {
    return file.video ? (
      <Preview message={message} name={file.name} fit="contain" />
    ) : (
      <p className="stage-note">
        <Icon name="video" size={32} />
        The video plays here once it is on this device.
      </p>
    );
  }
  if (cannotPlay) {
    return (
      <div className="stage-note" role="alert">
        <Icon name="video" size={32} />
        <p>This video can't play here.</p>
        <button type="button" className="button accent" onClick={() => tries.attempt(() => store.openFile(message.id))}>
          <Icon name="open" />
          Open
        </button>
      </div>
    );
  }
  return (
    <video
      className="viewer-video"
      src={store.fileUrl(message)}
      poster={file.video ? store.previewUrl(message) : undefined}
      controls
      autoPlay
      onError={() => setCannotPlay(true)}
      // Chromium can play the sound of a video whose picture it cannot decode without reporting an error.
      onLoadedMetadata={(e) => {
        if (e.currentTarget.videoWidth === 0) setCannotPlay(true);
      }}
    />
  );
}
