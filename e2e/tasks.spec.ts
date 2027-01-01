import { expect, test } from '@playwright/test'
import { openApp } from './app.ts'

test('Tasks renders 3 default columns, custom columns, priority, freeform tags, archive, and persists view mode across reload', async ({ page }) => {
  // A fourth column only leaves room for the side panel in a wider window.
  await page.setViewportSize({ width: 1500, height: 820 })
  await openApp(page, 'tasks', 'dirty')

  // Default 3 columns render cleanly without Testing.
  await expect(page.getByRole('region', { name: 'Task board' })).toBeVisible()
  for (const col of ['To do', 'In progress', 'Done']) {
    await expect(page.getByRole('region', { name: col })).toBeVisible()
  }
  await expect(page.getByRole('region', { name: 'Testing' })).toHaveCount(0)

  // Normal priority cards display no "Normal" priority pill.
  const normalCard = page.getByRole('button', { name: /Add KubeJS recipe bridge/ })
  await expect(normalCard).toBeVisible()
  await expect(normalCard.getByText('Normal')).toHaveCount(0)

  // Create a custom column before Done.
  await page.getByRole('button', { name: '+ Add column' }).click()
  await page.getByRole('textbox', { name: 'New column name' }).fill('Needs review')
  await page.getByRole('button', { name: 'Add', exact: true }).click()
  await expect(page.getByRole('region', { name: 'Needs review' })).toBeVisible()

  // Quick-add a task with priority + comma-separated tag autocomplete, and verify inspector opens.
  await page.getByRole('button', { name: /^New task/ }).click()
  const titleInput = page.getByRole('textbox', { name: 'New task title' })
  await expect(titleInput).toBeFocused()
  await titleInput.fill('Tune Create stress limits for chapter 2')
  await page.getByRole('combobox', { name: 'Priority' }).selectOption('high')
  const quickTagsInput = page.getByRole('combobox', { name: 'Tags' })
  await quickTagsInput.fill('balance, pe')
  const quickTagList = page.getByRole('listbox', { name: 'Tag suggestions' })
  await expect(quickTagList).toBeVisible()
  await expect(quickTagList.getByRole('option', { name: 'balance', exact: true })).toHaveCount(0)
  await quickTagList.getByRole('option', { name: 'performance', exact: true }).click()
  await expect(quickTagsInput).toHaveValue('balance, performance, ')
  await quickTagsInput.fill('balance, performance, kubejs')
  await page.getByRole('button', { name: 'Add', exact: true }).click()

  const inspector = page.getByRole('complementary', { name: 'Task details' })
  await expect(inspector).toBeVisible()
  await expect(inspector.getByRole('textbox', { name: 'Task title' })).toHaveValue('Tune Create stress limits for chapter 2')
  await expect(inspector.getByText('performance', { exact: true })).toBeVisible()
  await expect(inspector.getByText('kubejs', { exact: true })).toBeVisible()

  // Inspector tag input also autocompletes after a comma and commits all typed tags.
  const inspTagInput = inspector.getByRole('combobox', { name: 'Tags' })
  await inspTagInput.fill('server-tweak, co')
  const inspTagList = inspector.getByRole('listbox', { name: 'Tag suggestions' })
  await expect(inspTagList).toBeVisible()
  await inspTagList.getByRole('option', { name: 'content', exact: true }).click()
  await expect(inspector.getByText('server-tweak', { exact: true })).toBeVisible()
  await expect(inspector.getByText('content', { exact: true })).toBeVisible()

  // Append task to changelog.md.
  await inspector.getByRole('button', { name: 'Add to changelog' }).click()
  await expect(inspector.getByText('Added to changelog.md')).toBeVisible()

  // Link picker exposes File and Mod (no Server) and autocompletes real pack files and mods.
  await inspector.getByRole('button', { name: '+ Link' }).click()
  const linkKind = inspector.getByRole('combobox', { name: 'Link type' })
  await expect(linkKind.locator('option')).toHaveText(['File', 'Mod'])
  const linkInput = inspector.getByRole('combobox', { name: 'Link target' })
  await linkInput.fill('packraven')
  const fileListbox = inspector.getByRole('listbox', { name: 'Pack files' })
  await expect(fileListbox).toBeVisible()
  // Escape closes the autocomplete listbox first while keeping the link form open.
  await page.keyboard.press('Escape')
  await expect(fileListbox).toBeHidden()
  await expect(linkInput).toBeVisible()
  await linkInput.fill('packraven.to')
  await expect(fileListbox).toBeVisible()
  await fileListbox.getByRole('option', { name: /packraven\.toml/ }).click()
  await expect(inspector.getByRole('button', { name: 'Open in Files' })).toBeVisible()

  await inspector.getByRole('button', { name: '+ Link' }).click()
  await inspector.getByRole('combobox', { name: 'Link type' }).selectOption('mod')
  await inspector.getByRole('combobox', { name: 'Link target' }).fill('apoth')
  const modListbox = inspector.getByRole('listbox', { name: 'Installed mods' })
  await expect(modListbox).toBeVisible()
  await modListbox.getByRole('option', { name: /Apotheosis/ }).click()
  await expect(inspector.getByRole('button', { name: 'Open in Mods' })).toBeVisible()

  // Escape closes inspector first, then clears active filters.
  await page.getByRole('button', { name: 'High priority' }).click()
  await page.keyboard.press('Escape')
  await expect(inspector).toBeHidden()
  await expect(page.getByRole('button', { name: 'High priority' })).toHaveAttribute('aria-pressed', 'true')
  await page.keyboard.press('Escape')
  await expect(page.getByRole('button', { name: 'High priority' })).toHaveAttribute('aria-pressed', 'false')

  // Archive done from Done column header, verify Undo restores it, then archive again and reveal with Show archived.
  const doneCol = page.getByRole('region', { name: 'Done' })
  await doneCol.getByRole('button', { name: 'Archive done' }).click()
  await expect(doneCol.getByRole('button', { name: /Rebalance early iron/ })).toHaveCount(0)
  await page.getByRole('button', { name: 'Undo' }).click()
  await expect(doneCol.getByRole('button', { name: /Rebalance early iron/ })).toBeVisible()
  await doneCol.getByRole('button', { name: 'Archive done' }).click()
  await expect(doneCol.getByRole('button', { name: /Rebalance early iron/ })).toHaveCount(0)

  await page.getByRole('checkbox', { name: /Show archived/ }).check()
  await expect(doneCol.getByRole('button', { name: /Rebalance early iron/ })).toBeVisible()

  // Switch to List view, change Group by to Priority, and confirm persistence across reload.
  await page.getByRole('button', { name: 'List', exact: true }).click()
  await expect(page.getByRole('region', { name: 'Task list' })).toBeVisible()
  await page.getByRole('combobox', { name: 'Group tasks by' }).selectOption('priority')
  await expect(page.getByRole('heading', { level: 3, name: 'Critical priority' })).toBeVisible()

  await page.reload()
  await page.getByRole('heading', { level: 2, name: 'Tasks' }).waitFor()
  await expect(page.getByRole('region', { name: 'Task list' })).toBeVisible()
  await expect(page.getByRole('combobox', { name: 'Group tasks by' })).toHaveValue('priority')
  await expect(page.getByRole('checkbox', { name: /Show archived/ })).toBeChecked()
})

