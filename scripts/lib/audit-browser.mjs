// Vundabar visual audit — headless Chromium + Chrome DevTools Protocol client.
//
// No npm dependencies: global WebSocket/fetch (Node 24) + child_process. One
// browser process; multiple isolated browser contexts/pages (admin workers,
// auth page, member pages, interaction page). Each page collects console,
// exception, CSP/log, network-response and dialog events for route checks.

import { spawn } from 'node:child_process';
import { createWriteStream, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import {
  AuditFail,
  AuditSkip,
  findCommand,
  sleep,
  truncate,
  waitFor,
} from './audit-common.mjs';

const KEY_DEFS = {
  Tab: { key: 'Tab', code: 'Tab', vk: 9 },
  Escape: { key: 'Escape', code: 'Escape', vk: 27 },
  Enter: { key: 'Enter', code: 'Enter', vk: 13, text: '\r' },
  Space: { key: ' ', code: 'Space', vk: 32, text: ' ' },
  Slash: { key: '/', code: 'Slash', vk: 191, text: '/' },
  BracketRight: { key: ']', code: 'BracketRight', vk: 221, text: ']' },
  BracketLeft: { key: '[', code: 'BracketLeft', vk: 219, text: '[' },
  ArrowRight: { key: 'ArrowRight', code: 'ArrowRight', vk: 39 },
  ArrowLeft: { key: 'ArrowLeft', code: 'ArrowLeft', vk: 37 },
  Home: { key: 'Home', code: 'Home', vk: 36 },
  End: { key: 'End', code: 'End', vk: 35 },
};

function findChromium() {
  const candidates = [process.env.CHROME_BIN, 'chromium', 'chromium-browser', 'google-chrome', 'google-chrome-stable'].filter(Boolean);
  for (const candidate of candidates) {
    const resolved = findCommand(candidate);
    if (resolved) return resolved;
  }
  return '';
}

/** Small CDP websocket client with session multiplexing. */
class Cdp {
  constructor(wsUrl, { log }) {
    this.wsUrl = wsUrl;
    this.log = log;
    this.nextId = 1;
    this.pending = new Map();
    this.listeners = new Map();
    this.anyListeners = [];
    this.closed = false;
  }

  async connect({ timeoutMs = 10000 } = {}) {
    await new Promise((resolveOpen, rejectOpen) => {
      const ws = new WebSocket(this.wsUrl);
      this.ws = ws;
      const timer = setTimeout(() => rejectOpen(new Error(`CDP websocket open timed out (${timeoutMs}ms)`)), timeoutMs);
      ws.addEventListener('open', () => {
        clearTimeout(timer);
        resolveOpen();
      });
      ws.addEventListener('error', (event) => {
        clearTimeout(timer);
        rejectOpen(new Error(`CDP websocket error: ${event?.message || 'connection failed'}`));
      });
      ws.addEventListener('message', (event) => this.#onMessage(event.data));
      ws.addEventListener('close', () => {
        this.closed = true;
        for (const { reject } of this.pending.values()) reject(new Error('CDP connection closed'));
        this.pending.clear();
      });
    });
  }

  #onMessage(raw) {
    let message;
    try {
      message = JSON.parse(typeof raw === 'string' ? raw : Buffer.from(raw).toString('utf8'));
    } catch {
      return;
    }
    if (message.id && this.pending.has(message.id)) {
      const { resolve, reject, timer } = this.pending.get(message.id);
      clearTimeout(timer);
      this.pending.delete(message.id);
      if (message.error) reject(new Error(`${message.error.message || 'CDP error'}${message.error.data ? `: ${message.error.data}` : ''}`));
      else resolve(message.result || {});
      return;
    }
    if (message.method) {
      if (message.sessionId) {
        const key = `${message.sessionId}:${message.method}`;
        for (const handler of this.listeners.get(key) || []) {
          try {
            handler(message.params || {}, message.sessionId);
          } catch (error) {
            this.log?.warn(`event handler failed for ${message.method}: ${error.message}`);
          }
        }
      }
      for (const handler of this.anyListeners) {
        try {
          handler(message.method, message.params || {}, message.sessionId);
        } catch {
          /* listener errors must not break the protocol loop */
        }
      }
    }
  }

  on(sessionId, method, handler) {
    const key = `${sessionId}:${method}`;
    if (!this.listeners.has(key)) this.listeners.set(key, []);
    this.listeners.get(key).push(handler);
    return () => {
      const list = this.listeners.get(key) || [];
      const index = list.indexOf(handler);
      if (index >= 0) list.splice(index, 1);
    };
  }

  send(method, params = {}, sessionId = undefined, { timeoutMs = 30000 } = {}) {
    if (this.closed) return Promise.reject(new Error(`CDP closed before ${method}`));
    const id = this.nextId;
    this.nextId += 1;
    const payload = { id, method, params };
    if (sessionId) payload.sessionId = sessionId;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`CDP ${method} timed out after ${timeoutMs}ms`));
      }, timeoutMs);
      this.pending.set(id, { resolve, reject, timer });
      try {
        this.ws.send(JSON.stringify(payload));
      } catch (error) {
        clearTimeout(timer);
        this.pending.delete(id);
        reject(error);
      }
    });
  }

  close() {
    this.closed = true;
    try {
      this.ws?.close();
    } catch {
      /* already closed */
    }
  }
}

