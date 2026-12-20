// Run from the repository root:
// node native/tools/vectors/fuzzy/generate.mjs | npm exec biome -- format --stdin-file-path=fuzzy_vectors.json > native/crates/hibi-semantics/tests/fuzzy_vectors.json
import {
  fuzzyMatch,
  prepareFuzzyTarget,
  rankFuzzyTargets,
} from '../../../../src/shared/fuzzy-match.ts'

// Cases from tests/fuzzy-match.test.mjs come first, then edge cases, then a seeded random sweep.
const readmeTargets = [
  'archive/readme/deep.md',
  'notes/my-readme-file.md',
  'readme/other.md',
  'notes/readme-notes.md',
  'notes/readme.md',
  'readme.md',
]
const camelTargets = [
  'src/off_topic.md',
  'src/file_finder.md',
  'src/FileFinder.tsx',
]

const longName = `${'segment/'.repeat(70)}final-note.md`
const longQuery = 'abcdefghij'.repeat(7)

// Single target matches: [name, path, query, options]
const matches = [
  ['multi-token across directories', 'work/2026/meeting-notes.md', 'work meet'],
  ['daily log spans', 'notes/Daily Log.md', 'daily log'],
  ['exact path', 'readme.md', 'readme.md'],
  ['exact name', 'notes/readme.md', 'readme.md'],
  ['name prefix', 'notes/readme-notes.md', 'readme'],
  ['path prefix', 'readme/other.md', 'readme'],
  ['directory only', 'archive/readme/deep.md', 'readme'],
  ['camelCase initials', 'src/FileFinder.tsx', 'ff'],
  ['snake initials', 'src/file_finder.md', 'ff'],
  ['mid-word letters', 'src/off_topic.md', 'ff'],
  ['no match', 'notes/alpha.md', 'zzz'],
  ['out of order', 'notes/alpha.md', 'ahpla'],
  ['query longer than path', 'a.md', 'a.md.md.md'],
  ['empty query', 'notes/alpha.md', ''],
  ['blank query', 'notes/alpha.md', '   '],
  ['empty query open tab', 'notes/alpha.md', '', { isOpenTab: true }],
  ['empty query recent', 'notes/alpha.md', '', { recencyRank: 3 }],
  ['empty query stale recent', 'notes/alpha.md', '', { recencyRank: 40 }],
  [
    'open tab and recent',
    'notes/alpha.md',
    'alpha',
    { isOpenTab: true, recencyRank: 0 },
  ],
  ['recency rank 16', 'notes/alpha.md', 'alpha', { recencyRank: 16 }],
  ['Greek final sigma', 'notes/λογος.md', 'λογοσ'],
  ['Greek capital sigma', 'notes/ΛΟΓΟΣ.md', 'λογος'],
  ['uppercase query', 'notes/alpha.md', 'ALPHA'],
  ['dotted capital I', 'notes/İstanbul.md', 'istanbul'],
  ['German sharp s', 'notes/Straße.md', 'strasse'],
  ['accented', 'notes/Café.md', 'cafe'],
  ['accented query', 'notes/Café.md', 'café'],
  ['surrogate pairs', 'notes/😀 smile 😀.md', 'smile'],
  ['emoji query', 'notes/😀 smile.md', '😀'],
  ['CJK', '笔记/日记.md', '日记'],
  ['no directory', 'alpha.md', 'am'],
  ['leading slash', '/alpha/beta.md', 'ab'],
  ['trailing slash', 'alpha/', 'alpha'],
  ['query with tabs', 'notes/meeting notes.md', 'meet\tnotes'],
  ['query with BOM edges', 'notes/alpha.md', '﻿alpha﻿'],
  ['query with NEL', 'notes/alpha.md', 'al\u0085pha'],
  ['query with ideographic space', 'notes/meeting notes.md', 'meet　notes'],
  ['repeated token', 'notes/alpha.md', 'alp alp'],
  ['overlapping tokens', 'notes/alpha.md', 'alpha alp'],
  ['all spaces and boundaries', 'a b-c_d.e/f g.md', 'abcdefg'],
  ['long path falls back to greedy', longName, 'final'],
  ['long path scattered', longName, 'sgfn'],
  [
    'long query falls back to greedy',
    `${'abcdefghij'.repeat(8)}.md`,
    longQuery,
  ],
  ['exactly 64 characters', `${'ab'.repeat(40)}.md`, 'ab'.repeat(32)],
  ['exactly 512 path units', `${'a'.repeat(509)}.md`, 'aa'],
  ['513 path units', `${'a'.repeat(510)}.md`, 'aa'],
  ['case boundary only after lowercase', 'src/FILEFinder.tsx', 'ff'],
  ['digits', 'folder-1/sub-2/document-12345.md', 'doc 123'],
  ['dot files', '.config/.hidden.md', 'hid'],
]

