/* global document, window */
const assert = require('node:assert/strict');
const { randomUUID } = require('node:crypto');
const { readFileSync } = require('node:fs');
const path = require('node:path');
const { DatabaseSync } = require('node:sqlite');
const { setTimeout: delay } = require('node:timers/promises');
const { chromium } = require('playwright-core');

const sections = ['General', 'Audio', 'Speech to text', 'AI refinement', 'Flow Bar', 'Coding', 'Privacy', 'History', 'About'];
const button = (root, name) => root.getByRole('button', { name, exact: true });
const invoke = (page, command, args = {}) =>
  page.evaluate(([name, input]) => window.__TAURI__.core.invoke(name, input), [command, args]);

async function attach() {
  const endpoint = 'http://127.0.0.1:37261';
  let lastStatus = 'No debugging endpoint';
  for (let attempt = 0; attempt < 120; attempt++) {
    const response = await fetch(endpoint + '/json/version').catch(() => null);
    if (response?.ok) {
      const browser = await chromium.connectOverCDP(endpoint);
      const context = browser.contexts()[0];
      const main = /^https?:\/\/tauri\.localhost\/?$/;
      const flow = /^https?:\/\/tauri\.localhost\/#\/flowbar$/;
      for (let poll = 0; poll < 120; poll++) {
        const pages = context.pages();
        const page = pages.find((view) => main.test(view.url()));
        const bar = pages.find((view) => flow.test(view.url()));
        if (page && bar) return { browser, page, bar };
        lastStatus = 'Window URLs: ' + JSON.stringify(pages.map((view) => view.url()));
        await delay(300);
      }
      await browser.close();
      break;
    }
    await delay(300);
  }
  throw new Error('Could not attach to the installed windows. ' + lastStatus);
}

// Populate the two History status badges without using a physical microphone or a paid provider.
function seedStatusRows() {
  const db = new DatabaseSync(path.join(process.env.LOCALAPPDATA, 'com.r0ju.dictationhud', 'history', 'dictation.db'));
  try {
    assert.equal(db.prepare('SELECT COUNT(*) AS n FROM sessions').get().n, 0, 'A fresh runner profile is required');
    const insert = db.prepare(`INSERT INTO sessions
      (id, created_at, trigger, status, provider, model, language, final_text, delivery_status, recovered_from)
      VALUES (?, ?, 'app', 'completed', 'custom', 'fixture', 'en', 'Installer test', ?, ?)`);
    insert.run(randomUUID(), Date.now(), 'draft', null);
    insert.run(randomUUID(), Date.now(), 'copied', 'interrupted');
  } finally {
    db.close();
  }
}

async function accessibility(page, label) {
  // Navigation has exit and enter animations. Check after the selected view is in place.
  await delay(500);
  const violations = await page.evaluate(async () => {
    const result = await window.axe.run(document, {
      runOnly: { type: 'tag', values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa'] },
      resultTypes: ['violations'],
    });
    return result.violations.map((v) => ({ rule: v.id, targets: v.nodes.map((node) => node.target) }));
  });
  assert.deepEqual(violations, [], label);
}

async function verify() {
  assert.equal(process.env.GITHUB_ACTIONS, 'true', 'Run only on a disposable GitHub Actions runner');
  const { browser, page, bar } = await attach();
  try {
    page.setDefaultTimeout(10000);
    await page.getByText('No dictations yet', { exact: true }).waitFor();
    assert.equal(await page.evaluate(() => window.__TAURI__.app.getVersion()), process.env.RELEASE_TAG.slice(1));
    assert.equal(await page.getByText(/state not managed/i).count(), 0);
    assert.deepEqual(await invoke(page, 'drafts_list'), []);
    assert.equal((await invoke(bar, 'session_snapshot')).phase, 'idle');
    await page.evaluate(readFileSync(require.resolve('axe-core/axe.min.js'), 'utf8'));

    seedStatusRows();
    await button(page, 'Insights').click();
    await page.getByRole('heading', { name: 'Insights', exact: true }).waitFor();
    await button(page, 'History').click();
    await page.getByText('Recovered', { exact: true }).waitFor();
    await page.getByText('Draft recording', { exact: true }).waitFor();

    for (const theme of ['light', 'dark']) {
      await invoke(page, 'update_settings', { patch: { theme } });
      for (const name of ['Insights', 'Dictionary', 'Snippets', 'History']) {
        await button(page, name).click();
        await page.getByRole('heading', { name: name === 'History' ? 'Pause and continue' : name, exact: true }).waitFor();
        await accessibility(page, theme + ' ' + name);
      }
      await button(page, 'New draft').click();
      await page.getByRole('textbox', { name: 'Draft text' }).fill('Installed draft');
      await button(page, 'Save edits').click();
      await button(page, 'Delete draft').click();
      const confirm = page.getByRole('alertdialog');
      await confirm.waitFor();
      await accessibility(page, theme + ' delete confirmation');
      await button(confirm, 'Cancel').click();
      await confirm.waitFor({ state: 'hidden' });
      assert.equal((await invoke(page, 'drafts_list'))[0].text, 'Installed draft');
      await button(page, 'Delete draft').click();
      await button(confirm, 'Delete draft').click();
      await confirm.waitFor({ state: 'hidden' });
      assert.deepEqual(await invoke(page, 'drafts_list'), []);

      await button(page, 'Settings').click();
      const dialog = page.getByRole('dialog');
      for (const name of sections) {
        await button(dialog, name).click();
        await dialog.getByRole('heading', { name, exact: true }).last().waitFor();
        await accessibility(page, theme + ' settings ' + name);
      }
      await button(dialog, 'Close settings').click();
      await dialog.waitFor({ state: 'hidden' });
    }
    await page.getByRole('region', { name: 'Draft and quick paste' }).screenshot({
      path: path.join(process.env.RUNNER_TEMP, 'installed-drafts.png'),
    });
    console.log('Installed version, initial native state, draft lifecycle and 28 accessibility scans passed.');
  } finally {
    await browser.close();
  }
}

verify().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