async function pageEvalAny(page, pattern, scope, index) {
  return page.evaluate(`(() => {
    const re = new RegExp(${JSON.stringify(pattern)}, 'i');
    const root = document.querySelector(${JSON.stringify(scope)}) || document;
    const els = [...root.querySelectorAll('button, a[href], [role="button"], [role="menuitem"]')].filter((el) => {
      const cs = getComputedStyle(el);
      const r = el.getBoundingClientRect();
      return cs.display !== 'none' && cs.visibility !== 'hidden' && r.width > 0 && r.height > 0;
    });
    const matches = els.filter((el) => re.test(((el.innerText || '') + ' ' + (el.getAttribute('aria-label') || '')).trim()));
    const el = matches[${index}];
    if (!el) return null;
    el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
    const r = el.getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2, vw: innerWidth, vh: innerHeight, text: ((el.innerText || '') + ' ' + (el.getAttribute('aria-label') || '')).trim().slice(0, 80), tag: el.tagName.toLowerCase(), count: matches.length };
  })()`);
}

// Script injected before every new document in a worker page: pin the theme
// preference (equivalent to a user's persisted `vundabar.theme`). Runs before
// the app's module code, so `initTheme()` resolves the requested theme.
function themeBootstrapSource(theme) {
  return `try { localStorage.setItem('vundabar.theme', ${JSON.stringify(theme)}); } catch (e) {}`;
}

/** A single browser page/target with its own context, event capture and helpers. */
export class AuditPage {
  constructor({ cdp, targetId, sessionId, contextId, name, baseUrl, config, log }) {
    this.cdp = cdp;
    this.targetId = targetId;
    this.sessionId = sessionId;
    this.contextId = contextId;
    this.name = name;
    this.baseUrl = baseUrl;
    this.config = config;
    this.log = log;
    this.seq = 0;
    this.captureStart = 0;
    this.errors = [];
    this.responses = [];
    this.requests = [];
    this.logs = [];
    this.dialogs = [];
    this.loadingFailed = [];
    this.requestById = new Map();
    this.loadWaiters = [];
    this.loadCount = 0;
    this.offlinePhase = false;
    this.offlineNoise = [];
    this.currentTheme = '';
    this.themeScriptId = null;
    this.currentViewport = '';
    this.screenshotCount = 0;
    this.screenshotBytes = 0;
    this.chrome = null;
  }

