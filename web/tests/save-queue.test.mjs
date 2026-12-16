import test from 'node:test';
import assert from 'node:assert/strict';
import { createSaveQueue } from '../js/save-queue.mjs';

test('flush serializes in-flight edits and saves the newest value last', async () => {
  const saved = [];
  let release;
  const first = new Promise((resolve) => { release = resolve; });
  const queue = createSaveQueue(async (value) => {
    saved.push(value.text);
    if (saved.length === 1) await first;
  }, () => {}, 60000);

  const content = { text: 'first' };
  queue.enqueue(content);
  const flushing = queue.flush();
  content.text = 'mutated';
  queue.enqueue({ text: 'second' });
  queue.enqueue({ text: 'latest' });
  release();
  await flushing;

  assert.deepEqual(saved, ['first', 'latest']);
  assert.equal(queue.hasPending(), false);
});

test('failed saves remain pending and can be retried', async () => {
  let attempts = 0;
  const states = [];
  const queue = createSaveQueue(async () => {
    attempts += 1;
    if (attempts === 1) throw new Error('disk full');
  }, (state) => states.push(state), 60000);

  queue.enqueue('edit');
  await assert.rejects(queue.flush(), /disk full/);
  assert.equal(queue.hasPending(), true);
  assert.match(states.at(-1).error.message, /disk full/);
  await queue.flush();
  assert.equal(queue.hasPending(), false);
  assert.equal(states.at(-1).error, null);
});

test('a newer edit survives failure of an older in-flight save', async () => {
  let rejectFirst;
  const first = new Promise((_, reject) => { rejectFirst = reject; });
  const saved = [];
  const queue = createSaveQueue(async (value) => {
    saved.push(value);
    if (saved.length === 1) await first;
  }, () => {}, 60000);

  queue.enqueue('old');
  const flushing = queue.flush();
  queue.enqueue('new');
  rejectFirst(new Error('failed'));
  await assert.rejects(flushing, /failed/);
  await queue.flush();
  assert.deepEqual(saved, ['old', 'new']);
});