test('Board cards drag and drop between columns and support right-click archive menu', async ({ page }) => {
  await openApp(page, 'tasks', 'dirty')

  const todoCol = page.getByRole('region', { name: 'To do' })
  const doingCol = page.getByRole('region', { name: 'In progress' })
  const doneCol = page.getByRole('region', { name: 'Done' })
  const card = todoCol.getByRole('button', { name: /Resolve duplicate Iris Shaders/ })
  await expect(card).toBeVisible()

  // Drag card from To do into In progress using pointer events.
  const from = await card.boundingBox()
  const to = await doingCol.boundingBox()
  expect(from && to).toBeTruthy()
  await page.mouse.move(from!.x + from!.width / 2, from!.y + from!.height / 2)
  await page.mouse.down()
  await page.mouse.move(to!.x + to!.width / 2, to!.y + 80, { steps: 8 })
  await page.mouse.up()

  const movedCard = doingCol.getByRole('button', { name: /Resolve duplicate Iris Shaders/ })
  await expect(movedCard).toBeVisible()
  await expect(todoCol.getByRole('button', { name: /Resolve duplicate Iris Shaders/ })).toHaveCount(0)

  // Right-click opens context menu with Archive action.
  await movedCard.click({ button: 'right' })
  const ctxMenu = page.getByRole('menu')
  await expect(ctxMenu).toBeVisible()
  await ctxMenu.getByRole('menuitem', { name: 'Archive' }).click()
  await expect(movedCard).toHaveCount(0)

  // Open inspector on a card and confirm Done stays visible beside the docked inspector.
  await doingCol.getByRole('button', { name: /Fix dedicated server crash/ }).click()
  const inspector = page.getByRole('complementary', { name: 'Task details' })
  await expect(inspector).toBeVisible()

  const board = page.getByRole('region', { name: 'Task board' })
  await board.evaluate((el) => (el.scrollLeft = el.scrollWidth))
  const doneBox = await doneCol.boundingBox()
  const inspBox = await inspector.boundingBox()
  expect(doneBox && inspBox).toBeTruthy()
  expect(doneBox!.x + doneBox!.width).toBeLessThanOrEqual(inspBox!.x + 2)
})

