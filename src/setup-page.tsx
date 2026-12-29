import type { Batch } from "./api";
import { Button, Icon } from "./ui";

/** Follows runners that are being set up in the background. */
export function SetupPage({
  batch,
  first,
  onRetry,
  onEdit,
  onStop,
}: {
  batch: Batch;
  /** False while another batch is ahead of this one. */
  first: boolean;
  onRetry: () => void;
  /** Opens the form again with what is left. */
  onEdit: () => void;
  /** Keeps the runners that are ready and gives up on the rest. */
  onStop: () => void;
}) {
  const { names, done, error, service, repo } = batch;
  const many = names.length > 1;
  return (
    <main className="page scroll">
      <div className="setup">
        <div className="stack gap-1">
          <h1 className="page-title wrap">
            {error
              ? many
                ? `${done} of ${names.length} runners are ready`
                : `${names[0]} couldn’t be set up`
              : many
                ? `Setting up ${names.length} runners`
                : `Setting up ${names[0]}`}
          </h1>
          <p className="code soft wrap">{repo}</p>
        </div>
        <div className="setup-list">
          <ul className="steps" aria-live="polite">
            {names.map((name, i) => {
              const failed = i === done && !!error;
              return (
                <li key={name} data-on={i <= done}>
                  {i < done ? (
                    <Icon name="check" />
                  ) : failed ? (
                    <span className="step-failed">
                      <Icon name="warning" />
                    </span>
                  ) : i === done && first ? (
                    <span className="rd-spin" aria-hidden />
                  ) : (
                    <span aria-hidden />
                  )}
                  <span className="code wrap">{name}</span>
                  <span className="small">
                    {i < done
                      ? "Ready"
                      : failed
                        ? "Failed"
                        : i === done && first
                          ? "Installing"
                          : error
                            ? "Not started"
                            : "Waiting"}
                  </span>
                  {failed && (
                    <span className="small step-why wrap">{error}</span>
                  )}
                </li>
              );
            })}
          </ul>
        </div>
        <p className="body soft">
          {error
            ? many
              ? "Runners that are ready stay. Trying again carries on with the rest."
              : "Try again, or change the settings first."
            : `This carries on in the background, so you can use the rest of RunnerDeck. Keep it open until it finishes. ${
                service
                  ? many
                    ? "Each runner starts as soon as it is ready."
                    : "The runner starts as soon as it is ready."
                  : many
                    ? "Start each runner when you need it."
                    : "Start the runner when you need it."
              }`}
        </p>
        {error && (
          <div className="row gap-2">
            <Button variant="primary" onClick={onRetry}>
              Try again
            </Button>
            <Button onClick={onEdit}>Change settings</Button>
            <Button variant="quiet" onClick={onStop}>
              {done ? "Stop here" : "Cancel"}
            </Button>
          </div>
        )}
      </div>
    </main>
  );
}
