import { expect, test, type Page } from '@playwright/test'
import { openApp } from './app.ts'

async function pressMouseNav(page: Page, button: 3 | 4) {
  await page.evaluate(`(() => {
    const target = document.activeElement instanceof Element ? document.activeElement : document.body
    for (const type of ['mousedown', 'mouseup', 'auxclick']) {
      target.dispatchEvent(new MouseEvent(type, { button: ${button}, bubbles: true, cancelable: true }))
    }
  })()`)
}

test('rail branch section expands to switch local/remote branches and create a new branch', async ({ page }) => {
  await openApp(page, 'git', 'dirty')

  const trigger = page.getByRole('button', { name: 'Branch', exact: true })
  await expect(trigger).toHaveAttribute('aria-expanded', 'false')
  await trigger.click()
  await expect(trigger).toHaveAttribute('aria-expanded', 'true')

  const panel = page.locator('#branch-picker')
  const local = panel.getByRole('list', { name: 'Local branches' })
  const remote = panel.getByRole('list', { name: 'Remote branches' })

  await expect(local.getByRole('button', { name: 'master', exact: true })).toHaveAttribute('aria-current', 'true')
  await expect(local.getByRole('button', { name: '1.21.1-balance', exact: true })).toBeVisible()
  await expect(remote.getByRole('button', { name: 'Check out remote branch origin/beta-rc2' })).toBeVisible()

  // Switch to another local branch with uncommitted changes -> choose Bring changes.
  const balanceBtn = local.getByRole('button', { name: '1.21.1-balance', exact: true })
  await balanceBtn.click()
  const switchPrompt = panel.getByRole('group', { name: 'Uncommitted changes on master' })
  await expect(switchPrompt).toHaveAttribute('aria-describedby', 'branch-switch-prompt-note')
  await expect(switchPrompt).toContainText('Switch to 1.21.1-balance')
  await expect(balanceBtn).toHaveClass(/pending/)
  await expect(switchPrompt.getByRole('button', { name: 'Stash & switch' })).toBeFocused()
  // Clicking the active branch cancels only the pending switch prompt and keeps the picker open.
  await local.getByRole('button', { name: 'master', exact: true }).click()
  await expect(switchPrompt).toHaveCount(0)
  await expect(trigger).toHaveAttribute('aria-expanded', 'true')
  await expect(local.getByRole('button', { name: 'master', exact: true })).toBeFocused()

  // Escape unwinds only the switch prompt and restores focus to the target branch row.
  await balanceBtn.click()
  await page.keyboard.press('Escape')
  await expect(switchPrompt).toHaveCount(0)
  await expect(balanceBtn).toBeFocused()

  await balanceBtn.click()
  await switchPrompt.getByRole('button', { name: 'Bring changes' }).click()
  await expect(trigger).toHaveAttribute('aria-expanded', 'false')
  await expect(trigger).toBeFocused()
  await expect(page.locator('.branch-row .summary')).toContainText('1.21.1-balance')
  await expect(page.locator('.git header')).toContainText('On 1.21.1-balance.')

  // Switch to a remote branch, which creates a local tracking branch and removes it from Remote.
  await trigger.click()
  await remote.getByRole('button', { name: 'Check out remote branch origin/beta-rc2' }).click()
  await expect(panel.locator('#branch-switch-prompt-note')).toContainText('Check out origin/beta-rc2')
  await panel.getByRole('button', { name: 'Bring changes' }).click()
  await expect(page.locator('.branch-row .summary')).toContainText('beta-rc2')
  await expect(page.locator('.git header')).toContainText('On beta-rc2.')

  // Create a new branch with inline validation and deferred prefix validation.
  await trigger.click()
  await expect(panel.getByRole('list', { name: 'Remote branches' })).toHaveCount(0)
  await panel.getByRole('button', { name: 'New branch' }).click()

  const input = panel.getByRole('textbox', { name: 'New branch name' })
  await expect(input).toBeFocused()
  const create = panel.getByRole('button', { name: 'Create', exact: true })
  await expect(create).toBeDisabled()

  // Trailing slash mid-typing disables Create without flashing a red error yet.
  await input.fill('feature/')
  await expect(panel.locator('#branch-create-problem')).toHaveCount(0)
  await expect(create).toBeDisabled()

  await input.fill('bad name')
  await expect(panel.getByText("Branch names can't contain spaces.")).toBeVisible()
  await expect(create).toBeDisabled()

  await input.fill('MASTER')
  await expect(panel.getByText('A branch named "master" already exists.')).toBeVisible()
  await expect(create).toBeDisabled()

  const longBranch = 'feature/1.21.1-neoforge-create-recipes-rebalance-attempt-2'
  await input.fill(longBranch)
  await expect(create).toBeEnabled()
  await create.click()

  await expect(trigger).toHaveAttribute('aria-expanded', 'false')
  await expect(trigger).toBeFocused()
  await expect(page.locator('.branch-row .summary')).toContainText(longBranch)
  await expect(page.locator('.git header')).toContainText(`On ${longBranch}.`)
  // Unpublished branch promotes Publish branch in the Git header.
  await expect(page.getByRole('button', { name: 'Publish branch' })).toBeVisible()

  // Long branch names must truncate inside the rail rather than widening it.
  const railOverflow = await page.locator('aside.rail').evaluate((el) => el.scrollWidth - el.clientWidth)
  expect(railOverflow).toBeLessThanOrEqual(0)
})

