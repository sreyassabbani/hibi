import assert from 'node:assert/strict'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import test from 'node:test'
import {
  electron,
  openInDocumentEditor,
  waitForDocumentEditor,
  waitForFormattedEditor,
} from './electron.mjs'
import { clickMenu, pressShortcut } from './keyboard.mjs'
import { waitForAsync } from './poll.mjs'

test('modified link clicks, note/settings history, and file-menu remote imports', {
  timeout: 40000,
}, async (t) => {
  const root = await mkdtemp(join(tmpdir(), 'hibi-navigation-'))
  await writeFile(
    join(root, 'a.md'),
    '[next](b.md)\n\n[web](https://example.com/)',
  )
  await writeFile(join(root, 'b.md'), '# second')
  const server = createServer((request, response) => {
    response.setHeader(
      'Content-Type',
      request.url === '/html' ? 'text/html' : 'text/markdown',
    )
    response.end(
      request.url === '/large' ? 'x'.repeat(2097153) : '# remote note',
    )
  })
  await new Promise((done) => server.listen(0, '127.0.0.1', done))
  // Register first so a failed Electron launch or close cannot leak the listener.
  t.after(
    () =>
      new Promise((done) => {
        server.close(done)
        server.closeAllConnections()
      }),
  )
  const url = `http://127.0.0.1:${server.address().port}`
  const app = await electron.launch({
    args: [resolve('.'), `--user-data-dir=${join(root, 'profile')}`],
  })
  t.after(async () => {
    await app.evaluate(({ dialog }) => {
      dialog.showMessageBox = async () => ({ response: 1 })
    })
    await app.close()
    await rm(root, { recursive: true, force: true })
  })
  const page = await app.firstWindow()
  await waitForFormattedEditor(app, page)
  page.setDefaultTimeout(6000)
  const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
  await app.evaluate(
    ({ dialog, shell }, path) => {
      dialog.showOpenDialog = async () => ({
        canceled: false,
        filePaths: [path],
      })
      dialog.showMessageBox = async () => ({ response: 1 })
      shell.openExternal = async (url) => {
        globalThis.lastExternal = url
        globalThis.externalOpened?.()
      }
    },
    join(root, 'a.md'),
  )
  const rich = page.getByRole('textbox', { name: /document editor/i })
  await waitForDocumentEditor(app, page)
  await pressShortcut(app, `${mod}+o`)
  await rich.getByRole('link', { name: /^next$/i, exact: true }).waitFor()
  await rich
    .getByRole('link', { name: /^web$/i, exact: true })
    .click({ modifiers: ['Shift'] })
  // The open reaches main after the click returns.
  assert.equal(
    await app.evaluate(
      () =>
        new Promise((resolve) => {
          globalThis.externalOpened = () => resolve(globalThis.lastExternal)
          if (globalThis.lastExternal) globalThis.externalOpened()
        }),
    ),
    'https://example.com/',
  )
  await rich.getByRole('link', { name: /^next$/i, exact: true }).click()
  assert.equal(
    (await page.evaluate(() => window.hibi.getDocument())).name,
    'a.md',
  )
  const waitName = async (name) => {
    await waitForAsync(
      page,
      async (name) => (await window.hibi.getDocument()).name === name,
      name,
    )
    await page.waitForFunction(
      () =>
        document.querySelector('.app').getAttribute('aria-busy') === 'false',
    )
  }
  if (process.platform === 'darwin') {
    await rich
      .getByRole('link', { name: /^next$/i, exact: true })
      .click({ modifiers: ['Control', 'Meta'] })
    await waitName('b.md')
    await pressShortcut(app, `${mod}+[`)
    await waitName('a.md')
  }
  await rich
    .getByRole('link', { name: /^next$/i, exact: true })
    .click({ modifiers: ['Shift'] })
  await waitName('b.md')
  await pressShortcut(app, `${mod}+[`)
  await waitName('a.md')
  await pressShortcut(app, `${mod}+]`)
  await waitName('b.md')
  // History switches tabs without discarding the other note's draft.
  const heading = rich.getByRole('heading', { name: 'second', exact: true })
  await heading.waitFor()

  await heading.click()
  await page.keyboard.press('End')
  for (let i = 0; i < 'second'.length; i++)
    await page.keyboard.press('Shift+ArrowLeft')
  assert.equal(await page.evaluate(() => getSelection().toString()), 'second')
  await page.keyboard.insertText('unsaved second')

  await app.evaluate(({ dialog }) => {
    dialog.showMessageBox = async () => ({ response: 2 })
  })
  await pressShortcut(app, `${mod}+[`)
  await waitName('a.md')
  await page.getByRole('tab', { name: /^b\.md$/i, exact: true }).click()
  await waitName('b.md')
  assert.equal(
    (await page.evaluate(() => window.hibi.getDocument())).markdown,
    '# unsaved second',
  )
  await app.evaluate(({ dialog }) => {
    dialog.showMessageBox = async () => ({ response: 1 })
  })
  await openInDocumentEditor(app, page, async () => {
    await pressShortcut(app, `${mod}+[`)
    await waitName('a.md')
  })
  await pressShortcut(app, `${mod}+Shift+\\`)
  const source = page.getByRole('textbox', { name: /markdown editor/i })
  await source.waitFor()
  await source.click()
  const point = await source.evaluate((element) => {
    const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT)
    while (walker.nextNode()) {
      const node = walker.currentNode
      const index = node.textContent.indexOf('b.md')
      if (index < 0) continue
      const range = document.createRange()
      range.setStart(node, index)
      range.setEnd(node, index + 1)
      const box = range.getBoundingClientRect()
      return { x: box.x + box.width / 2, y: box.y + box.height / 2 }
    }
  })
  assert.ok(point)
  await page.keyboard.down('Shift')
  await page.mouse.click(point.x, point.y)
  await page.keyboard.up('Shift')
  await waitName('b.md')
  await clickMenu(app, 'Settings')
  await page.getByRole('tab', { name: /^appearance$/i, exact: true }).click()
  await page.getByRole('tab', { name: /^hotkeys$/i, exact: true }).click()
  await pressShortcut(app, `${mod}+[`)
  await page
    .getByRole('tab', { name: /^appearance$/i, exact: true, selected: true })
    .waitFor()
  await pressShortcut(app, `${mod}+]`)
  await page
    .getByRole('tab', { name: /^hotkeys$/i, exact: true, selected: true })
    .waitFor()
  await page.keyboard.press('Escape')
  await page.waitForFunction(
    () => document.querySelector('.app').dataset.screen === 'editor',
  )
  const beforeSettings = (await page.evaluate(() => window.hibi.getDocument()))
    .markdown
  await clickMenu(app, 'Settings')
  const back = page.getByRole('button', { name: /^back to app$/i, exact: true })
  const categoryTab = page.getByRole('tab', { name: /^about$/i, exact: true })
  const backBounds = await back.boundingBox()
  const tabBounds = await categoryTab.boundingBox()
  const scrollbarWidth = await page
    .locator('.settings-sidebar .sidebar-scroll')
    .evaluate((scroll) => scroll.offsetWidth - scroll.clientWidth)
  assert.equal(backBounds.x, tabBounds.x)
  assert.ok(Math.abs(backBounds.width - tabBounds.width - scrollbarWidth) < 1)
  assert.ok(backBounds.y + backBounds.height < tabBounds.y)
  await back.click()
  await page.waitForFunction(
    () => document.querySelector('.app').dataset.screen === 'editor',
  )
  assert.equal(
    (await page.evaluate(() => window.hibi.getDocument())).markdown,
    beforeSettings,
  )
  async function remote(address) {
    await app.evaluate(({ Menu }) =>
      Menu.getApplicationMenu()
        .items.find((item) => item.label === 'File')
        .submenu.items.find((item) => item.label === 'Open from URL…')
        .click(),
    )
    const dialog = page.getByRole('dialog', {
      name: /^open from URL$/i,
      exact: true,
    })
    await dialog.getByLabel(/^markdown url$/i, { exact: true }).fill(address)
    await dialog.getByRole('button', { name: /^open$/i, exact: true }).click()
  }
  await remote(`${url}/readme.md`)
  await waitName('readme.md')
  const imported = await page.evaluate(() => window.hibi.getDocument())
  assert.equal(imported.markdown, '# remote note')
  assert.equal(imported.dirty, true)
  await remote(`${url}/html`)
  await page
    .getByText(
      /this url points to a web page\. use a direct link to the raw text file\./i,
    )
    .waitFor()
  assert.equal(
    (await page.evaluate(() => window.hibi.getDocument())).markdown,
    '# remote note',
  )
  await remote(`${url}/large`)
  await page
    .getByText(/the download exceeds the 2 mib response limit\./i)
    .waitFor()
  await assert.rejects(
    page.evaluate(() => window.hibi.openRemoteDocument('file:///etc/passwd')),
  )
  await assert.rejects(
    page.evaluate(async () =>
      window.hibi.openDocumentLink(
        'javascript:alert(1)',
        (await window.hibi.getDocument()).revision,
      ),
    ),
  )
})

