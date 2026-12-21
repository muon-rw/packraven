import { expect, test } from '@playwright/test'
import { openApp } from './app.ts'

test('Tasks renders 3 default columns, custom columns, priority, freeform tags, archive, and persists view mode across reload', async ({ page }) => {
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
