// Reads Markdown for exports. `npm run build` here rebuilds crates/hibi-lezer-md/src/export.js.
import { Marked, Renderer } from 'marked'
import { mathTokens } from './src/addons/math/syntax.ts'
import { readFrontmatter } from './src/shared/frontmatter.ts'
import { BlockTokenizer } from './src/shared/marked-blocks.ts'
import {
  highlightToken,
  wikiToken,
} from './src/shared/marked-obsidian.ts'

const escapeHtml = (text) =>
  text.replace(
    /[&<>"']/g,
    (c) =>
      ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[
        c
      ],
  )

globalThis.exportMarkdown = (source, resolve) => {
  const renderer = new Renderer()
  const anchor = (href, contents) =>
    href ? `<a href="${escapeHtml(href)}">${contents}</a>` : contents
  const image = (href, label) => {
    const alt = escapeHtml(label)
    return href ? `<img src="${escapeHtml(href)}" alt="${alt}">` : alt
  }
  renderer.html = ({ text }) => escapeHtml(text)
  renderer.link = function ({ href, tokens }) {
    return anchor(resolve('link', href), this.parser.parseInline(tokens))
  }
  renderer.image = ({ href, text }) => image(resolve('image', href), text)
  const marked = new Marked({
    renderer,
    tokenizer: new BlockTokenizer(),
    extensions: [
      ...(mathTokens.extensions ?? []).map((extension) => {
        const { name } = extension
        if (name !== 'inlineMath' && name !== 'blockMath') return extension
        return {
          ...extension,
          renderer: ({ latex, raw }) =>
            resolve(name, latex) ||
            (name === 'blockMath'
              ? `<pre>${escapeHtml(raw)}</pre>`
              : escapeHtml(raw)),
        }
      }),
      {
        name: 'obsidianWikiLink',
        level: 'inline',
        start: (text) => text.indexOf('[['),
        tokenizer(text, tokens) {
          return wikiToken(text, false, tokens)
        },
        renderer: ({ target, text }) =>
          anchor(resolve('wiki', target), escapeHtml(text)),
      },
      {
        name: 'obsidianEmbed',
        level: 'inline',
        start: (text) => text.indexOf('![['),
        tokenizer(text, tokens) {
          return wikiToken(text, true, tokens)
        },
        renderer: ({ target, text }) =>
          image(resolve('image', target), text === target ? '' : text),
      },
      {
        name: 'obsidianHighlight',
        level: 'inline',
        start: (text) => text.indexOf('=='),
        tokenizer: highlightToken,
        renderer: ({ text }) => `<mark>${escapeHtml(text)}</mark>`,
      },
    ],
  })
  return marked.parse(readFrontmatter(source)?.content ?? source, {
    async: false,
  })
}
