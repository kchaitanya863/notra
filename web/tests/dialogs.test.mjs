import test from 'node:test';
import assert from 'node:assert/strict';

class Element {
  constructor(tagName) {
    this.tagName = tagName;
    this.children = [];
    this.listeners = new Map();
  }
  setAttribute(name, value) { this[name] = value; }
  append(...children) { this.children.push(...children); }
  appendChild(child) { this.children.push(child); return child; }
  addEventListener(name, callback) { this.listeners.set(name, callback); }
  focus() {}
  select() {}
  showModal() { this.open = true; }
  close(value = '') {
    this.returnValue = value;
    this.open = false;
    this.listeners.get('close')?.();
  }
  remove() { this.removed = true; }
}

globalThis.localStorage = { getItem: () => null };
const body = new Element('body');
globalThis.document = { body, createElement: (tag) => new Element(tag) };
const { promptDialog, confirmDialog } = await import('../js/state.js');

test('secret prompts use a password field and return entered text on submit', async () => {
  const result = promptDialog('Choose a passphrase', '', { secret: true });
  const dialog = body.children.at(-1);
  const form = dialog.children[0];
  const field = form.children.find((child) => child.tagName === 'input');
  assert.equal(field.type, 'password');
  field.value = 'example passphrase';
  form.listeners.get('submit')({ preventDefault() {} });
  assert.equal(await result, 'example passphrase');
  assert.equal(dialog.removed, true);
});

test('cancelling an in-app confirmation never accepts it', async () => {
  const result = confirmDialog('Delete this version?');
  const dialog = body.children.at(-1);
  const actions = dialog.children[0].children.at(-1);
  actions.children[0].onclick();
  assert.equal(await result, false);
  assert.equal(dialog.removed, true);
});
