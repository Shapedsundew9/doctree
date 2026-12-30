//! Smoke-check and visual verification script for doctree's offline HTML docs.
//!
//! Usage:
//!   node scripts/check-html-docs.mjs [--out <dir>] [--skip-screenshots]
//!
//! Requires the `playwright` npm package and Chromium browser installed (either
//! resolvable via normal Node module resolution or via `NODE_PATH`).

import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');

const repoRoot = path.resolve(import.meta.dirname, '..');
const args = process.argv.slice(2);
const skipScreenshots = args.includes('--skip-screenshots');
const outIdx = args.indexOf('--out');
const outDir = outIdx !== -1 && args[outIdx + 1]
  ? path.resolve(args[outIdx + 1])
  : path.join(repoRoot, 'scratchpad', 'html-screenshots');

if (!skipScreenshots) {
  fs.mkdirSync(outDir, { recursive: true });
}

const assert = (cond, msg) => {
  if (!cond) {
    throw new Error(`ASSERTION FAILED: ${msg}`);
  }
};

const pagesToCheck = [
  {
    name: 'user-guide',
    file: path.join(repoRoot, 'docs', 'user-guide.html'),
    deepChecks: true,
  },
  {
    name: 'vision-rendered',
    file: path.join(repoRoot, 'examples', 'vision', 'generated', 'vision.html'),
    deepChecks: false,
  },
  {
    name: 'arch-spec',
    file: path.join(
      repoRoot,
      'docs',
      'git_backed_requirements_structured_document_architecture_specification.html',
    ),
    deepChecks: false,
  },
];

async function attachGuards(page, label) {
  const errors = [];
  const blockedRequests = [];

  page.on('console', (msg) => {
    if (msg.type() === 'error') {
      errors.push(`[${label}] console.error: ${msg.text()}`);
    }
  });
  page.on('pageerror', (err) => {
    errors.push(`[${label}] pageerror: ${err.message}`);
  });
  page.on('requestfailed', (req) => {
    errors.push(`[${label}] requestfailed: ${req.url()} (${req.failure()?.errorText || 'unknown'})`);
  });

  // Guarantee zero external network fetches (100% offline contract).
  await page.route('**/*', (route) => {
    const url = route.request().url();
    if (url.startsWith('file://') || url.startsWith('data:') || url.startsWith('blob:')) {
      return route.continue();
    }
    blockedRequests.push(`[${label}] blocked external request: ${url}`);
    return route.abort();
  });

  return { errors, blockedRequests };
}

async function checkCommonLayout(page, label) {
  const stats = await page.evaluate(() => {
    const bodyText = document.body?.innerText || '';
    const leaked = ['</code>', '</pre>', '</div>', 'data-cmd-template='].filter((s) =>
      bodyText.includes(s),
    );
    const overflowX = document.documentElement.scrollWidth - document.documentElement.clientWidth;
    return {
      title: document.title,
      textLen: bodyText.trim().length,
      leaked,
      scrollWidth: document.documentElement.scrollWidth,
      clientWidth: document.documentElement.clientWidth,
      overflowX,
    };
  });

  assert(stats.title.length > 0, `${label}: empty <title>`);
  assert(stats.textLen > 200, `${label}: suspiciously short body text (${stats.textLen})`);
  assert(stats.leaked.length === 0, `${label}: leaked raw HTML/markup in visible text: ${stats.leaked.join(', ')}`);
  assert(
    stats.overflowX <= 2,
    `${label}: horizontal overflow detected (${stats.scrollWidth}px > ${stats.clientWidth}px)`,
  );
  return stats;
}

