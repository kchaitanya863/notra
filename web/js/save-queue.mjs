export function createSaveQueue(save, onState, delay = 250) {
  let pending;
  let running = null;
  let timer = null;
  let error = null;

  function notify() {
    onState({ pending: pending !== undefined || running !== null, error });
  }

  function enqueue(value) {
    pending = structuredClone(value);
    error = null;
    clearTimeout(timer);
    timer = setTimeout(() => {
      timer = null;
      flush().catch(() => {});
    }, delay);
    notify();
  }

  async function flush() {
    clearTimeout(timer);
    timer = null;
    if (running) {
      await running;
      if (pending !== undefined) return flush();
      return;
    }
    if (pending === undefined) return;

    running = (async () => {
      while (pending !== undefined) {
        const value = pending;
        pending = undefined;
        try {
          await save(value);
          error = null;
        } catch (err) {
          if (pending === undefined) pending = value;
          error = err;
          throw err;
        }
      }
    })();
    notify();
    try {
      await running;
    } finally {
      running = null;
      if (pending === undefined) {
        clearTimeout(timer);
        timer = null;
      }
      notify();
    }
  }

  return { enqueue, flush, hasPending: () => pending !== undefined || running !== null };
}