  async init({ width, height, session, theme = 'dark' }) {
    const { sessionId } = this;
    for (const domain of ['Page', 'Runtime', 'Log', 'Network']) {
      await this.cdp.send(`${domain}.enable`, {}, sessionId);
    }
    await this.cdp.send('Network.setCacheDisabled', { cacheDisabled: true }, sessionId);
    this.#wireEvents();
    if (session?.cookies) {
      for (const [name, value] of Object.entries(session.cookies)) {
        const isHttpOnly = name === 'vundabar_session';
        await this.cdp.send(
          'Network.setCookie',
          { name, value, url: `${this.baseUrl}/`, httpOnly: isHttpOnly, sameSite: 'Lax' },
          sessionId,
        );
      }
    }
    await this.setViewport(width, height);
    if (theme) await this.setTheme(theme);
    return this;
  }

  #wireEvents() {
    const { cdp, sessionId } = this;
    const push = (target, entry) => {
      this.seq += 1;
      target.push({ ...entry, seq: this.seq, at: Date.now() });
    };
    cdp.on(sessionId, 'Runtime.consoleAPICalled', (params) => {
      const text = (params.args || [])
        .map((arg) => {
          if (arg.value !== undefined) return typeof arg.value === 'string' ? arg.value : JSON.stringify(arg.value);
          return arg.description || arg.unserializableValue || arg.type || '';
        })
        .join(' ');
      if (params.type === 'error' || params.type === 'assert') {
        push(this.errors, { kind: 'console', level: 'error', text: truncate(text, 500) });
      } else if (params.type === 'warning') {
        push(this.logs, { kind: 'console-warning', text: truncate(text, 300) });
      }
    });
    cdp.on(sessionId, 'Runtime.exceptionThrown', (params) => {
      const details = params.exceptionDetails || {};
      const text = details.exception?.description || details.text || 'uncaught exception';
      push(this.errors, { kind: 'exception', text: truncate(text, 600), url: details.url || '' });
    });
    cdp.on(sessionId, 'Log.entryAdded', (params) => {
      const entry = params.entry || {};
      const record = {
        kind: 'log',
        source: entry.source || '',
        level: entry.level || '',
        text: truncate(entry.text || '', 500),
        url: entry.url || '',
      };
      push(this.logs, record);
      if (record.level === 'error' || record.source === 'security') {
        push(this.errors, record);
      }
    });
    cdp.on(sessionId, 'Network.requestWillBeSent', (params) => {
      const url = params.request?.url || '';
      this.requestById.set(params.requestId, { url, method: params.request?.method || 'GET', type: params.type || '' });
      push(this.requests, { url, method: params.request?.method || 'GET', type: params.type || '', requestId: params.requestId });
    });
    cdp.on(sessionId, 'Network.responseReceived', (params) => {
      const url = params.response?.url || this.requestById.get(params.requestId)?.url || '';
      push(this.responses, {
        url,
        status: params.response?.status ?? 0,
        mimeType: params.response?.mimeType || '',
        type: params.type || '',
        requestId: params.requestId,
      });
    });
    cdp.on(sessionId, 'Network.loadingFailed', (params) => {
      const info = this.requestById.get(params.requestId) || {};
      push(this.loadingFailed, {
        url: info.url || '',
        errorText: params.errorText || '',
        type: params.type || info.type || '',
        canceled: Boolean(params.canceled),
        requestId: params.requestId,
      });
    });
    cdp.on(sessionId, 'Page.loadEventFired', () => {
      this.loadCount += 1;
      const waiters = this.loadWaiters.splice(0);
      for (const resolve of waiters) resolve();
    });
    cdp.on(sessionId, 'Page.javascriptDialogOpening', (params) => {
      push(this.dialogs, { kind: 'dialog', type: params.type, message: params.message || '' });
      cdp.send('Page.handleJavaScriptDialog', { accept: true }, sessionId).catch(() => {});
    });
    cdp.on(sessionId, 'Inspector.targetCrashed', () => {
      push(this.errors, { kind: 'crash', text: 'page target crashed' });
    });
  }

  beginCapture() {
    this.captureStart = this.seq + 1;
  }

  /** Switch the pinned theme for subsequent full navigations. */
  async setTheme(theme) {
    if (this.currentTheme === theme) return;
    if (this.themeScriptId) {
      await this.cdp.send('Page.removeScriptToEvaluateOnNewDocument', { identifier: this.themeScriptId }, this.sessionId).catch(() => {});
      this.themeScriptId = null;
    }
    const { identifier } = await this.cdp.send(
      'Page.addScriptToEvaluateOnNewDocument',
      { source: themeBootstrapSource(theme) },
      this.sessionId,
    );
    this.themeScriptId = identifier;
    this.currentTheme = theme;
  }

  async setViewport(width, height) {
    const key = `${width}x${height}`;
    if (this.currentViewport === key) return;
    await this.cdp.send(
      'Emulation.setDeviceMetricsOverride',
      { width, height, deviceScaleFactor: 1, mobile: false, screenWidth: width, screenHeight: height },
      this.sessionId,
    );
    this.currentViewport = key;
  }

  /** Navigate and wait for the load event. Returns `{url, loadCount}`. */
  async navigate(url, { timeoutMs = this.config.browser.navigationTimeoutMs } = {}) {
    const loadPromise = new Promise((resolve) => this.loadWaiters.push(resolve));
    const result = await this.cdp.send('Page.navigate', { url }, this.sessionId, { timeoutMs: 20000 });
    if (result.errorText) throw new Error(`navigation to ${url} failed: ${result.errorText}`);
    await Promise.race([
      loadPromise,
      sleep(timeoutMs).then(() => {
        throw new Error(`load event for ${url} timed out after ${timeoutMs}ms`);
      }),
    ]);
    return { url, loadCount: this.loadCount };
  }

  async evaluate(expression, { awaitPromise = true, returnByValue = true, userGesture = false } = {}) {
    const result = await this.cdp.send(
      'Runtime.evaluate',
      { expression, awaitPromise, returnByValue, userGesture, replMode: false },
      this.sessionId,
      { timeoutMs: 45000 },
    );
    if (result.exceptionDetails) {
      const details = result.exceptionDetails;
      const text = details.exception?.description || details.text || 'evaluation threw';
      throw new Error(`in-page evaluate failed: ${truncate(text, 500)}`);
    }
    return result.result?.value;
  }

  /** Poll an in-page expression until truthy (or timeout; returns bool). */
  async waitForExpression(expression, { timeoutMs = 8000, intervalMs = 120, label = 'expression' } = {}) {
    const started = Date.now();
    let lastError = null;
    while (Date.now() - started < timeoutMs) {
      try {
        const value = await this.evaluate(expression);
        if (value) return { ok: true, elapsedMs: Date.now() - started };
      } catch (error) {
        lastError = error;
      }
      await sleep(intervalMs);
    }
    this.log?.debug(`waitForExpression timed out (${label}): ${expression.slice(0, 120)}${lastError ? ` — ${lastError.message}` : ''}`);
    return { ok: false, elapsedMs: Date.now() - started };
  }

  /** Current href pathname (convenience). */
  async location() {
    return this.evaluate('({href: location.href, pathname: location.pathname, search: location.search})');
  }

  async setOffline(offline) {
    this.offlinePhase = offline;
    await this.cdp.send(
      'Network.emulateNetworkConditions',
      {
        offline,
        latency: 0,
        downloadThroughput: offline ? 0 : -1,
        uploadThroughput: offline ? 0 : -1,
        connectionType: offline ? 'none' : 'wifi',
      },
      this.sessionId,
    );
  }

  async setReducedMotion(reduce) {
    await this.cdp.send(
      'Emulation.setEmulatedMedia',
      { features: [{ name: 'prefers-reduced-motion', value: reduce ? 'reduce' : 'no-preference' }] },
      this.sessionId,
    );
  }

  /** Press a key via real CDP input events (Tab/Escape/Enter/Space/Slash/…). */
  async pressKey(name, { modifiers = 0, count = 1 } = {}) {
    const def = KEY_DEFS[name];
    if (!def) throw new Error(`unknown key: ${name}`);
    for (let i = 0; i < count; i += 1) {
      const base = {
        key: def.key,
        code: def.code,
        windowsVirtualKeyCode: def.vk,
        nativeVirtualKeyCode: def.vk,
        modifiers,
      };
      if (def.text) {
        await this.cdp.send('Input.dispatchKeyEvent', { type: 'keyDown', ...base, text: def.text, unmodifiedText: def.text }, this.sessionId);
      } else {
        await this.cdp.send('Input.dispatchKeyEvent', { type: 'rawKeyDown', ...base }, this.sessionId);
      }
      await this.cdp.send('Input.dispatchKeyEvent', { type: 'keyUp', ...base }, this.sessionId);
      await sleep(60);
    }
  }

  async insertText(text) {
    await this.cdp.send('Input.insertText', { text }, this.sessionId);
    await sleep(60);
  }

  /** Focus an element via in-page focus (for form inputs) without clicking. */
  async focusSelector(selector) {
    return this.evaluate(`(() => {
      const el = document.querySelector(${JSON.stringify(selector)});
      if (!el) return { ok: false, reason: 'not found' };
      el.focus();
      return { ok: document.activeElement === el || el.contains(document.activeElement), tag: el.tagName };
    })()`);
  }

  /** Real mouse click at the element's viewport center; detects occlusion. */
  async clickSelector(selector, { index = 0, timeoutMs = 5000, settleMs = 120 } = {}) {
    const info = await this.evaluate(`(() => {
      const els = [...document.querySelectorAll(${JSON.stringify(selector)})];
      const el = els[${index}];
      if (!el) return { found: false, count: els.length };
      el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
      const rect = el.getBoundingClientRect();
      const cs = getComputedStyle(el);
      return {
        found: true, count: els.length,
        x: rect.left + rect.width / 2, y: rect.top + rect.height / 2,
        left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom,
        width: rect.width, height: rect.height,
        vw: window.innerWidth, vh: window.innerHeight,
        disabled: Boolean(el.disabled) || el.getAttribute('aria-disabled') === 'true',
        display: cs.display, visibility: cs.visibility, pointerEvents: cs.pointerEvents,
        label: (el.getAttribute('aria-label') || el.innerText || '').trim().slice(0, 80),
      };
    })()`);
    if (!info.found) return { ok: false, reason: `selector not found: ${selector}`, info };
    if (info.disabled) return { ok: false, reason: `element disabled: ${selector}`, info };
    if (info.width <= 0 || info.height <= 0 || info.display === 'none' || info.visibility === 'hidden') {
      return { ok: false, reason: `element not visible: ${selector}`, info };
    }
    const x = Math.min(Math.max(info.x, 1), info.vw - 1);
    const y = Math.min(Math.max(info.y, 1), info.vh - 1);
    const hit = await this.evaluate(`(() => {
      const el = document.elementFromPoint(${x}, ${y});
      if (!el) return { hit: null };
      return { hit: el.tagName + (el.id ? '#' + el.id : '') + (el.className && typeof el.className === 'string' ? '.' + el.className.split(/\\s+/).slice(0, 2).join('.') : '') };
    })()`);
    await this.cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y }, this.sessionId);
    await this.cdp.send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', buttons: 1, clickCount: 1 }, this.sessionId);
    await this.cdp.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', buttons: 0, clickCount: 1 }, this.sessionId);
    if (settleMs > 0) await sleep(settleMs);
    return { ok: true, info, x, y, hit: hit?.hit || null };
  }

  /** Real mouse click on the first button/link matching `pattern` inside `scope`. */
  async clickByText(pattern, { scope = 'body', settleMs = 150, index = 0 } = {}) {
    const info = await pageEvalAny(this, pattern, scope, index);
    if (!info) return { ok: false, reason: `no clickable matching /${pattern}/ inside ${scope}` };
    const x = Math.min(Math.max(info.x, 1), info.vw - 1);
    const y = Math.min(Math.max(info.y, 1), info.vh - 1);
    await this.cdp.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y }, this.sessionId);
    await this.cdp.send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', buttons: 1, clickCount: 1 }, this.sessionId);
    await this.cdp.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', buttons: 0, clickCount: 1 }, this.sessionId);
    if (settleMs > 0) await sleep(settleMs);
    return { ok: true, ...info };
  }

  /** Capture a PNG of the current viewport. */
  async screenshot(path) {
    const { data } = await this.cdp.send('Page.captureScreenshot', { format: 'png', fromSurface: true, captureBeyondViewport: false }, this.sessionId, { timeoutMs: 30000 });
    const buffer = Buffer.from(data, 'base64');
    writeFileSync(path, buffer);
    this.screenshotCount += 1;
    this.screenshotBytes += buffer.length;
    return { path, bytes: buffer.length, base64: data };
  }

  /**
   * Summarize browser problems captured since `beginCapture()`.
   * Filters expected 404 URLs for invalid-id routes and, during the offline
   * phase, browser network noise (uncaught JS errors still count).
   */
  collectProblems({ expect404 = [], offlineNoise = false } = {}) {
    const since = this.captureStart;
    const matchesExpect = (text) => Boolean(text) && expect404.some((pattern) => text.includes(pattern));
    const isNetworkNoise = (entry) => {
      const text = `${entry.text || ''} ${entry.errorText || ''}`;
      if (entry.kind === 'exception') return false;
      if (entry.kind === 'crash') return false;
      if (entry.source === 'security') return false;
      if (entry.kind === 'log' && entry.source === 'security') return false;
      if (/net::ERR_|ERR_INTERNET_DISCONNECTED|ERR_NETWORK_CHANGED|ERR_CONNECTION_|Failed to load resource/i.test(text)) return true;
      if (entry.kind === 'console' && /Failed to fetch|NetworkError|Load failed|network error/i.test(text)) return true;
      return false;
    };
    const problems = [];
    for (const entry of this.errors) {
      if (entry.seq < since) continue;
      if (matchesExpect(`${entry.url || ''} ${entry.text || ''}`)) continue;
      if (offlineNoise && isNetworkNoise(entry)) {
        this.offlineNoise.push(entry);
        continue;
      }
      problems.push({ ...entry, origin: 'browser' });
    }
    for (const entry of this.responses) {
      if (entry.seq < since) continue;
      if (entry.status < 400) continue;
      if (matchesExpect(entry.url)) continue;
      if (entry.url.endsWith('/favicon.ico')) continue;
      if (offlineNoise && /ERR_/.test(entry.url)) continue;
      problems.push({ kind: 'http', origin: 'network', text: `${entry.status} ${entry.type || ''} ${entry.url}`, url: entry.url, status: entry.status });
    }
    for (const entry of this.loadingFailed) {
      if (entry.seq < since) continue;
      if (entry.errorText === 'net::ERR_ABORTED' || entry.canceled) continue;
      if (matchesExpect(entry.url)) continue;
      if (entry.url.endsWith('/favicon.ico')) continue;
      if (offlineNoise && isNetworkNoise({ ...entry, kind: 'network' })) {
        this.offlineNoise.push({ ...entry, kind: 'network' });
        continue;
      }
      problems.push({ kind: 'loading-failed', origin: 'network', text: `${entry.errorText} ${entry.url}`, url: entry.url });
    }
    for (const entry of this.dialogs) {
      if (entry.seq < since) continue;
      problems.push({ kind: 'dialog', origin: 'browser', text: `unexpected ${entry.type}: ${entry.message}` });
    }
    return problems;
  }

  /** Requests/responses captured since beginCapture(), for route evidence. */
  captureEvidence() {
    const since = this.captureStart;
    return {
      requests: this.requests.filter((r) => r.seq >= since),
      responses: this.responses.filter((r) => r.seq >= since),
      errors: this.errors.filter((r) => r.seq >= since),
      logs: this.logs.filter((r) => r.seq >= since),
      offlineNoise: this.offlineNoise,
    };
  }
}