test('Publish shows a priority-sorted heads-up for open version-targeted tasks with quick defer and mark done', async ({ page }) => {
  await openApp(page, 'publish', 'dirty')

  const taskList = page.getByRole('list', { name: /^Open tasks for / })
  await expect(taskList).toBeVisible()
  await expect(page.getByRole('heading', { level: 4, name: /6 tasks are still open for .*2 critical, 2 high/ })).toBeVisible()

  // Expand hidden tasks, then mark the first task done right from Publish.
  await page.getByRole('button', { name: 'Show 2 more' }).click()
  await expect(taskList.getByRole('listitem')).toHaveCount(6)
  await taskList.getByRole('listitem').first().getByRole('button', { name: /^Mark done/ }).click()
  await expect(taskList.getByRole('listitem')).toHaveCount(5)

  // Selecting the current version as the defer target disables deferring.
  const deferInput = page.getByRole('combobox', { name: 'Defer target' })
  await deferInput.fill('0.1.0')
  await expect(page.getByRole('button', { name: /^Defer all 5/ })).toBeDisabled()
  await page.getByRole('button', { name: '0.1.1', exact: true }).click()

  // Defer all remaining tasks for this version to the suggested next target version.
  await page.getByRole('button', { name: 'Defer all 5 to 0.1.1' }).click()
  await expect(taskList).toBeHidden()
})

test('Compact pane opens full-pane editor and supports Escape back to Tasks', async ({ page }) => {
  await page.setViewportSize({ width: 760, height: 700 })
  await openApp(page, 'tasks', 'dirty')

  // In compact mode, expanding a task reveals Edit and opens the full-pane inspector.
  const firstRow = page.getByRole('button', { name: /^Fix dedicated server crash/ })
  await firstRow.click()
  await page.getByRole('button', { name: 'Edit' }).click()
  await expect(page.getByRole('button', { name: /Back to Tasks/ })).toBeVisible()
  await expect(page.getByRole('textbox', { name: 'Task title' })).toHaveValue(/Fix dedicated server crash/)

  // Escape leaves the compact editor back to the task list.
  await page.keyboard.press('Escape')
  await expect(page.getByRole('region', { name: 'Task list' })).toBeVisible()
})

test('For-version filter and Publish include unfinished tasks from earlier versions but exclude earlier done tasks', async ({ page }) => {
  await openApp(page, 'tasks', 'dirty')

  // Create an open task targeting an earlier version (0.0.9) and a Done task targeting 0.0.8.
  await page.getByRole('button', { name: /^New task/ }).click()
  await page.getByRole('textbox', { name: 'New task title' }).fill('Carry over old shader fix')
  await page.getByRole('combobox', { name: 'Target version' }).fill('0.0.9')
  await page.getByRole('button', { name: 'Add', exact: true }).click()

  await page.getByRole('button', { name: /^New task/ }).click()
  const quickForm = page.locator('form.quick-add')
  await quickForm.getByRole('textbox', { name: 'New task title' }).fill('Already finished old fix')
  await quickForm.getByRole('combobox', { name: 'Column' }).selectOption('done')
  await quickForm.getByRole('combobox', { name: 'Target version' }).fill('0.0.8')
  await quickForm.getByRole('button', { name: 'Add', exact: true }).click()

  // Filter to "For 0.1.0": open 0.0.9 task appears, done 0.0.8 task does not.
  await page.getByRole('button', { name: 'For 0.1.0' }).click()
  await expect(page.getByRole('button', { name: /Carry over old shader fix/ })).toBeVisible()
  await expect(page.getByRole('button', { name: /Already finished old fix/ })).toHaveCount(0)

  // Publish heads-up includes the carried-over 0.0.9 open task and shows "1 from earlier".
  await page.getByRole('button', { name: /^Publish/ }).click()
  const taskNotice = page.locator('.version-tasks')
  await expect(taskNotice.getByRole('heading', { level: 4, name: /7 tasks are still open for 0\.1\.0.*1 from earlier/ })).toBeVisible()
  await taskNotice.getByRole('button', { name: 'Show 3 more' }).click()
  const carriedRow = taskNotice.getByRole('listitem').filter({ hasText: 'Carry over old shader fix' })
  await expect(carriedRow).toBeVisible()
  await expect(carriedRow.getByText('0.0.9', { exact: true })).toBeVisible()
  await expect(taskNotice.getByRole('listitem').filter({ hasText: 'Already finished old fix' })).toHaveCount(0)
})