async function runUserGuideDeepChecks(page) {
  // 1. Check all 9 command templates decoded and have no leftover placeholders.
  const cmdCount = await page.locator('[data-cmd-template]').count();
  assert(cmdCount === 9, `expected 9 data-cmd-template blocks, found ${cmdCount}`);
  const initialCmds = await page.locator('[data-cmd-template]').allTextContents();
  for (const [i, text] of initialCmds.entries()) {
    assert(!text.includes('{BIN}') && !text.includes('{REPO}') && !text.includes('{CARGO_ENV}'),
      `command block ${i + 1} still has unsubstituted placeholders`);
  }

  // 2. Command Customizer toggles update snippets live.
  await page.locator('#binModeGroup button[data-bin="installed"]').click();
  await page.fill('#repoRootInput', '/tmp/demo-repo');
  await page.check('#cargoHomeToggle');
  const firstCmd = await page.locator('[data-cmd-template]').first().textContent();
  assert(firstCmd.includes('CARGO_HOME="$HOME/.cargo"'), 'CARGO_HOME prefix missing after toggle');
  const initCmd = await page.locator('[data-cmd-template]').nth(3).textContent();
  assert(initCmd.includes('doctree init /tmp/demo-repo'), 'installed mode + custom repo did not update init command');
  // Reset back to clean defaults for screenshots.
  await page.uncheck('#cargoHomeToggle');
  await page.locator('#binModeGroup button[data-bin="cargo"]').click();
  await page.fill('#repoRootInput', '/abs/path/to/my-repo');

  // 3. File-Tree Explorer updates details panel.
  await page.locator('#fileTreePane .tree-btn[data-file=".cache/doctree.db"]').click();
  const detailPath = await page.locator('#fileDetailPane .detail-path').textContent();
  assert(detailPath.trim() === '.cache/doctree.db', `unexpected detail path: ${detailPath}`);

  // 4. Live Hash & Suspect-Link Simulator exact parity + state transitions.
  const baselineHash = 'sha256:7d3e37cf1d0a05518eef42813f87fcab60a633924310d2c87ef5f536f6391591';
  await page.waitForFunction(
    (expected) => document.getElementById('simLiveHash')?.textContent === expected,
    baselineHash,
  );
  assert((await page.locator('#edgeStatusBadge').textContent()).trim() === 'APPROVED', 'baseline edge should be APPROVED');

  await page.locator('[data-preset="whitespace"]').click();
  await page.waitForFunction(
    (expected) => document.getElementById('simLiveHash')?.textContent === expected,
    baselineHash,
  );
  assert((await page.locator('#edgeStatusBadge').textContent()).trim() === 'APPROVED', 'CRLF/whitespace must keep APPROVED');

  await page.locator('[data-preset="statement"]').click();
  await page.waitForFunction(() => document.getElementById('edgeStatusBadge')?.textContent?.trim() === 'SUSPECT');
  const driftedHash = (await page.locator('#simLiveHash').textContent()).trim();
  assert(driftedHash !== baselineHash, 'normative edit must change normative_hash');

  await page.locator('#simRatifyBtn').click();
  assert((await page.locator('#edgeStatusBadge').textContent()).trim() === 'SUSPECT', 'ratify alone must leave link SUSPECT');
  await page.locator('#simApproveLinkBtn').click();
  assert((await page.locator('#edgeStatusBadge').textContent()).trim() === 'APPROVED', 'approve-link must restore APPROVED');
  await page.locator('[data-preset="reset"]').click();
  await page.waitForFunction(
    (expected) => document.getElementById('simLiveHash')?.textContent === expected,
    baselineHash,
  );

  // 5. Governance Sandbox tabs + scenario switching.
  await page.locator('#governanceSandbox .tab-btn[data-tab="gov-rw"]').click();
  assert(await page.locator('#gov-rw').evaluate((el) => el.classList.contains('active')), 'gov-rw tab did not activate');
  await page.locator('[data-scenario="forbidden_field"]').click();
  const verdict = await page.locator('#sandboxOutput .sandbox-verdict').textContent();
  assert(verdict.includes('ForbiddenFieldViolation'), `unexpected sandbox verdict: ${verdict}`);

  // 6. CLI & MCP tables count + filtering.
  assert((await page.locator('#cliRefTable tbody tr').count()) === 16, 'expected 16 CLI rows');
  assert((await page.locator('#mcpRefTable tbody tr').count()) === 19, 'expected 19 MCP rows');
  await page.locator('#mcpFilterBar [data-mcp-filter="write"]').click();
  const visibleWrite = await page.locator('#mcpRefTable tbody tr').evaluateAll(
    (rows) => rows.filter((r) => r.style.display !== 'none').length,
  );
  assert(visibleWrite === 7, `expected 7 visible write MCP rows, got ${visibleWrite}`);
  await page.locator('#mcpFilterBar [data-mcp-filter="all"]').click();

  // 7. Progress checklist toggle + reset.
  await page.locator('.complete-toggle[data-complete="act-0"]').click();
  assert((await page.locator('#progressText').textContent()).includes('1 / 7'), 'progress counter did not increment');
  await page.locator('#resetProgressBtn').click();
  assert((await page.locator('#progressText').textContent()).includes('0 / 7'), 'progress counter did not reset');
}