test('Shift+Enter follows links under cursor in formatted and source views', {
  timeout: 40000,
}, async (t) => {
  const root = await mkdtemp(join(tmpdir(), 'hibi-shift-enter-'))
  await writeFile(join(root, 'a.md'), '[next](b.md)\n\nplain text')
  await writeFile(join(root, 'b.md'), '# second\n\n[back](a.md)')
  const app = await electron.launch({
    args: [resolve('.'), `--user-data-dir=${join(root, 'profile')}`],
  })
  t.after(async () => {
    await app.evaluate(({ dialog }) => {
      dialog.showMessageBox = async () => ({ response: 1 })
    })
    await app.close()
    await rm(root, { recursive: true, force: true })
  })
  const page = await app.firstWindow()
  await waitForFormattedEditor(app, page)
  page.setDefaultTimeout(6000)
  const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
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
  const waitName = async (name) => {
    await waitForAsync(
      page,
      async (name) => (await window.hibi.getDocument()).name === name,
      name,
    )
    await page.waitForFunction(
      () =>
        document.querySelector('.app').getAttribute('aria-busy') === 'false',
    )
  }
  await waitName('a.md')

  // Formatted view: cursor at index 0 of [next](b.md) follows link on Shift+Enter.
  const formatted = page.getByRole('textbox', { name: /document editor/i })
  await formatted.click()
  await page.keyboard.press(`${mod}+ArrowUp`)
  await page.keyboard.press('Shift+Enter')
  await waitName('b.md')

  // Source view: cursor at index 0 of [back](a.md) follows link on Shift+Enter.
  await pressShortcut(app, `${mod}+Shift+\\`)
  const source = page.getByRole('textbox', { name: /markdown editor/i })
  await source.waitFor()
  await source.click()
  await page.keyboard.press(`${mod}+ArrowDown`)
  await page.keyboard.press(
    process.platform === 'darwin' ? 'Meta+ArrowLeft' : 'Home',
  )
  await page.keyboard.press('Shift+Enter')
  await waitName('a.md')

  // Source view: cursor at index 0 of [next](b.md) follows markdown link on Shift+Enter.
  await source.click()
  await page.keyboard.press(`${mod}+ArrowUp`)
  await page.keyboard.press('Shift+Enter')
  await waitName('b.md')

  // Back in a.md, Shift+Enter on plain text inserts a newline instead of navigating.
  await pressShortcut(app, `${mod}+[`)
  await waitName('a.md')
  await source.click()
  await page.keyboard.press(`${mod}+ArrowDown`)
  await page.keyboard.press(
    process.platform === 'darwin' ? 'Meta+ArrowLeft' : 'Home',
  )
  await page.keyboard.press('Shift+Enter')
  assert.equal(
    (await page.evaluate(() => window.hibi.getDocument())).name,
    'a.md',
  )
  assert.match(
    (await page.evaluate(() => window.hibi.getDocument())).markdown,
    /\n\n\nplain text$/,
  )
})

