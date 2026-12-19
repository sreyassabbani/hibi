import assert from 'node:assert/strict'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import test from 'node:test'
import { electron, waitForAsync, waitForDocumentEditor } from './electron.mjs'
import { pressShortcut } from './keyboard.mjs'

const mod = process.platform === 'darwin' ? 'Meta' : 'Control'

for (const via of ['shortcut', 'button']) {
  test(`closing the shown tab by ${via} keeps typing in the document shown in its place`, {
    timeout: 60000,
  }, async (t) => {
    const root = await mkdtemp(join(tmpdir(), 'hibi-close-focus-'))
    await mkdir(join(root, 'profile'))
    await writeFile(join(root, 'a.md'), 'alpha\n')
    const app = await electron.launch({
      args: [resolve('.'), `--user-data-dir=${join(root, 'profile')}`],
    })
    t.after(async () => {
      await app.close()
      await rm(root, { recursive: true, force: true })
    })
    const page = await app.firstWindow()
    page.setDefaultTimeout(8000)
    await waitForDocumentEditor(app, page)
    const session = await page.context().newCDPSession(page)
    await session.send('Emulation.setFocusEmulationEnabled', { enabled: true })
    await app.evaluate(
      ({ dialog }, path) => {
        dialog.showOpenDialog = async () => ({
          canceled: false,
          filePaths: [path],
        })
        dialog.showMessageBox = async () => ({ response: 1 })
      },
      join(root, 'a.md'),
    )
    await pressShortcut(app, `${mod}+o`)
    await waitForAsync(
      page,
      async () => (await window.hibi.getDocument()).name === 'a.md',
    )
    await pressShortcut(app, `${mod}+n`)
    await waitForAsync(
      page,
      async () => (await window.hibi.getDocument()).tabs.length === 2,
    )
    if (via === 'shortcut') await pressShortcut(app, `${mod}+w`)
    else await page.getByRole('button', { name: /^Close untitled/ }).click()
    await waitForAsync(
      page,
      async () => (await window.hibi.getDocument()).name === 'a.md',
    )
    await page.waitForFunction(() =>
      document.activeElement?.classList.contains('cm-content'),
    )
    await page.keyboard.type('zz')
    await waitForAsync(page, async () =>
      (await window.hibi.getDocument()).markdown.includes('zz'),
    )
    assert.match(
      await page.evaluate(
        async () => (await window.hibi.getDocument()).markdown,
      ),
      /zz/,
    )
  })
}
