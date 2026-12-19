// Regenerate the JSON beside this script by piping its stdout through Biome format.
import { SourceStore } from '../../../../src/shared/source-buffer.ts'
import {
  editorChangesFromSource,
  normalizedSource,
  preferredLineBreak,
  sourceChangesFromEditor,
} from '../../../../src/shared/source-projection.ts'

const key = { tabId: 'fixture', revision: 0 }
const edit = (from, to, insert) => ({ from, to, insert })
const units = (text) =>
  Array.from({ length: text.length }, (_, index) => text.charCodeAt(index))
const edits = (changes) =>
  changes.map(({ from, to, insert }) => [from, to, units(insert)])
const offsets = (length) =>
  Array.from({ length: length + 1 }, (_, index) => index)
const positionSample = (length, seam) =>
  seam === undefined
    ? offsets(length)
    : [0, seam - 2, seam - 1, seam, seam + 1, seam + 2, length]

const sources = [
  ['empty', ''],
  [
    'Unicode, mixed line endings, and BOM',
    '\uFEFFaé😀\r\n中\r\ne\u0301\r👩🏽‍💻\n',
  ],
  [
    'JavaScript whitespace',
    '\t\v\f\u00a0\u1680\u2003\u2028\u2029\u202f\u205f\u3000\uFEFF\u0085',
  ],
  ['lone surrogates and blank lines', '\ud800\r\n\r\n\r\n\udc00x\udc00\ud800'],
  ['CRLF across a rope leaf', `${'x'.repeat(512)}\r\n${'y'.repeat(512)}`, 513],
  [
    'surrogate pair across a rope leaf',
    `${'x'.repeat(512)}😀${'y'.repeat(512)}`,
    513,
  ],
].map(([name, text, seam]) => {
  const source = new SourceStore(text, key).snapshot()
  const lengths = source.metrics
  return {
    name,
    input:
      seam === undefined
        ? [units(text)]
        : [
            { unit: 120, repeat: 512 },
            units(text.slice(512, 514)),
            { unit: 121, repeat: 512 },
          ],
    metrics: lengths,
    lineBreak: preferredLineBreak(source),
    lineStarts: offsets(source.lineCount - 1).map((line) =>
      source.lineStart(line + 1),
    ),
    raw: positionSample(text.length, seam).map((at) => {
      const line = source.lineAt(at)
      return [
        at,
        source.rawToEditor(at),
        source.rawToByte(at),
        source.isEditBoundary(at),
        line ? [line.number, line.from, line.to] : null,
        source.isWhitespace(at),
      ]
    }),
    editor: positionSample(lengths.normalizedUnits, seam).map((at) => [
      at,
      source.editorToRaw(at),
    ]),
    bytes: positionSample(lengths.utf8Bytes, seam).map((at) => [
      at,
      source.byteToRaw(at),
    ]),
    ...(seam === undefined
      ? {
          normalized: units(normalizedSource(text)),
          encoded: [...Buffer.from(text)],
        }
      : {}),
  }
})

const transactions = [
  [
    'adjacent deletions and astral replacement',
    'abcdefghi',
    [edit(1, 3, ''), edit(3, 4, ''), edit(6, 7, '🌱')],
  ],
  ['delete into a CRLF seam', '\rX\n\rY\n', [edit(1, 2, ''), edit(4, 5, '')]],
  ['insert into a CRLF seam', '\n', [edit(0, 0, '\r')]],
  ['insert following a CR', '\r', [edit(1, 1, '\n')]],
  [
    'raw line ending change only',
    'a\r\nb\nc',
    [edit(1, 3, '\n'), edit(4, 5, '\r\n')],
  ],
  [
    'normalized input with mixed endings',
    'a\r\nb\nc\r',
    [edit(0, 1, 'A'), edit(2, 3, 'B\nnew'), edit(6, 6, '!')],
    true,
  ],
].map(([name, text, input, editor]) => {
  const store = new SourceStore(text, key)
  const before = store.snapshot()
  const changes = editor ? sourceChangesFromEditor(before, input) : input
  const normalized = editorChangesFromSource(before, changes)
  const prepared = store.prepare({
    document: key,
    operationId: 'fixture',
    baseVersion: 0,
    contentVersion: 1,
    origin: 'source',
    historyGroup: 'fixture',
    changes,
  })
  return {
    name,
    source: units(text),
    ...(editor ? { editorInput: edits(input) } : {}),
    raw: edits(changes),
    projected: edits(normalized),
    after: units(store.commit(prepared).materialize()),
  }
})

process.stdout.write(`${JSON.stringify({ sources, transactions })}\n`)
