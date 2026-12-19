// Run from the repository root:
// node native/tools/vectors/semantics/generate.mjs | npm exec biome -- format --stdin-file-path=vectors.json > native/crates/hibi-semantics/tests/vectors.json
import { countText } from '../../../../src/addons/word-count/count.ts'
import { outlineLabel } from '../../../../src/renderer/src/outline-label.ts'

const counts = [
  ['empty', ''],
  ['symbols only', '👨‍👩‍👧‍👦 ! 🇵🇭'],
  ['raw Markdown', '**literal** [link](https://example.com/a)\r\n\r\nlast'],
  ['rendered text', 'literal link\nlast'],
  ['CRLF and grapheme seams', 'carriage\r\n👩🏽‍💻 é 🇵🇭'],
  ['mixed line endings', 'a\r\n\n\r\r\nb'],
  ['leading combining mark', '中文\r\n\u0301a\r中文'],
  [
    'contractions and punctuation',
    "don't can’t mother-in-law 3.14 12,345 @home #news",
  ],
  ['word-like joined and keycap sequences', 'A\u200D B 1️⃣ ©️'],
  ['Indic conjuncts', 'नमस्ते दुनिया क्षि'],
  ['Hebrew and Arabic', 'שלום עולם العربية ١٢٣'],
  ['Chinese', '繁體中文和简体中文'],
  ['Japanese', 'こんにちは世界。日本語です。'],
  ['Thai', 'ทุกสองสัปดาห์'],
  ['Korean', '안녕하세요 세계'],
]

const labels = [
  ['empty', []],
  ['blank text', [' ', '\n\t']],
  ['plain text runs', ['  heading   ', 'with\n', ' spaces  ']],
  ['adjacent runs without separator', ['co', '', 'de']],
  ['ECMAScript whitespace', ['\uFEFF\u00A0a\u202F\u3000b\u0085c\u2028']],
  [
    'inline formula',
    ['  text ', '  before\t', { latex: '\\bar x' }, '\n after  '],
  ],
  ['formula only', [{ latex: 'P_{k,(a,b)}(x,y) + R_{k,(a,b)}(x,y)' }]],
  ['multiline LaTeX', ['Lines ', { latex: 'p\n+q' }, ' title']],
  ['blank formula', ['Blank  ', { latex: '' }, '  body']],
  ['blank label with formula', [' ', { latex: '' }, ' ']],
  ['adjacent formulas', [{ latex: ' x ' }, '', { latex: ' y ' }]],
  ['spaces across formulas', [{ latex: 'x' }, '  ', '', '   ', { latex: 'y' }]],
]

console.log(
  JSON.stringify(
    {
      counts: counts.map(([name, text]) => ({
        name,
        text,
        expected: countText(text),
      })),
      labels: labels.map(([name, parts]) => ({
        name,
        parts,
        expected: outlineLabel(parts),
      })),
    },
    null,
    2,
  ),
)
