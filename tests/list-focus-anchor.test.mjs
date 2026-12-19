import assert from 'node:assert/strict'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import test from 'node:test'
import {
  after,
  before,
  electron,
  openInDocumentEditor,
  waitForAsync,
  waitForDocumentEditor,
} from './electron.mjs'
import { clickMenu, pressShortcut } from './keyboard.mjs'

const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
let app, page, folder
before(
  async () => {
    folder = await mkdtemp(join(tmpdir(), 'hibi-list-focus-'))
    await mkdir(join(folder, 'profile'))
    await writeFile(join(folder, 'profile', 'addons.json'), JSON.stringify({}))
    app = await electron.launch({
      args: [resolve('.'), `--user-data-dir=${join(folder, 'profile')}`],
    })
    await app.evaluate(({ dialog }) => {
      dialog.showMessageBox = async () => ({ response: 1 })
    })
    page = await app.firstWindow()
    page.setDefaultTimeout(20000)
    await waitForDocumentEditor(app, page)
    await page.reload()
    await waitForDocumentEditor(app, page)
    const session = await page.context().newCDPSession(page)
    await session.send('Emulation.setFocusEmulationEnabled', { enabled: true })
  },
  { timeout: 90000 },
)
after(
  async () => {
    await app?.close()
    if (folder) await rm(folder, { recursive: true, force: true })
  },
  { timeout: 30000 },
)

test('focusing tab- and space-indented list items in the app keeps their text in place', {
  timeout: 90000,
}, async () => {
  const doc =
    '- [[YouTube]]\n\t- its seems best to either:\n\t\t- go deeper with pedagogy\n\t\t- be more comprehensive\n- plain\n  - spaced child\n'
  const file = join(folder, 'probe.md')
  await writeFile(file, doc)
  await app.evaluate(({ dialog }, path) => {
    dialog.showOpenDialog = async () => ({ canceled: false, filePaths: [path] })
  }, file)
  await openInDocumentEditor(app, page, async () => {
    await pressShortcut(app, `${mod}+o`)
    await waitForAsync(
      page,
      async () => (await window.hibi.getDocument()).name === 'probe.md',
    )
  })
  await page
    .locator('.rich-pane:not([inert]) .cm-line', { hasText: 'go deeper' })
    .waitFor()
  const out = await page.evaluate(async () => {
    const view = document.querySelector('.rich-pane:not([inert]) .cm-content')
      .cmTile.root.view
    const d = view.state.doc.toString()
    const frame = () =>
      new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
    const x = (needle) => {
      const w = document.createTreeWalker(view.contentDOM, NodeFilter.SHOW_TEXT)
      while (w.nextNode()) {
        const i = w.currentNode.textContent.indexOf(needle)
        if (i < 0) continue
        const r = document.createRange()
        r.setStart(w.currentNode, i)
        r.setEnd(w.currentNode, i + 1)
        return r.getBoundingClientRect().left
      }
    }
    const res = {}
    for (const n of ['its seems', 'go deeper', 'be more', 'spaced child']) {
      view.dispatch({ selection: { anchor: d.length } })
      await frame()
      const a = x(n)
      view.dispatch({ selection: { anchor: d.indexOf(n) + 3 } })
      await frame()
      const b = x(n)
      res[n] = { a, b }
    }
    return res
  })
  for (const [name, { a, b }] of Object.entries(out))
    assert.ok(Math.abs(a - b) < 0.5, `${name} shifted: ${a} -> ${b}`)
})