let browser;
try {
  browser = await chromium.launch({ headless: true });
  const allErrors = [];
  const allBlocked = [];

  for (const entry of pagesToCheck) {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const page = await context.newPage();
    const { errors, blockedRequests } = await attachGuards(page, entry.name);

    await page.goto(pathToFileURL(entry.file).href, { waitUntil: 'load' });
    const desktopStats = await checkCommonLayout(page, `${entry.name} (desktop 1440x900)`);
    console.log(`PASS layout: ${entry.name} desktop — "${desktopStats.title}" (overflowX=${desktopStats.overflowX}px)`);

    if (entry.deepChecks) {
      await runUserGuideDeepChecks(page);
      console.log(`PASS interactive: ${entry.name} — all 6 widgets verified`);

      if (!skipScreenshots) {
        await page.evaluate(() => window.scrollTo(0, 0));
        await page.waitForTimeout(150);
        const initialTheme = await page.evaluate(() => document.documentElement.getAttribute('data-theme'));
        await page.screenshot({ path: path.join(outDir, `user-guide-${initialTheme}-top.png`) });

        // Toggle theme and verify it flips cleanly.
        await page.locator('#themeBtn').click();
        await page.evaluate(() => window.scrollTo(0, 0));
        await page.waitForTimeout(150);
        const toggledTheme = await page.evaluate(() => document.documentElement.getAttribute('data-theme'));
        assert(
          toggledTheme && toggledTheme !== initialTheme,
          `theme toggle did not flip theme (stayed '${toggledTheme}')`,
        );
        await page.screenshot({ path: path.join(outDir, `user-guide-${toggledTheme}-top.png`) });

        // Ensure widget screenshots are taken in dark mode for visual parity with the spec.
        if (toggledTheme !== 'dark') {
          await page.locator('#themeBtn').click();
          await page.waitForTimeout(100);
        }

        await page.locator('#hashSimWidget').scrollIntoViewIfNeeded();
        await page.waitForTimeout(150);
        await page.screenshot({ path: path.join(outDir, 'user-guide-hash-sim.png') });

        await page.locator('#governanceSandbox').scrollIntoViewIfNeeded();
        await page.waitForTimeout(150);
        await page.screenshot({ path: path.join(outDir, 'user-guide-sandbox.png') });
      }
    } else if (!skipScreenshots) {
      await page.screenshot({ path: path.join(outDir, `${entry.name}-desktop.png`) });
    }

    // Mobile viewport overflow check.
    await page.setViewportSize({ width: 390, height: 844 });
    await page.waitForTimeout(150);
    await checkCommonLayout(page, `${entry.name} (mobile 390x844)`);
    console.log(`PASS layout: ${entry.name} mobile (390x844)`);
    if (entry.deepChecks && !skipScreenshots) {
      await page.evaluate(() => window.scrollTo(0, 0));
      await page.screenshot({ path: path.join(outDir, 'user-guide-mobile.png') });
    }

    allErrors.push(...errors);
    allBlocked.push(...blockedRequests);
    await context.close();
  }

  if (allErrors.length > 0 || allBlocked.length > 0) {
    console.error('HTML smoke check failures:');
    for (const err of [...allErrors, ...allBlocked]) console.error(' ', err);
    process.exitCode = 1;
  } else {
    console.log(`ALL HTML SMOKE CHECKS PASSED${skipScreenshots ? '' : ` (screenshots in ${outDir})`}`);
  }
} finally {
  if (browser) await browser.close();
}
