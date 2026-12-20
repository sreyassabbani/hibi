// From the repository root, regenerate with
// node_modules/.bin/esbuild native/tools/vectors/lezer/preview-spans.js --bundle --minify --outfile=native/crates/hibi-lezer-md/src/preview.js
import { TreeFragment } from '@lezer/common'
import { GFM, parser } from '@lezer/markdown'
import { obsidianSyntax } from '../../../../src/addons/markdown/formatted-syntax'
import {
  blockMathSyntax,
  inlineMathSyntax,
} from '../../../../src/addons/math/formatted-syntax'
import {
  maximumFrontmatterUnits,
  readFrontmatter,
} from '../../../../src/shared/frontmatter.ts'

const markdown = parser.configure([
  GFM,
  obsidianSyntax,
  inlineMathSyntax,
  blockMathSyntax,
])

// The kinds arrive as indexes into this list, so a note's thousands of nodes cross into Rust as
// numbers instead of strings.
const kindNames = markdown.nodeSet.types.map((type) => type.name)
const frontmatterKind = kindNames.length
kindNames.push('Frontmatter')
globalThis.previewKinds = () => kindNames

let knownPrefix = ''
let knownEnd = 0
function frontmatterEnd(source) {
  if (!/^(?:\uFEFF)?---[ \t]*(?:\r\n?|\n)/.test(source)) return 0
  if (
    knownPrefix &&
    (source === knownPrefix ||
      (source.startsWith(knownPrefix) && /[\r\n]$/.test(knownPrefix)))
  )
    return knownEnd
  const block = readFrontmatter(source.slice(0, maximumFrontmatterUnits))
  if (!block) return 0
  const close = /^(?:---|\.\.\.)[ \t]*/.exec(block.closing)?.[0]
  if (!close) return 0
  const end = block.opening.length + block.yaml.length + close.length
  if (end >= maximumFrontmatterUnits) return 0
  // Include the closing line's newline when caching so a longer line can't match.
  const lineBreak = /^(?:\r\n?|\n)/.exec(source.slice(end, end + 2))
  knownPrefix = source.slice(0, end + (lineBreak?.[0].length ?? 0))
  knownEnd = end
  return end
}

function withoutFrontmatter(source, end) {
  if (!end) return source
  return source.slice(0, end).replace(/[^\r\n]/g, ' ') + source.slice(end)
}

function spans(tree, end) {
  const out = []
  tree.iterate({
    enter({ type, from, to }) {
      out.push(type.id, from, to)
      if (out.length === 3 && end) out.push(frontmatterKind, 0, end)
    },
  })
  return out
}

globalThis.previewSpans = (source) => {
  const end = frontmatterEnd(source)
  return spans(markdown.parse(withoutFrontmatter(source, end)), end)
}

// The note being edited. Lezer reuses the parts of its last tree that an edit left alone.
let fragments = []
let lastFrontmatter = 0

/** Parses `source`, which differs from the last one only between these UTF-16 offsets. */
globalThis.previewEdit = (source, fromA, toA, toB) => {
  const end = frontmatterEnd(source)
  const kept =
    lastFrontmatter === end
      ? TreeFragment.applyChanges(fragments, [
          { fromA, toA, fromB: fromA, toB },
        ])
      : []
  const tree = markdown.parse(withoutFrontmatter(source, end), kept)
  fragments = TreeFragment.addTree(tree, kept)
  lastFrontmatter = end
  return spans(tree, end)
}
