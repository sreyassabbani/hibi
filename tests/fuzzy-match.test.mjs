import assert from 'node:assert/strict'
import test from 'node:test'
import {
  fuzzyMatch,
  prepareFuzzyTarget,
  rankFuzzyTargets,
} from '../src/shared/fuzzy-match.ts'

test('ranks exact > basename prefix > path prefix > basename > directory match', () => {
  const targets = [
    prepareFuzzyTarget('archive/readme/deep.md'),
    prepareFuzzyTarget('notes/my-readme-file.md'),
    prepareFuzzyTarget('readme/other.md'),
    prepareFuzzyTarget('notes/readme-notes.md'),
    prepareFuzzyTarget('notes/readme.md'),
    prepareFuzzyTarget('readme.md'),
  ]
  const ranked = rankFuzzyTargets('readme.md', targets).map(
    (item) => item.target.path,
  )
  assert.equal(ranked[0], 'readme.md')
  assert.equal(ranked[1], 'notes/readme.md')

  const prefixRanked = rankFuzzyTargets('readme', targets).map(
    (item) => item.target.path,
  )
  assert.equal(prefixRanked[0], 'readme.md')
  assert.equal(prefixRanked[1], 'notes/readme.md')
  assert.ok(
    prefixRanked.indexOf('notes/readme-notes.md') <
      prefixRanked.indexOf('readme/other.md'),
  )
  assert.ok(
    prefixRanked.indexOf('readme/other.md') <
      prefixRanked.indexOf('notes/my-readme-file.md'),
  )
  assert.ok(
    prefixRanked.indexOf('notes/my-readme-file.md') <
      prefixRanked.indexOf('archive/readme/deep.md'),
  )
})

test('favors word-boundary and camelCase matches over mid-word matches', () => {
  const targets = [
    prepareFuzzyTarget('src/off_topic.md'),
    prepareFuzzyTarget('src/file_finder.md'),
    prepareFuzzyTarget('src/FileFinder.tsx'),
  ]
  const ranked = rankFuzzyTargets('ff', targets).map((item) => item.target.path)
  assert.ok(
    ranked.indexOf('src/file_finder.md') < ranked.indexOf('src/off_topic.md'),
  )
  assert.ok(
    ranked.indexOf('src/FileFinder.tsx') < ranked.indexOf('src/off_topic.md'),
  )
})

test('returns accurate merged spans and nameSpans for highlighting', () => {
  const target = prepareFuzzyTarget('notes/Daily Log.md')
  const match = fuzzyMatch('daily log', target)
  assert.ok(match)
  const highlighted = match.spans
    .map(([start, end]) => target.path.slice(start, end))
    .join('|')
  assert.equal(highlighted, 'Daily|Log')
  const nameHighlighted = match.nameSpans
    .map(([start, end]) =>
      target.path.slice(target.nameStart).slice(start, end),
    )
    .join('|')
  assert.equal(nameHighlighted, 'Daily|Log')
})

test('supports multi-token queries across path and filename', () => {
  const targets = [
    prepareFuzzyTarget('work/2026/meeting-notes.md'),
    prepareFuzzyTarget('personal/2026/journal.md'),
  ]
  const ranked = rankFuzzyTargets('work meet', targets)
  assert.equal(ranked.length, 1)
  assert.equal(ranked[0].target.path, 'work/2026/meeting-notes.md')
})

test('boosts open tabs and recent files on empty and tied queries', () => {
  const targets = [
    prepareFuzzyTarget('notes/alpha.md'),
    prepareFuzzyTarget('notes/alpha-recent.md', { recencyRank: 0 }),
    prepareFuzzyTarget('notes/alpha-open.md', { isOpenTab: true }),
  ]
  const emptyRanked = rankFuzzyTargets('', targets).map(
    (item) => item.target.path,
  )
  assert.deepEqual(emptyRanked, [
    'notes/alpha-open.md',
    'notes/alpha-recent.md',
    'notes/alpha.md',
  ])

  const queryRanked = rankFuzzyTargets('alpha', targets).map(
    (item) => item.target.path,
  )
  assert.equal(queryRanked[0], 'notes/alpha-open.md')
  assert.equal(queryRanked[1], 'notes/alpha-recent.md')
})

test('handles Greek final sigma folding consistently', () => {
  const target = prepareFuzzyTarget('notes/λογος.md')
  const match = fuzzyMatch('λογοσ', target)
  assert.ok(match)
  assert.ok(match.nameSpans.length > 0)
})

test('ranks 5000 targets quickly without pathological latency', () => {
  const targets = Array.from({ length: 5000 }, (_, i) =>
    prepareFuzzyTarget(`folder-${i % 50}/sub-${i % 10}/document-${i}.md`),
  )
  const started = performance.now()
  const ranked = rankFuzzyTargets('doc 499', targets, 60)
  const elapsed = performance.now() - started
  assert.ok(ranked.length > 0)
  assert.ok(ranked.length <= 60)
  assert.ok(elapsed < 100, `Expected <100ms, took ${elapsed.toFixed(2)}ms`)
})