test('Rail shortcuts map Ctrl+6 to Tasks and Ctrl+0 to Pack settings', async ({ page }) => {
  await openApp(page, 'mods', 'dirty')
  await page.keyboard.press('Control+6')
  await expect(page.getByRole('heading', { level: 2, name: 'Tasks' })).toBeVisible()
  await page.keyboard.press('Control+0')
  await expect(page.getByRole('heading', { level: 2, name: 'Pack settings' })).toBeVisible()
})

test('an open card leaves every column visible at the default window size', async ({ page }) => {
  await openApp(page, 'tasks', 'dirty')
  await page.getByRole('button', { name: /^Fix dedicated server crash/ }).click()
  const panel = page.getByRole('complementary', { name: 'Task details' })
  const panelBox = (await panel.boundingBox())!
  for (const name of ['To do', 'In progress', 'Done']) {
    const column = (await page.getByRole('region', { name, exact: true }).boundingBox())!
    expect(column.x + column.width).toBeLessThanOrEqual(panelBox.x)
    expect(column.width).toBeGreaterThanOrEqual(170)
  }
  await panel.getByRole('button', { name: 'Next task' }).click()
  await expect(panel.getByRole('textbox', { name: 'Task title' })).toHaveValue(/Rebalance End dragon/)
})

test('cards open in a dialog when the columns have no room beside them', async ({ page }) => {
  await page.setViewportSize({ width: 960, height: 640 })
  await openApp(page, 'tasks', 'dirty')
  const card = page.locator('[data-board-card]').filter({ hasText: 'Fix dedicated server crash' })
  await card.click()
  const dialog = page.getByRole('dialog', { name: 'Task details' })
  await expect(dialog).toBeVisible()
  await expect(dialog.getByRole('button', { name: 'Open tasks beside the board' })).toHaveCount(0)

  // Escape closes the link picker before the card.
  await dialog.getByRole('button', { name: '+ Link' }).click()
  await dialog.getByRole('button', { name: 'Cancel' }).focus()
  await page.keyboard.press('Escape')
  await expect(dialog.getByRole('button', { name: '+ Link' })).toBeVisible()

  await dialog.getByLabel('Notes').fill('Only happens in caves')
  await page.keyboard.press('Escape')
  await expect(dialog).toHaveCount(0)
  await expect(card).toBeFocused()
  await card.click()
  await expect(dialog.getByLabel('Notes')).toHaveValue('Only happens in caves')
  await page.mouse.click(5, 5)
  await expect(dialog).toHaveCount(0)
})

test('the task dialog choice is remembered until you put cards back beside the board', async ({ page }) => {
  await openApp(page, 'tasks', 'dirty')
  const card = page.locator('[data-board-card]').filter({ hasText: 'Fix dedicated server crash' })
  const panel = page.getByRole('complementary', { name: 'Task details' })
  const dialog = page.getByRole('dialog', { name: 'Task details' })
  await card.click()
  await panel.getByRole('textbox', { name: 'Task title' }).fill('Fix the cave crash')
  await panel.getByRole('button', { name: 'Open tasks in a dialog' }).click()
  await expect(dialog.getByRole('textbox', { name: 'Task title' })).toHaveValue('Fix the cave crash')
  await page.reload()
  await card.click()
  await expect(dialog).toBeVisible()
  await dialog.getByRole('button', { name: 'Open tasks beside the board' }).click()
  await expect(panel).toBeVisible()
  await expect(card).toBeFocused()
})

