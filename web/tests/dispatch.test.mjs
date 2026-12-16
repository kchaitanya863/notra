import test from 'node:test';
import assert from 'node:assert/strict';
import { dispatch, dispatchWithoutSaveFlush, setBeforeDispatch } from '../js/api.js';

test('commands wait for pending saves and stop when flushing fails', async () => {
  const calls = [];
  const originalFetch = globalThis.fetch;
  globalThis.fetch = async (_, options) => {
    calls.push(JSON.parse(options.body).cmd);
    return { ok: true, json: async () => ({ ok: true, data: null }) };
  };
  try {
    setBeforeDispatch(async () => { calls.push('flush'); });
    await dispatch('delete_page', { page_id: 'p' });
    assert.deepEqual(calls, ['flush', 'delete_page']);

    setBeforeDispatch(async () => { throw new Error('save failed'); });
    await assert.rejects(dispatch('delete_page', { page_id: 'p' }), /save failed/);
    assert.deepEqual(calls, ['flush', 'delete_page']);

    await dispatchWithoutSaveFlush('update_block', {});
    assert.deepEqual(calls, ['flush', 'delete_page', 'update_block']);
  } finally {
    setBeforeDispatch(null);
    globalThis.fetch = originalFetch;
  }
});