test('Git header branch link opens rail picker, rename and delete work via branch actions menu', async ({ page }) => {
  await openApp(page, 'git', 'ready')

  // Clicking the branch name in the Git header opens the rail branch picker.
  await page.locator('.git header').getByRole('button', { name: 'master', exact: true }).click()
  const panel = page.locator('#branch-picker')
  await expect(panel).toBeVisible()

  // Rename 1.21.1-balance via Shift+F10 keyboard shortcut and verify focus returns to the renamed branch.
  await panel.getByRole('button', { name: '1.21.1-balance', exact: true }).focus()
  await page.keyboard.press('Shift+F10')
  await page.getByRole('menuitem', { name: 'Rename…' }).click()
  const renameInput = panel.getByRole('textbox', { name: 'Rename branch 1.21.1-balance' })
  await expect(renameInput).toBeFocused()
  await renameInput.fill('balance-v2')
  await panel.getByRole('button', { name: 'Rename', exact: true }).click()
  await expect(panel.getByRole('button', { name: 'balance-v2', exact: true })).toBeFocused()

  // Deleting an unmerged branch (quest-rework) prompts to confirm and then force-delete.
  const dialogs: string[] = []
  page.on('dialog', (dialog) => {
    dialogs.push(dialog.message())
    dialog.accept()
  })
  await panel.getByRole('button', { name: 'quest-rework', exact: true }).click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Delete', exact: true }).click()
  await expect(panel.getByRole('button', { name: 'quest-rework', exact: true })).toHaveCount(0)
  expect(dialogs.length).toBe(2)
  expect(dialogs[1]).toContain("commits that aren't merged")
})

