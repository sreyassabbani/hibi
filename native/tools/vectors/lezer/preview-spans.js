// From the repository root, regenerate with
// node_modules/.bin/esbuild native/tools/vectors/lezer/preview-spans.js --bundle --minify --outfile=native/crates/hibi-lezer-md/src/preview.js
import './properties.js'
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

// Same characters and boundaries as the workspace tag syntax. Lezer consumes code, URLs,
// escapes and other opaque spans before the tag parser can see their contents.
const tagName = /[\p{L}\p{N}_-]+(?:\/[\p{L}\p{N}_-]+)*/uy
const tagStart = /[\s([{]/u
const tagSyntax = {
  defineNodes: ['Hashtag'],
  parseInline: [
    {
      name: 'Hashtag',
      parse(cx, next, pos) {
        if (next !== 35) return -1
        const at = pos - cx.offset
        if (at && !tagStart.test(cx.text[at - 1])) return -1
        tagName.lastIndex = at + 1
        const match = tagName.exec(cx.text)
        if (!match || !/[\p{L}_]/u.test(match[0])) return -1
        return cx.addElement(cx.elt('Hashtag', pos, pos + 1 + match[0].length))
      },
    },
  ],
}

const markdown = parser.configure([
  GFM,
  obsidianSyntax,
  inlineMathSyntax,
  blockMathSyntax,
  tagSyntax,
])

// The kinds arrive as indexes into this list, so a note's thousands of nodes cross into Rust as
// numbers instead of strings.
const kindNames = markdown.nodeSet.types.map((type) => type.name)
const tagKind = kindNames.indexOf('Hashtag')
const opaqueKinds = new Set(
  markdown.nodeSet.types
    .filter(
      ({ name }) =>
        /^(?:ATX|Setext)Heading/.test(name) ||
        name === 'Link' ||
        name === 'Image',
    )
    .map(({ id }) => id),
)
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
  let opaque = 0
  tree.iterate({
    enter({ type, from, to }) {
      if (opaqueKinds.has(type.id)) opaque = Math.max(opaque, to)
      if (type.id === tagKind && from < opaque) return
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

// The note being edited. Lezer reuses the parts of its last tree that an edit left alone, but
// walking a long note's whole tree costs far more than parsing the change, so the caller keeps
// each top-level block's nodes and asks only for the blocks it hasn't seen.
let fragments = []
let lastFrontmatter = 0
let blocks = []

/**
 * Parses `source`, which differs from the last one only between these UTF-16 offsets. Returns
 * the end of the frontmatter and the root's kind, start and end, then the same three numbers
 * for each top-level block.
 */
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
  const out = [end, tree.type.id, 0, tree.length]
  blocks = []
  let root = true
  tree.iterate({
    enter(node) {
      if (root) {
        root = false
        return true
      }
      out.push(node.type.id, node.from, node.to)
      blocks.push(node.node)
      return false
    },
  })
  return out
}

/**
 * The nodes of the last parse's top-level blocks at `indexes`: for each, a count of numbers,
 * then kind, start and end triples measured from the block's start.
 */
globalThis.previewBlocks = (indexes) => {
  const out = []
  for (const index of indexes) {
    const nodes = spans(blocks[index].toTree(), 0)
    out.push(nodes.length)
    for (const value of nodes) out.push(value)
  }
  return out
}