test('closing the last open document tab then Cmd+N and Cmd+[ does not wedge back history', {
  timeout: 40000,
}, async (t) => {
  const root = await mkdtemp(join(tmpdir(), 'hibi-nav-empty-'))
  await writeFile(join(root, 'a.md'), '# first')
  await writeFile(join(root, 'b.md'), '# second')
  const app = await electron.launch({
    args: [resolve('.'), `--user-data-dir=${join(root, 'profile')}`],
  })
  t.after(async () => {
    await app.evaluate(({ dialog }) => {
      dialog.showMessageBox = async () => ({ response: 1 })
    })
    await app.close()
    await rm(root, { recursive: true, force: true })
  })
  const page = await app.firstWindow()
  await waitForFormattedEditor(app, page)
  await waitForDocumentEditor(app, page)
  page.setDefaultTimeout(6000)
  const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
  const openFile = async (file, expectedName) => {
    await app.evaluate(({ dialog }, selected) => {
      dialog.showOpenDialog = async () => ({
        canceled: false,
        filePaths: [selected],
      })
      dialog.showMessageBox = async () => ({ response: 1 })
    }, file)
    await pressShortcut(app, `${mod}+o`)
    await waitForAsync(
      page,
      async (name) => (await window.hibi.getDocument()).name === name,
      expectedName,
    )
    await page.waitForFunction(
      () =>
        document.querySelector('.app').getAttribute('aria-busy') === 'false',
    )
  }

  await openFile(join(root, 'a.md'), 'a.md')
  await pressShortcut(app, `${mod}+w`)
  await waitForAsync(
    page,
    async () => (await window.hibi.getDocument()).tabs.length === 0,
  )
  await page.waitForFunction(
    () => document.querySelector('.app').getAttribute('aria-busy') === 'false',
  )

  // Cmd+N after closing the last tab must not push a phantom tab ID onto back.
  await pressShortcut(app, `${mod}+n`)
  await waitForAsync(
    page,
    async () => (await window.hibi.getDocument()).tabs.length === 1,
  )
  await page.waitForFunction(
    () => document.querySelector('.app').getAttribute('aria-busy') === 'false',
  )
  assert.equal(
    await page.evaluate(() => window.hibi.navigateDocument('back')),
    null,
  )
  await pressShortcut(app, `${mod}+[`)
  assert.equal(await page.locator('[role="alert"]').count(), 0)

  // Subsequent navigation between open tabs works normally and is never wedged.
  await openFile(join(root, 'a.md'), 'a.md')
  await openFile(join(root, 'b.md'), 'b.md')
  await pressShortcut(app, `${mod}+[`)
  await waitForAsync(
    page,
    async () => (await window.hibi.getDocument()).name === 'a.md',
  )
  await pressShortcut(app, `${mod}+]`)
  await waitForAsync(
    page,
    async () => (await window.hibi.getDocument()).name === 'b.md',
  )

  // Closing the active tab when it is above a.md on Back also skips self-loops cleanly.
  await pressShortcut(app, `${mod}+w`)
  await waitForAsync(
    page,
    async () => (await window.hibi.getDocument()).name === 'a.md',
  )
  assert.equal(
    await page.evaluate(() => window.hibi.navigateDocument('back')),
    null,
  )
})
