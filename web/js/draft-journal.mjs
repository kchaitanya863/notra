export function createDraftJournal(storage, instanceId, sessionId) {
  const prefix = `notra.draft.${instanceId}.`;
  const keyFor = (entity) => `${prefix}${sessionId}.${entity}`;
  return {
    write(entity, command) {
      storage.setItem(keyFor(entity), JSON.stringify(command));
    },
    acknowledge(entity, command) {
      const key = keyFor(entity);
      if (storage.getItem(key) === JSON.stringify(command)) storage.removeItem(key);
    },
    list() {
      const drafts = [];
      for (let index = 0; index < storage.length; index += 1) {
        const key = storage.key(index);
        if (!key?.startsWith(prefix)) continue;
        const raw = storage.getItem(key);
        let command;
        try {
          command = JSON.parse(raw);
        } catch {
          drafts.push({ key, raw, error: 'Invalid saved JSON; export or discard this draft.' });
          continue;
        }
        const error = !['update_page', 'update_block'].includes(command?.cmd) || !command.args?.patch
          ? 'Unrecognized saved draft; export or discard it.' : null;
        drafts.push({ key, command, error });
      }
      return drafts;
    },
    remove(key) {
      if (!key.startsWith(prefix)) throw new Error('Draft belongs to another workspace file');
      storage.removeItem(key);
    },
  };
}
