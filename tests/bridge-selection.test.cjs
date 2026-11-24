const test = require('node:test');
const assert = require('node:assert/strict');
const selection = require('../web/bridge-selection.js');

test('selection survives status refresh, score updates, and sorting', () => {
  const selected = new Set(['bridge-a', 'bridge-c']);
  selection.reconcile(selected, ['bridge-c', 'bridge-b', 'bridge-a']);
  assert.deepEqual([...selected].sort(), ['bridge-a', 'bridge-c']);
  selection.reconcile(selected, ['bridge-a', 'bridge-b', 'bridge-c']);
  assert.deepEqual([...selected].sort(), ['bridge-a', 'bridge-c']);
  assert.deepEqual(selection.ids(selected), ['bridge-a', 'bridge-c']);
});

test('selection prunes only bridges absent from the latest inventory', () => {
  const selected = new Set(['bridge-a', 'bridge-b']);
  selection.reconcile(selected, ['bridge-a']);
  assert.deepEqual([...selected], ['bridge-a']);
});

test('explicit clear and checkbox changes update intended identifiers', () => {
  const selected = new Set(['bridge-a']);
  selection.set(selected, 'bridge-b', true);
  selection.set(selected, 'bridge-a', false);
  assert.deepEqual([...selected], ['bridge-b']);
  selection.clear(selected);
  assert.equal(selected.size, 0);
});