test('the title and notes of an open card are never cut off', async ({ page }) => {
  await openApp(page, 'tasks', 'dirty')
  await page.locator('[data-board-card]').first().click()
  const panel = page.getByRole('complementary', { name: 'Task details' })
  const title = panel.getByRole('textbox', { name: 'Task title' })
  const notes = panel.getByLabel('Notes')
  for (const words of [5, 12, 40, 90]) {
    await title.fill('Rebalance loot '.repeat(words / 4))
    await notes.fill('The server stops about a minute after startup. '.repeat(words))
    for (const field of [title, notes]) expect(await field.evaluate((el) => el.scrollHeight - el.clientHeight)).toBeLessThanOrEqual(0)
  }
  expect(await panel.locator('.insp-body').evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0)
})

test('an expanded task never opens a dialog from a hidden pane or a resize', async ({ page }) => {
  await page.setViewportSize({ width: 860, height: 700 })
  await openApp(page, 'tasks', 'dirty', 'files')
  await page.keyboard.press('F6')
  await page.getByRole('button', { name: /^Fix dedicated server crash/ }).click()
  await page.keyboard.press('F6')
  await expect(page.getByRole('heading', { level: 2, name: 'Files', exact: true })).toBeVisible()
  await expect(page.locator('dialog[open]')).toHaveCount(0)

  await page.setViewportSize({ width: 820, height: 700 })
  await openApp(page, 'tasks', 'dirty')
  await page.getByRole('button', { name: /^Fix dedicated server crash/ }).click()
  await page.setViewportSize({ width: 960, height: 700 })
  await expect(page.getByRole('region', { name: 'Task board' })).toBeVisible()
  await expect(page.locator('dialog[open]')).toHaveCount(0)
})

test('an open card keeps your edits and takes a collaborator\'s changes to the rest', async ({ page }) => {
  await openApp(page, 'tasks', 'dirty')
  const card = page.locator('[data-board-card]').filter({ hasText: 'Fix dedicated server crash' })
  const id = (await card.getAttribute('data-board-card'))!
  const remote = (change: object | null) =>
    page.evaluate(([id, change]) => (window as unknown as { __mockRemoteTask: (id: unknown, change: unknown) => void }).__mockRemoteTask(id, change), [id, change] as const)
  await card.click()
  const panel = page.getByRole('complementary', { name: 'Task details' })
  const title = panel.getByRole('textbox', { name: 'Task title' })
  const notes = panel.getByLabel('Notes')
  await notes.fill('My notes')
  await remote({ title: 'Their title', notes: 'Their notes' })
  await expect(title).toHaveValue('Their title')
  await expect(notes).toHaveValue('My notes')
  await panel.getByRole('button', { name: 'Close task details' }).click()
  await page.locator(`[data-board-card="${id}"]`).click()
  await expect(title).toHaveValue('Their title')
  await expect(notes).toHaveValue('My notes')

  await remote(null)
  await expect(panel).toHaveCount(0)
  await expect(page.getByText('A collaborator deleted "Their title"')).toBeVisible()
})

test('focus stays put when you step to the last card, resize while typing, or click outside', async ({ page }) => {
  await openApp(page, 'tasks', 'dirty')
  await page.locator('[data-board-card]').nth(-2).click()
  const next = page.getByRole('button', { name: 'Next task' })
  await next.click()
  await expect(next).toHaveAttribute('aria-disabled', 'true')
  await expect(next).toBeFocused()

  await page.getByLabel('Notes').fill('Half a thought')
  await page.setViewportSize({ width: 960, height: 700 })
  const dialog = page.getByRole('dialog', { name: 'Task details' })
  await expect(dialog.getByLabel('Notes')).toBeFocused()
  await expect(dialog.getByLabel('Notes')).toHaveValue('Half a thought')
  await page.mouse.click(5, 5)
  await expect(dialog).toHaveCount(0)
  await expect(page.locator('[data-board-card]').last()).toBeFocused()
})

test('a failed save says so and keeps what you typed', async ({ page }) => {
  await openApp(page, 'tasks', 'dirty')
  const card = page.locator('[data-board-card]').first()
  await card.click()
  await page.evaluate(() => {
    const internals = (window as unknown as { __TAURI_INTERNALS__: { invoke: (command: string, ...rest: unknown[]) => Promise<unknown> } }).__TAURI_INTERNALS__
    const invoke = internals.invoke
    internals.invoke = (command, ...rest) => (command === 'task_update' ? Promise.reject('disk full') : invoke(command, ...rest))
  })
  const notes = page.getByRole('complementary', { name: 'Task details' }).getByLabel('Notes')
  await notes.fill('Keep me')
  await notes.blur()
  await expect(page.getByText('disk full')).toBeVisible()
  await expect(notes).toHaveValue('Keep me')
})
