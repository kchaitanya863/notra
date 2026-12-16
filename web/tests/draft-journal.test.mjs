import test from 'node:test';
import assert from 'node:assert/strict';
import { createDraftJournal } from '../js/draft-journal.mjs';

function storage() {
  const values = new Map();
  return {
    get length() { return values.size; },
    key(index) { return [...values.keys()][index]; },
    getItem(key) { return values.get(key) ?? null; },
    setItem(key, value) { values.set(key, value); },
    removeItem(key) { values.delete(key); },
  };
}

const edit = (title) => ({ cmd: 'update_page', args: { page_id: 'p', patch: { title } } });

test('drafts survive a new session and cannot leak into a restored database', () => {
  const disk = storage();
  const first = createDraftJournal(disk, 'database-a', 'session-a');
  first.write('p', edit('unsaved'));
  const second = createDraftJournal(disk, 'database-a', 'session-b');
  second.write('p', edit('new'));
  assert.equal(second.list().length, 2);
  assert.equal(createDraftJournal(disk, 'database-b', 'session-c').list().length, 0);
});

test('acknowledging an old save cannot remove a newer draft', () => {
  const journal = createDraftJournal(storage(), 'database', 'session');
  journal.write('p', edit('first'));
  journal.write('p', edit('latest'));
  journal.acknowledge('p', edit('first'));
  assert.equal(journal.list().length, 1);
  journal.acknowledge('p', edit('latest'));
  assert.equal(journal.list().length, 0);
});

test('a malformed draft stays exportable without hiding healthy drafts', () => {
  const disk = storage();
  const journal = createDraftJournal(disk, 'database', 'session');
  disk.setItem('notra.draft.database.old.bad', '{broken');
  journal.write('p', edit('healthy'));
  const drafts = journal.list();
  assert.equal(drafts.length, 2);
  assert.equal(drafts[0].raw, '{broken');
  assert.ok(drafts[0].error);
  assert.equal(drafts[1].command.args.patch.title, 'healthy');
  assert.throws(() => journal.remove('notra.draft.other.old.bad'), /another workspace/);
  journal.remove(drafts[0].key);
  assert.equal(journal.list().length, 1);
});
