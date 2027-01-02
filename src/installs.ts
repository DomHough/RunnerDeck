import { useRef, useState } from "react";
import {
  invoke,
  message,
  sameLabel,
  runAction,
  type Batch,
  type Registration,
  type Snapshot,
} from "./api";

/** Sets up one runner, or finishes one that was registered before an earlier try failed. */
async function setUp(
  input: Registration,
  owner: string,
  more: boolean,
  again: boolean,
) {
  const { repo, name, service } = input;
  if (again) {
    const { runners } = await invoke<Snapshot>("snapshot");
    const found = runners.find(
      (r) => r.registered && sameLabel(r.id, `${repo}/${name}`),
    );
    if (found) {
      if (!found.identity.startsWith(owner + ":"))
        throw new Error("A different installation now uses this name.");
      if (service && !found.service) {
        if (await runAction(found, "service"))
          throw new Error("Review the active job before changing runner mode.");
        // Windows re-registers a runner during conversion.
        const updated = (await invoke<Snapshot>("snapshot")).runners.find(
          (r) => r.id === found.id,
        );
        if (!updated?.service || !updated.identity.startsWith(owner + ":"))
          throw new Error("Could not verify service setup.");
        if (!updated.running) await runAction(updated, "start");
        return;
      }
      if (service && !found.running) await runAction(found, "start");
      return;
    }
  }
  await invoke("register_runner", {
    owner,
    input: { ...input, more_copies: more },
  });
}

/** Works through registered batches in the background, in the order they were added. */
export function useInstalls(
  refresh: () => Promise<unknown>,
  onDone: (batch: Batch) => void,
) {
  const [batches, setBatches] = useState<Batch[]>([]);
  const queue = useRef<Batch[]>([]);
  const nextId = useRef(1);
  const working = useRef(false);
  const owners = useRef(new Map<number, string>());
  const retried = useRef(new Set<number>());
  const done = useRef(onDone);
  done.current = onDone;
  const save = (next: Batch[]) => {
    queue.current = next;
    setBatches(next);
  };
  const update = (id: number, change: Partial<Batch>) =>
    save(queue.current.map((b) => (b.id === id ? { ...b, ...change } : b)));
  const drop = (id: number) => {
    owners.current.delete(id);
    save(queue.current.filter((b) => b.id !== id));
  };
  const waiting = () => queue.current.filter((b) => !b.error);
  const work = async () => {
    if (working.current) return;
    working.current = true;
    for (let batch = waiting()[0]; batch; batch = waiting()[0]) {
      const { id, repo, labels, service, names } = batch;
      const name = names[batch.done];
      const left = waiting().reduce((n, b) => n + b.names.length - b.done, 0);
      try {
        if (!name) throw new Error("Missing runner name");
        const owner = owners.current.get(id) ?? crypto.randomUUID();
        owners.current.set(id, owner);
        await setUp(
          { repo, name, labels, service, ephemeral: batch.ephemeral },
          owner,
          left > 1,
          retried.current.delete(id),
        );
        await refresh().catch(() => {});
        owners.current.delete(id);
        if (batch.done + 1 < names.length) update(id, { done: batch.done + 1 });
        else {
          drop(id);
          done.current(batch);
        }
      } catch (e) {
        await refresh().catch(() => {});
        update(id, { error: message(e) });
      }
    }
    working.current = false;
  };
  return {
    batches,
    /** Returns the batch's id. */
    add: (batch: Omit<Batch, "id" | "done">) => {
      const id = nextId.current++;
      save([...queue.current, { ...batch, id, done: 0 }]);
      void work();
      return id;
    },
    retry: (id: number) => {
      retried.current.add(id);
      update(id, { error: undefined });
      void work();
    },
    drop,
  };
}
export type Installs = ReturnType<typeof useInstalls>;