/** Launch Chromium, connect CDP, create page contexts. */
export async function launchBrowser({ config, artifactDir = '', log, runDir = '' }) {
  const binary = findChromium();
  if (!binary) {
    throw new AuditSkip('Chromium not found (set CHROME_BIN or run inside nix develop; look for chromium on PATH)');
  }
  const baseRunDir = runDir || artifactDir || process.cwd();
  const profileDir = join(baseRunDir, 'chrome-profile');
  mkdirSync(profileDir, { recursive: true });
  rmSync(profileDir, { recursive: true, force: true });
  mkdirSync(profileDir, { recursive: true });
  const logPath = join(baseRunDir, 'browser.log');
  const logStream = createWriteStream(logPath, { flags: 'w' });
  const { width, height } = config.browser;
  const baseArgs = [
    '--headless=new',
    '--disable-gpu',
    '--hide-scrollbars',
    '--force-color-profile=srgb',
    '--disable-crash-reporter',
    '--disable-breakpad',
    '--remote-debugging-port=0',
    `--user-data-dir=${profileDir}`,
    '--no-first-run',
    '--no-default-browser-check',
    '--disable-features=BackForwardCache',
    '--disable-background-networking',
    '--disable-component-update',
    '--disable-sync',
    '--disable-extensions',
    '--disable-dev-shm-usage',
    '--disable-background-timer-throttling',
    '--disable-renderer-backgrounding',
    '--disable-backgrounding-occluded-windows',
    '--mute-audio',
    `--window-size=${width},${height}`,
    'about:blank',
  ];
  // nixpkgs Chromium is not setuid-root, so the SUID sandbox always aborts;
  // default to --no-sandbox there (and for root / explicit env). A failed
  // launch still retries the other mode below.
  const preferNoSandbox =
    process.env.VUNDABAR_AUDIT_NO_SANDBOX === '1' ||
    (typeof process.getuid === 'function' && process.getuid() === 0) ||
    binary.includes('/nix/store/');

  const attempt = async ({ noSandbox, timeoutMs }) => {
    const args = noSandbox ? ['--no-sandbox', '--disable-setuid-sandbox', ...baseArgs] : baseArgs;
    const proc = spawn(binary, args, { cwd: process.cwd(), env: { ...process.env, HOME: profileDir, XDG_CONFIG_HOME: join(profileDir, 'config'), XDG_CACHE_HOME: join(profileDir, 'cache') }, stdio: ['ignore', 'ignore', 'pipe'] });
    let stderr = '';
    let port = 0;
    proc.stderr.on('data', (chunk) => {
      const text = String(chunk);
      stderr += text;
      logStream.write(text);
      if (stderr.length > 200000) stderr = stderr.slice(-120000);
      const match = stderr.match(/DevTools listening on ws:\/\/127\.0\.0\.1:(\d+)\//);
      if (match && !port) port = Number.parseInt(match[1], 10);
    });
    const started = Date.now();
    let spawnError = null;
    proc.on('error', (error) => {
      spawnError = error;
    });
    while (Date.now() - started < timeoutMs && !port) {
      if (spawnError) break;
      if (proc.exitCode !== null) break;
      await sleep(80);
    }
    if (port) return { proc, port, noSandbox, stderr: () => stderr };
    const exited = proc.exitCode !== null;
    if (!exited) proc.kill('SIGKILL');
    return { proc: null, port: 0, noSandbox, exited, spawnError, stderr: () => stderr };
  };

  let launched = null;
  const first = await attempt({ noSandbox: preferNoSandbox, timeoutMs: config.browser.launchTimeoutMs });
  if (first.port) {
    launched = first;
  } else {
    const sandboxHint = /sandbox|setuid|SUID/i.test(first.stderr());
    if (!sandboxHint && first.spawnError) {
      logStream.end();
      throw new AuditSkip(`Chromium could not be launched (${binary}): ${first.spawnError.message}`);
    }
    if (!sandboxHint && !first.exited && !preferNoSandbox) {
      logStream.end();
      throw new AuditSkip(`Chromium did not expose a DevTools port within ${config.browser.launchTimeoutMs}ms (${binary})`);
    }
    const otherMode = !preferNoSandbox;
    log?.debug(`chromium launch with noSandbox=${preferNoSandbox} failed (${first.exited ? 'exited' : 'no port'}); retrying with noSandbox=${otherMode}`);
    const second = await attempt({ noSandbox: otherMode, timeoutMs: Math.min(config.browser.launchTimeoutMs, 10000) });
    if (!second.port) {
      logStream.end();
      throw new AuditSkip(`Chromium could not be launched (${binary}): ${truncate(second.stderr().split('\n').filter(Boolean).slice(-3).join(' | '), 400)}`);
    }
    launched = second;
  }
  log?.info(`chromium ${launched.noSandbox ? '(--no-sandbox) ' : ''}pid=${launched.proc.pid}`);

  let version = null;
  let wsUrl = '';
  try {
    const versionRes = await waitFor(
      async () => {
        const res = await fetch(`http://127.0.0.1:${launched.port}/json/version`, { signal: AbortSignal.timeout(1500) });
        if (!res.ok) return null;
        return res.json();
      },
      { timeoutMs: 8000, intervalMs: 100, label: 'DevTools /json/version' },
    );
    version = versionRes;
    wsUrl = versionRes.webSocketDebuggerUrl;
  } catch (error) {
    launched.proc.kill('SIGKILL');
    logStream.end();
    throw new AuditSkip(`Chromium DevTools endpoint unreachable: ${error.message}`);
  }

  const cdp = new Cdp(wsUrl, { log });
  try {
    await cdp.connect();
  } catch (error) {
    launched.proc.kill('SIGKILL');
    logStream.end();
    throw new AuditSkip(`could not connect to Chromium DevTools: ${error.message}`);
  }
  log?.info(`chromium ready: ${version.Browser || 'Chromium'} (CDP port ${launched.port})`);

  const contextDefaults = { width, height };

  const createPage = async ({ name, baseUrl = '', session = null, theme = 'dark', width = contextDefaults.width, height = contextDefaults.height }) => {
    const context = await cdp.send('Target.createBrowserContext', { disposeOnDetach: true });
    const contextId = context.browserContextId;
    const target = await cdp.send('Target.createTarget', {
      url: 'about:blank',
      browserContextId: contextId,
      width,
      height,
    });
    const attached = await cdp.send('Target.attachToTarget', { targetId: target.targetId, flatten: true });
    const page = new AuditPage({
      cdp,
      targetId: target.targetId,
      sessionId: attached.sessionId,
      contextId,
      name,
      baseUrl,
      config,
      log,
    });
    await page.init({ width, height, session, theme });
    return page;
  };

  const close = async () => {
    try {
      cdp.send('Browser.close', {}, undefined, { timeoutMs: 2000 }).catch(() => {});
    } catch {
      /* ignore */
    }
    cdp.close();
    await sleep(200);
    if (launched.proc.exitCode === null) {
      launched.proc.kill('SIGTERM');
      for (let i = 0; i < 30 && launched.proc.exitCode === null; i += 1) await sleep(100);
      if (launched.proc.exitCode === null) launched.proc.kill('SIGKILL');
    }
    await sleep(100);
    logStream.end();
    try {
      rmSync(profileDir, { recursive: true, force: true });
    } catch {
      /* best-effort */
    }
  };

  const closePage = async (page) => {
    if (!page || !page.targetId) return;
    try {
      await cdp.send('Target.closeTarget', { targetId: page.targetId }, undefined, { timeoutMs: 4000 });
    } catch {
      /* already closed */
    }
  };

  return {
    binary,
    version,
    cdp,
    createPage,
    closePage,
    close,
    logPath,
    browser: version.Browser || 'Chromium',
    noSandbox: launched.noSandbox,
  };
}

export { KEY_DEFS };