test('dirty branch switch offers Stash & switch and Git view can pop, stash, and drop', async ({ page }) => {
  await openApp(page, 'git', 'dirty')

  const trigger = page.getByRole('button', { name: 'Branch', exact: true })
  const panel = page.locator('#branch-picker')
  await trigger.click()

  // Switching to quest-rework with uncommitted changes prompts to Stash & switch or Bring changes;
  // choosing Bring changes hits a conflict and still offers Stash & switch recovery.
  await panel.getByRole('button', { name: 'quest-rework', exact: true }).click()
  await panel.getByRole('button', { name: 'Bring changes' }).click()
  await expect(panel.getByRole('alert')).toContainText('uncommitted changes that would be overwritten')
  await panel.getByRole('button', { name: 'Stash & switch' }).click()

  await expect(page.locator('.branch-row .summary')).toContainText('quest-rework')
  await expect(page.locator('.branch-row .post-note')).toContainText('Stashed your changes and switched to quest-rework.')
  await expect(page.getByRole('heading', { name: /^Stashes 1/ })).toBeVisible()

  // Pop restores the stashed changes back into Git.
  await page.locator('.stashes').getByRole('button', { name: /^Pop stash@\{0\}/ }).click()
  await expect(page.getByRole('heading', { name: /^Stashes/ })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Stash changes…' })).toBeVisible()

  // Manual Stash changes form cancels on Escape and stashes on submit.
  await page.getByRole('button', { name: 'Stash changes…' }).click()
  const stashInput = page.getByRole('textbox', { name: 'Stash description' })
  await expect(stashInput).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(stashInput).toHaveCount(0)

  await page.getByRole('button', { name: 'Stash changes…' }).click()
  await stashInput.fill('Before testing shaders')
  await page.locator('.stash-form').getByRole('button', { name: 'Stash', exact: true }).click()
  await expect(page.locator('.stashes')).toContainText('Before testing shaders')

  page.once('dialog', (dialog) => dialog.accept())
  await page.locator('.stashes').getByRole('button', { name: /^Drop stash@\{0\}/ }).click()
  await expect(page.getByRole('heading', { name: /^Stashes/ })).toHaveCount(0)
})

test('merging branches handles mod conflicts and text file conflict resolution', async ({ page }) => {
  await openApp(page, 'git', 'ready')

  const trigger = page.getByRole('button', { name: 'Branch', exact: true })
  const panel = page.locator('#branch-picker')

  // Merge 1.21.1-balance -> mod conflict chooser -> Merge, keeping yours.
  await trigger.click()
  await panel.getByRole('button', { name: '1.21.1-balance', exact: true }).click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Merge into master…' }).click()
  await expect(page.locator('.conflicts')).toContainText('Both master and 1.21.1-balance changed this mod.')
  await expect(page.locator('.conflict-list')).toContainText('Sodium')
  await page.getByRole('button', { name: 'Merge, keeping yours' }).click()
  await expect(page.getByText('Merged 1.21.1-balance and restored mods.')).toBeVisible()

  // Merge quest-rework -> text conflict resolution -> Keep theirs -> Complete merge.
  await trigger.click()
  await panel.getByRole('button', { name: 'quest-rework', exact: true }).click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Merge into master…' }).click()
  const conflicts = page.getByRole('list', { name: 'Conflicted files' })
  await expect(conflicts).toContainText('config/fml.toml')
  await conflicts.getByRole('button', { name: 'Keep theirs for config/fml.toml' }).click()
  await expect(page.getByText('All merge conflicts are resolved.')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Complete merge' })).toBeEnabled()
  await page.getByRole('button', { name: 'Complete merge' }).click()
  await expect(page.getByRole('button', { name: 'Abort merge' })).toHaveCount(0)
})

test('rail branch picker supports arrow keys and unwinds cleanly with Escape and MB4', async ({ page }) => {
  await openApp(page, 'mods', 'ready')

  // Visit Git then Mods so history has a previous view behind Mods.
  await page.getByRole('button', { name: /^Git/ }).click()
  await expect(page.getByRole('heading', { level: 2, name: 'Git', exact: true })).toBeVisible()
  await page.getByRole('button', { name: /^Mods/ }).click()
  await expect(page.getByRole('heading', { level: 2, name: 'Mods', exact: true })).toBeVisible()

  const trigger = page.getByRole('button', { name: 'Branch', exact: true })
  const panel = page.locator('#branch-picker')

  // ArrowDown on trigger opens the picker and focuses the first branch option.
  await trigger.focus()
  await page.keyboard.press('ArrowDown')
  await expect(trigger).toHaveAttribute('aria-expanded', 'true')
  await expect(panel.getByRole('button', { name: 'master', exact: true })).toBeFocused()
  await page.keyboard.press('ArrowDown')
  await expect(panel.getByRole('button', { name: '1.21.1-balance', exact: true })).toBeFocused()

  await panel.getByRole('button', { name: 'New branch' }).click()
  await expect(panel.getByRole('textbox', { name: 'New branch name' })).toBeFocused()

  // 1st Escape closes the create form and keeps the branch picker open.
  await page.keyboard.press('Escape')
  await expect(panel.getByRole('textbox', { name: 'New branch name' })).toHaveCount(0)
  await expect(panel.getByRole('button', { name: 'New branch' })).toBeFocused()
  await expect(trigger).toHaveAttribute('aria-expanded', 'true')

  // 2nd Escape collapses the branch picker and returns focus to the Branch toggle.
  await page.keyboard.press('Escape')
  await expect(trigger).toHaveAttribute('aria-expanded', 'false')
  await expect(trigger).toBeFocused()
  await expect(page.getByRole('heading', { level: 2, name: 'Mods', exact: true })).toBeVisible()

  // Same layered unwinding with MB4 before navigating back to Git.
  await trigger.click()
  await panel.getByRole('button', { name: 'New branch' }).click()
  await pressMouseNav(page, 3)
  await expect(panel.getByRole('textbox', { name: 'New branch name' })).toHaveCount(0)
  await expect(trigger).toHaveAttribute('aria-expanded', 'true')

  await pressMouseNav(page, 3)
  await expect(trigger).toHaveAttribute('aria-expanded', 'false')
  await expect(page.getByRole('heading', { level: 2, name: 'Mods', exact: true })).toBeVisible()

  await pressMouseNav(page, 3)
  await expect(page.getByRole('heading', { level: 2, name: 'Git', exact: true })).toBeVisible()
})

test('clicking a recent commit shows its capped multi-file diff and Escape closes it', async ({ page }) => {
  await openApp(page, 'git', 'ready')

  const firstCommit = page.locator('.history button.history-row').first()
  await firstCommit.click()
  await expect(firstCommit).toHaveAttribute('aria-current', 'true')

  const diffPane = page.getByRole('region', { name: 'Diff', exact: true })
  await expect(diffPane).toContainText('config/shouldersurfing-client.toml')
  await expect(diffPane).toContainText('mods.lock.json')
  await expect(diffPane).toContainText('offset_x = 0.65')

  // Focus Close and press Escape: focus restores cleanly to the triggering commit button.
  await diffPane.getByRole('button', { name: 'Close commit diff' }).focus()
  await page.keyboard.press('Escape')
  await expect(firstCommit).not.toHaveAttribute('aria-current', 'true')
  await expect(firstCommit).toBeFocused()
  await expect(diffPane).toContainText('Select a commit to see what changed.')
})

test('rail branch picker explains when a pack has no commits yet', async ({ page }) => {
  await openApp(page, 'mods', 'empty')

  await page.getByRole('button', { name: 'Branch', exact: true }).click()
  const panel = page.locator('#branch-picker')
  await expect(panel).toContainText('Make a first commit in Git before switching or creating branches.')
  await panel.getByRole('button', { name: 'Open Git' }).click()
  await expect(page.getByRole('heading', { level: 2, name: 'Git', exact: true })).toBeVisible()
})

test('diverged pull prompts to stash uncommitted changes and resolves merge conflicts inline', async ({ page }) => {
  await openApp(page, 'git', 'dirty')

  const pullBtn = page.getByRole('button', { name: 'Pull', exact: true })
  await pullBtn.click()

  const stashAndPull = page.getByRole('button', { name: 'Stash & pull', exact: true })
  await expect(stashAndPull).toBeFocused()
  await expect(stashAndPull).toHaveAttribute('aria-describedby', 'pull-stash-note')

  // Escape dismisses the stash prompt and restores focus to Pull.
  await page.keyboard.press('Escape')
  await expect(stashAndPull).toHaveCount(0)
  await expect(pullBtn).toBeFocused()

  // Confirm Stash & pull -> advances to mod conflict chooser with focus on the first action.
  await pullBtn.click()
  await stashAndPull.click()
  const keepYours = page.getByRole('button', { name: 'Stash & pull, keeping yours', exact: true })
  const keepTheirs = page.getByRole('button', { name: 'Stash & pull, keeping theirs', exact: true })
  await expect(keepYours).toBeFocused()
  await keepTheirs.click()

  // Stashed changes are saved, Pull is disabled while merging, and text conflicts appear inline.
  await expect(page.getByRole('heading', { name: /^Stashes 1/ })).toBeVisible()
  await expect(pullBtn).toBeDisabled()
  const conflicts = page.getByRole('list', { name: 'Conflicted files' })
  await expect(conflicts).toContainText('config/fml.toml')
  await conflicts.getByRole('button', { name: 'Keep theirs for config/fml.toml' }).click()
  await expect(page.getByText('All merge conflicts are resolved.')).toBeVisible()
  await page.getByRole('button', { name: 'Complete merge' }).click()
  await expect(page.getByRole('button', { name: 'Abort merge' })).toHaveCount(0)
  await expect(pullBtn).toBeEnabled()
})