const rankings = [
  ['readme.md', readmeTargets.map((path) => ({ path })), 60],
  ['readme', readmeTargets.map((path) => ({ path })), 60],
  ['ff', camelTargets.map((path) => ({ path })), 60],
  [
    'work meet',
    [
      { path: 'work/2026/meeting-notes.md' },
      { path: 'personal/2026/journal.md' },
    ],
    60,
  ],
  [
    '',
    [
      { path: 'notes/alpha.md' },
      { path: 'notes/alpha-recent.md', recencyRank: 0 },
      { path: 'notes/alpha-open.md', isOpenTab: true },
    ],
    60,
  ],
  [
    'alpha',
    [
      { path: 'notes/alpha.md' },
      { path: 'notes/alpha-recent.md', recencyRank: 0 },
      { path: 'notes/alpha-open.md', isOpenTab: true },
    ],
    60,
  ],
  [
    'doc 499',
    Array.from({ length: 300 }, (_, i) => ({
      path: `folder-${i % 50}/sub-${i % 10}/document-${i}.md`,
    })),
    60,
  ],
  [
    'doc',
    Array.from({ length: 40 }, (_, i) => ({
      path: `folder-${i % 5}/document-${i}.md`,
    })),
    8,
  ],
  ['', Array.from({ length: 6 }, (_, i) => ({ path: `n/${i}.md` })), 3],
  ['', Array.from({ length: 6 }, (_, i) => ({ path: `n/${i}.md` })), 60],
  [
    'a',
    // Equal scores fall back to localeCompare on the name and then the path.
    [
      'b/a1.md',
      'a/a1.md',
      'c/A1.md',
      'd/ä1.md',
      'e/a-1.md',
      'f/a_1.md',
      'g/a 1.md',
    ].map((path) => ({ path })),
    60,
  ],
  [
    'n',
    ['x/n10.md', 'x/n2.md', 'x/N1.md', 'x/n01.md', 'y/n2.md', 'z/n2.md'].map(
      (path) => ({
        path,
      }),
    ),
    60,
  ],
  [
    'é',
    ['x/é.md', 'x/e.md', 'x/è.md', 'x/ë.md', 'x/ɛ.md'].map((path) => ({
      path,
    })),
    60,
  ],
  [
    'm',
    ['a/m.md', 'a/M.md', 'b/m.md', 'b/M.md', 'a/m.MD'].map((path) => ({
      path,
    })),
    60,
  ],
  [
    'ж',
    ['x/ж1.md', 'x/Ж1.md', 'x/ж2.md', 'x/z1.md'].map((path) => ({ path })),
    60,
  ],
]

// A small deterministic generator, so the sweep is the same on every run.
let seed = 0x1badf00d
const random = () => {
  seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0
  return seed / 0x100000000
}
const pick = (items) => items[Math.floor(random() * items.length)]
const words = [
  'alpha',
  'Beta',
  'gamma',
  'daily',
  'Log',
  'notes',
  'Meeting',
  'readme',
  'File',
  'Finder',
  'todo',
  'plan',
  '2026',
  'q3',
  'draft',
  'résumé',
  'Über',
  '日本',
  'λόγος',
  'ΛΟΓΟΣ',
  'İstanbul',
  'straße',
  '😀',
  'a',
  'b',
  'x1',
]
const joiners = ['-', '_', ' ', '.', '']
const randomPath = () => {
  const depth = Math.floor(random() * 4)
  const parts = []
  for (let i = 0; i <= depth; i++) {
    const count = 1 + Math.floor(random() * 3)
    let part = ''
    for (let j = 0; j < count; j++)
      part += (j ? pick(joiners) : '') + pick(words)
    parts.push(part)
  }
  return `${parts.join('/')}.${pick(['md', 'txt', 'markdown'])}`
}
const randomQuery = (path) => {
  const kind = random()
  if (kind < 0.2) return pick(words).toLowerCase()
  if (kind < 0.4) return `${pick(words)} ${pick(words)}`
  const letters = [...path.toLowerCase()].filter((ch) => ch !== ' ')
  let query = ''
  for (const ch of letters) if (random() < 0.35) query += ch
  return random() < 0.1 ? query.toUpperCase() : query
}
for (let i = 0; i < 400; i++) {
  const path = randomPath()
  const options = {}
  if (random() < 0.2) options.isOpenTab = true
  if (random() < 0.2) options.recencyRank = Math.floor(random() * 25)
  matches.push([`random ${i}`, path, randomQuery(path), options])
}
for (let i = 0; i < 12; i++) {
  const targets = Array.from({ length: 60 }, () => {
    const options = { path: randomPath() }
    if (random() < 0.1) options.isOpenTab = true
    if (random() < 0.1) options.recencyRank = Math.floor(random() * 25)
    return options
  })
  const query = i === 0 ? '' : randomQuery(pick(targets).path)
  rankings.push([query, targets, i % 3 === 0 ? 10 : 60])
}

const encode = (result) =>
  result && {
    score: result.score,
    spans: result.spans,
    nameSpans: result.nameSpans,
  }
const prepare = ({ path, ...options }) => prepareFuzzyTarget(path, options)

console.log(
  JSON.stringify(
    {
      matches: matches.map(([name, path, query, options = {}]) => ({
        name,
        path,
        query,
        isOpenTab: options.isOpenTab ?? false,
        recencyRank: options.recencyRank ?? null,
        expected: encode(fuzzyMatch(query, prepareFuzzyTarget(path, options))),
      })),
      rankings: rankings.map(([query, targets, limit]) => ({
        name: `${JSON.stringify(query)} over ${targets.length} targets, limit ${limit}`,
        query,
        limit,
        targets: targets.map(({ path, isOpenTab, recencyRank }) => ({
          path,
          isOpenTab: isOpenTab ?? false,
          recencyRank: recencyRank ?? null,
        })),
        expected: rankFuzzyTargets(query, targets.map(prepare), limit).map(
          ({ target, match }) => ({ path: target.path, ...encode(match) }),
        ),
      })),
    },
    null,
    2,
  ),
)
