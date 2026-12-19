import assert from 'node:assert/strict'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import test from 'node:test'
import {
  electron,
  waitForAppState,
  waitForDocumentEditor,
  waitForFormattedEditor,
} from './electron.mjs'
import { pressShortcut } from './keyboard.mjs'
import { waitForAsync } from './poll.mjs'

test('quick open, workspace search line jump, backlinks toggle, and find input focus shadow', {
  timeout: 60000,
}, async (t) => {
  const profile = await mkdtemp(join(tmpdir(), 'hibi-quick-search-profile-'))
  const root = await mkdtemp(join(tmpdir(), 'hibi-quick-search-files-'))
  await mkdir(join(root, 'notes'), { recursive: true })
  await writeFile(
    join(root, 'index.md'),
    '# Index\n\nSee [[alpha-guide]] for details.\n',
  )
  await writeFile(
    join(root, 'notes', 'alpha-guide.md'),
    '# Alpha Guide\n\nFirst line\nLine with quantum needle here\nLast line\n',
  )
  await writeFile(join(root, 'notes', 'beta.md'), '# Beta\n\nOther content\n')

  const app = await electron.launch({
    args: [resolve('.'), `--user-data-dir=${profile}`],
  })
  t.after(async () => {
    await app.evaluate(({ dialog }) => {
      dialog.showMessageBox = async () => ({ response: 1 })
    })
    await app.close()
    await rm(profile, { recursive: true, force: true })
    await rm(root, { recursive: true, force: true })
  })
  await app.evaluate(({ dialog }, rootPath) => {
    dialog.showOpenDialog = async () => ({
      canceled: false,
      filePaths: [rootPath],
    })
    dialog.showMessageBox = async () => ({ response: 1 })
  }, root)

  const page = await app.firstWindow()
  await waitForFormattedEditor(app, page)
  page.setDefaultTimeout(8000)
  const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
  await waitForDocumentEditor(app, page)

  // Open the temporary workspace.
  await pressShortcut(app, `${mod}+Shift+o`)
  await waitForAppState(page, async () => !!(await window.hibi.getWorkspace()))
  await waitForDocumentEditor(app, page)

  // 1. Quick open (Cmd+P) fuzzy-matches and opens notes/alpha-guide.md.
  await pressShortcut(app, `${mod}+p`)
  const quickDialog = page.getByRole('dialog', { name: /quick open/i })
  await quickDialog.waitFor()
  const fileInput = page.getByRole('combobox', { name: /search files/i })
  await fileInput.fill('agui')
  await quickDialog.getByRole('option', { name: /alpha-guide\.md/i }).waitFor()
  await fileInput.press('Enter')
  await quickDialog.waitFor({ state: 'hidden' })
  await waitForAsync(
    page,
    async () =>
      (await window.hibi.getWorkspace())?.activePath === 'notes/alpha-guide.md',
  )
  await waitForDocumentEditor(app, page)

  // 2. Toggle backlinks (Cmd+;) shows index.md linking to alpha-guide.md.
  await pressShortcut(app, `${mod}+;`)
  const backlinksSidebar = page.getByRole('complementary', {
    name: /backlinks/i,
  })
  await backlinksSidebar.waitFor()
  await backlinksSidebar.getByText('index.md').waitFor()
  await pressShortcut(app, `${mod}+;`)
  await backlinksSidebar.waitFor({ state: 'hidden' })

  // 3. Open index.md first, then Cmd+Shift+F searches workspace and jumps to line 4 of alpha-guide.md.
  await pressShortcut(app, `${mod}+p`)
  await quickDialog.waitFor()
  await fileInput.fill('index')
  await quickDialog.getByRole('option', { name: /index\.md/i }).waitFor()
  await fileInput.press('Enter')
  await quickDialog.waitFor({ state: 'hidden' })
  await waitForAsync(
    page,
    async () => (await window.hibi.getWorkspace())?.activePath === 'index.md',
  )
  await waitForDocumentEditor(app, page)

  await pressShortcut(app, `${mod}+Shift+f`)
  const searchSidebar = page.getByRole('complementary', { name: /^search$/i })
  await searchSidebar.waitFor()
  const searchInput = searchSidebar.getByRole('textbox', {
    name: /search workspace/i,
  })
  await searchInput.fill('quantum needle')
  const matchButton = searchSidebar.locator('.workspace-search-match').first()
  await matchButton.waitFor()
  await matchButton.click()

  await waitForAsync(
    page,
    async () =>
      (await window.hibi.getWorkspace())?.activePath === 'notes/alpha-guide.md',
  )
  await waitForDocumentEditor(app, page)
  await waitForDocumentEditor(app, page)
  await waitForAsync(page, () => {
    const text = window.getSelection()?.anchorNode?.textContent ?? ''
    return text.includes('Line with quantum needle here')
  })

  // 4. Find bar (Cmd+F) inline input suppresses controls.css bottom-border box-shadow.
  await pressShortcut(app, `${mod}+f`)
  const findInput = page
    .locator('.find-bar')
    .getByRole('textbox', { name: /find in document/i })
  await findInput.waitFor()
  await findInput.focus()
  assert.equal(
    await findInput.evaluate((el) => getComputedStyle(el).boxShadow),
    'none',
  )
  await findInput.press('Escape')

  // 5. New tab (Cmd+T) opens a blank page with Open a page (Cmd+O) and Create a new page (Cmd+N).
  await pressShortcut(app, `${mod}+t`)
  const blankTab = page.getByRole('tab', { name: /^new tab$/i })
  await blankTab.waitFor()
  const blankPanel = page.locator('.blank-tab-page')
  await blankPanel.waitFor()
  const openPageButton = blankPanel.getByRole('button', {
    name: /open a page/i,
  })
  const newPageButton = blankPanel.getByRole('button', {
    name: /create a new page/i,
  })
  await openPageButton.waitFor()
  await newPageButton.waitFor()

  // Clicking "Open a page" opens Quick Open; choosing a note consumes the blank tab.
  await openPageButton.click()
  await quickDialog.waitFor()
  await fileInput.fill('beta')
  await quickDialog.getByRole('option', { name: /beta\.md/i }).waitFor()
  await fileInput.press('Enter')
  await quickDialog.waitFor({ state: 'hidden' })
  await waitForAsync(
    page,
    async () =>
      (await window.hibi.getWorkspace())?.activePath === 'notes/beta.md',
  )
  assert.equal(await page.getByRole('tab', { name: /^new tab$/i }).count(), 0)

  // Opening another blank tab (Cmd+T) and pressing Cmd+N creates a new untitled page and replaces the blank tab.
  await pressShortcut(app, `${mod}+t`)
  await blankPanel.waitFor()
  await pressShortcut(app, `${mod}+n`)
  await blankPanel.waitFor({ state: 'hidden' })
  await waitForAsync(
    page,
    async () => (await window.hibi.getDocument())?.name === 'untitled.md',
  )
  assert.equal(await page.getByRole('tab', { name: /^new tab$/i }).count(), 0)

  // Opening a blank tab and pressing Cmd+W closes just the blank tab.
  await pressShortcut(app, `${mod}+t`)
  await blankPanel.waitFor()
  await pressShortcut(app, `${mod}+w`)
  await blankPanel.waitFor({ state: 'hidden' })
  assert.equal(await page.getByRole('tab', { name: /^new tab$/i }).count(), 0)

  // 6. Ctrl+Tab / Ctrl+Shift+Tab cycle across doc tabs + New tab, and closing doc tabs never traps switching.
  await pressShortcut(app, `${mod}+t`)
  await blankPanel.waitFor()
  // Cycle backward from New tab into the last document tab (untitled.md) and forward back into New tab.
  await pressShortcut(app, 'Control+Shift+Tab')
  await blankPanel.waitFor({ state: 'hidden' })
  await waitForDocumentEditor(app, page)
  await pressShortcut(app, 'Control+Tab')
  await blankPanel.waitFor()

  // Clicking an inactive doc tab from New tab activates that doc tab cleanly and keeps only one active pill.
  const betaTab = page.getByRole('tab', { name: /beta\.md/i })
  await betaTab.hover()
  const hoverButtonBg = await betaTab.evaluate(
    (el) => getComputedStyle(el).backgroundColor,
  )
  assert.equal(hoverButtonBg, 'rgba(0, 0, 0, 0)')
  await betaTab.click()
  await blankPanel.waitFor({ state: 'hidden' })
  await waitForAsync(
    page,
    async () =>
      (await window.hibi.getWorkspace())?.activePath === 'notes/beta.md',
  )
  assert.equal(
    await page.locator('.document-tab[data-active="true"]').count(),
    1,
  )

  // Closing document tabs with Cmd+W allows switching back to remaining tabs, and closing all surfaces New tab.
  await pressShortcut(app, `${mod}+w`)
  await waitForAsync(
    page,
    async () =>
      !(await window.hibi.getDocument())?.tabs.some(
        (tab) => tab.name === 'beta.md',
      ),
  )
  const alphaTab = page.getByRole('tab', { name: /alpha-guide\.md/i })
  await alphaTab.click()
  await waitForAsync(
    page,
    async () =>
      (await window.hibi.getWorkspace())?.activePath === 'notes/alpha-guide.md',
  )

  // Close remaining document tabs while New tab stays open -> New tab becomes active cleanly.
  while (
    (await page.evaluate(
      async () => (await window.hibi.getDocument()).tabs.length,
    )) > 0
  ) {
    await pressShortcut(app, `${mod}+w`)
    await page.waitForTimeout(100)
  }
  await blankPanel.waitFor()
  assert.equal(
    await page.locator('.document-tab[data-active="true"]').count(),
    1,
  )
})
