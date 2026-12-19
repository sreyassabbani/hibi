import assert from 'node:assert/strict'
import test from 'node:test'
import {
  buildTabStrip,
  createBlankTabsStore,
  nextCycledTab,
  resolveActiveTabId,
  resolveCloseTabTarget,
} from '../src/renderer/src/tab-deck.ts'

test('blank tabs store opens, switches, consumes, and falls back atomically', () => {
  const store = createBlankTabsStore()
  const first = store.open('doc-1')
  assert.deepEqual(store.snapshot(), {
    tabs: [first],
    activeId: first,
    returnTabId: 'doc-1',
  })

  const second = store.open('doc-1')
  assert.deepEqual(store.snapshot(), {
    tabs: [first, second],
    activeId: second,
    returnTabId: 'doc-1',
  })

  // Closing the active second blank tab moves focus to the remaining adjacent blank tab.
  const closeSecond = store.close(second)
  assert.equal(closeSecond.closed, true)
  assert.equal(closeSecond.wasActive, true)
  assert.equal(closeSecond.nextActiveBlankId, first)
  assert.equal(closeSecond.returnTabId, null)

  // Closing the last blank tab hands focus back to returnTabId.
  const closeFirst = store.close(first)
  assert.equal(closeFirst.closed, true)
  assert.equal(closeFirst.wasActive, true)
  assert.equal(closeFirst.nextActiveBlankId, null)
  assert.equal(closeFirst.returnTabId, 'doc-1')
  assert.deepEqual(store.snapshot(), {
    tabs: [],
    activeId: null,
    returnTabId: null,
  })
})

test('blank tabs store preserves inactive blank tabs and activates one when all documents close', () => {
  const store = createBlankTabsStore()
  const blank = store.open('doc-2')
  assert.equal(store.deactivate(), true)
  assert.deepEqual(store.snapshot(), {
    tabs: [blank],
    activeId: null,
    returnTabId: null,
  })

  // Opening a page from an inactive blank tab must not drop it, while closing all docs surfaces it.
  store.reconcileOpenDocuments([], [], null)
  assert.equal(store.snapshot().activeId, blank)

  assert.equal(store.consumeActive(), blank)
  assert.deepEqual(store.snapshot(), {
    tabs: [],
    activeId: null,
    returnTabId: null,
  })
})

test('tab strip, active resolution, close target, and cycling agree across all tab kinds', () => {
  const strip = buildTabStrip({
    documentTabs: [{ id: 'd1' }, { id: 'd2' }],
    blankTabs: ['b1'],
    addonTabs: [{ id: 'a1' }],
  })
  assert.deepEqual(strip, [
    { id: 'd1', kind: 'document' },
    { id: 'd2', kind: 'document' },
    { id: 'b1', kind: 'blank' },
    { id: 'a1', kind: 'addon' },
  ])

  assert.equal(
    resolveActiveTabId({
      activeAddonTabId: null,
      activeBlankTabId: 'missing-blank',
      documentTabId: 'd2',
      blankTabs: ['b1'],
    }),
    'd2',
  )
  assert.equal(
    resolveActiveTabId({
      activeAddonTabId: 'a1',
      activeBlankTabId: 'b1',
      documentTabId: 'd2',
      blankTabs: ['b1'],
    }),
    'a1',
  )

  assert.deepEqual(nextCycledTab(strip, 'd2', 1), { id: 'b1', kind: 'blank' })
  assert.deepEqual(nextCycledTab(strip, 'b1', 1), { id: 'a1', kind: 'addon' })
  assert.deepEqual(nextCycledTab(strip, 'd1', -1), { id: 'a1', kind: 'addon' })

  assert.deepEqual(
    resolveCloseTabTarget({
      activeAddonTabId: null,
      activeBlankTabId: null,
      documentTabId: 'phantom',
      openDocumentTabIds: [],
      blankTabs: ['b1'],
    }),
    { kind: 'blank', id: 'b1' },
  )
  assert.deepEqual(
    resolveCloseTabTarget({
      activeAddonTabId: null,
      activeBlankTabId: 'b1',
      documentTabId: 'd2',
      openDocumentTabIds: ['d1', 'd2'],
      blankTabs: ['b1'],
    }),
    { kind: 'blank', id: 'b1' },
  )
})

test('blank tabs store consume(id) targets only the launched blank tab', () => {
  const store = createBlankTabsStore()
  const first = store.open('doc-1')
  const second = store.open('doc-1')
  assert.equal(store.snapshot().activeId, second)

  // Missing or null IDs never clobber an active blank tab.
  assert.equal(store.consume(null), false)
  assert.equal(store.consume(undefined), false)
  assert.equal(store.consume('missing-blank'), false)
  assert.equal(store.snapshot().activeId, second)

  // Consuming an inactive blank tab preserves the currently active blank tab and its returnTabId.
  assert.equal(store.consume(first), true)
  assert.deepEqual(store.snapshot(), {
    tabs: [second],
    activeId: second,
    returnTabId: 'doc-1',
  })

  // Consuming the active blank tab removes it and clears activeId/returnTabId.
  assert.equal(store.consume(second), true)
  assert.deepEqual(store.snapshot(), {
    tabs: [],
    activeId: null,
    returnTabId: null,
  })
})

test('reconcileOpenDocuments surfaces an inactive blank tab once the last addon tab closes with no open docs', () => {
  const store = createBlankTabsStore()
  const blank = store.open('doc-1')
  assert.equal(store.deactivate(), true)

  // While an addon tab is still active, reconciling empty docs keeps the blank tab inactive.
  store.reconcileOpenDocuments([], ['addon-1'], 'addon-1')
  assert.equal(store.snapshot().activeId, null)

  // Once the last addon tab closes (activeAddonId becomes null), New tab surfaces immediately.
  store.reconcileOpenDocuments([], [], null)
  assert.equal(store.snapshot().activeId, blank)
})
