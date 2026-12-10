// Run with: node --test bins/zen-agent-service/tests/team_web_behavior.test.cjs
// Execute the real workspace controller with deterministic DOM/API/timer boundaries.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { test } = require('node:test');
const { webcrypto } = require('node:crypto');

const source = fs.readFileSync(path.join(__dirname, '../assets/team/app.js'), 'utf8');
const start = source.indexOf('  async function workspaceFiles(');
const end = source.indexOf('  async function members(', start);
assert(start >= 0 && end > start, 'workspace controller boundaries');
const controller = source.slice(start, end);
const flush = () => new Promise(setImmediate);

class Element {
  constructor(tag, text) {
    Object.assign(this, { tag, textContent: text, children: [], value: '', listeners: {}, hidden: false });
  }
  get isConnected() { return this.root || !!this.parent?.isConnected; }
  append(...children) {
    for (const child of children) {
      if (child instanceof Element) {
        child.remove();
        child.parent = this;
      }
      this.children.push(child);
    }
  }
  remove() {
    if (this.parent) this.parent.children = this.parent.children.filter(child => child !== this);
    this.parent = null;
  }
  replaceChildren(...children) {
    for (const child of this.children) if (child instanceof Element) child.parent = null;
    this.children = [];
    this.append(...children);
  }
  addEventListener(name, callback) { this.listeners[name] = callback; }
}

async function harness({ active = true, artifacts = true, pendingQuestion, useSse = false } = {}) {
  const buttons = [], fields = [], forms = [], calls = [], notices = [];
  const timers = new Map();
  const now = '2026-11-17T00:00:00Z';
  let nextTimer = 0, prompt, failNextDetail = false;
  const streams = [];
  const detail = {
    messages: [], pending_approvals: [],
    tasks: active ? [{ input_text: 'task', lifecycle_state: 'WAITING_APPROVAL', updated_at: now }] : [],
    artifacts: artifacts ? [{ artifact_id: 'abcdef01-artifact', size: 1 }] : [],
  };
  const summary = id => ({ session_id: id, lifecycle_state: 'IDLE', updated_at: now });
  const api = async (url, method = 'GET', body) => {
    calls.push({ url, method, body });
    if (url.endsWith('/files')) return [];
    if (url.includes('workspace_id=')) {
      return url.includes('cursor=older')
        ? { items: [summary('s2')], next_cursor: null }
        : { items: [summary('s1')], next_cursor: 'older' };
    }
    if (url.endsWith('/repository')) return null;
    if (url.endsWith('/interactions/pending')) {
      if (pendingQuestion === undefined) throw Object.assign(Error('route unavailable'), { status: 404 });
      return { interaction: structuredClone(pendingQuestion) };
    }
    if (url.endsWith('/interactions/q1/resolve')) {
      pendingQuestion = null;
      return null;
    }
    if (url.endsWith('/prompts')) return new Promise((resolve, reject) => { prompt = { resolve, reject }; });
    if (/\/api\/v1\/sessions\/s[12]$/.test(url)) {
      if (failNextDetail) { failNextDetail = false; throw Error('temporary detail failure'); }
      return structuredClone(detail);
    }
    if (url.endsWith('/save')) return {};
    throw Error(`unexpected API call: ${url}`);
  };
  const el = (tag, text) => new Element(tag, text);
  const panel = (parent, text) => { const node = el('section', text); parent.append(node); return node; };
  const button = (text, action) => {
    const node = el('button', text); node.action = action; buttons.push(node); return node;
  };
  const field = (parent, title, type, value = '') => {
    const node = el(type || 'input', title); node.title = title; node.value = value;
    fields.push(node); parent.append(node); return node;
  };
  const form = (parent, title, setup, submit) => {
    const node = el('form'); parent.append(node);
    forms.push({ title, values: setup(node), submit });
  };
  const args = {
    el, panel, button, field, form, api,
    select: (parent, title, items) => field(parent, title, 'select', items[0]?.[0] || ''),
    textarea: (parent, title) => field(parent, title, 'textarea'),
    table(parent, headings, rows) {
      const node = el('table');
      for (const row of rows) for (const value of row) if (value instanceof Element) node.append(value);
      parent.append(node);
    },
    notice: text => notices.push(text),
    renderApprovalActions() {}, download() {}, request() {}, perform() {},
    confirm: () => true, epoch: 1, crypto: webcrypto,
    document: { createElement: tag => el(tag) },
    setTimeout(callback, delay) { const id = ++nextTimer; timers.set(id, { callback, delay }); return id; },
    clearTimeout: id => timers.delete(id),
    EventSource: useSse ? class {
      constructor() { this.listeners = {}; streams.push(this); }
      addEventListener(name, listener) { this.listeners[name] = listener; }
      close() { this.closed = true; }
    } : undefined,
  };
  const workspaceFiles = Function(...Object.keys(args), `${controller}; return workspaceFiles;`)(...Object.values(args));
  const root = el('root'); root.root = true;
  await workspaceFiles(root, { workspace_id: 'w', name: 'Workspace' });
  const findButton = text => buttons.findLast(node => node.isConnected && node.textContent === text);
  return {
    root, detail, calls, timers, notices, forms, findButton, streams,
    artifactPath: () => fields.findLast(node => node.isConnected && node.title === '保存逻辑路径'),
    async open() { await findButton('打开对话').action(); },
    async tick() {
      const entry = [...timers.entries()].find(([, timer]) => timer.delay === 2500);
      assert(entry, 'an active session must schedule polling');
      timers.delete(entry[0]); await entry[1].callback(); await flush();
    },
    submit(text = 'long prompt') {
      const f = forms.findLast(item => item.title === '发送消息');
      f.values.prompt.value = text;
      return f.submit(f.values);
    },
    resolvePrompt(reply = {}) { assert(prompt); prompt.resolve(reply); },
    rejectPrompt() { assert(prompt); prompt.reject(new DOMException('Request timed out', 'AbortError')); },
    rejectConflict() { assert(prompt); const error = Error('conflict'); error.status = 409; prompt.reject(error); },
    failDetail() { failNextDetail = true; },
  };
}

test('checklist restores on SSE reconnect and ignores older full snapshots', async () => {
  const h = await harness({ active: false, artifacts: false, useSse: true });
  const snapshot = (revision, text) => ({revision, items: [{id:'one', text, status:'pending'}]});
  const messages = node => [node.textContent, ...node.children.flatMap(messages)];
  h.detail.execution_todo = snapshot(2, 'Previous item');
  await h.open();
  assert(messages(h.root).some(text => text?.includes('Previous item')));
  const stream = h.streams.at(-1);
  h.detail.execution_todo = snapshot(9, 'Recovered item');
  stream.listeners.open();
  await flush();
  assert(messages(h.root).some(text => text?.includes('Recovered item')));
  h.detail.execution_todo = snapshot(2, 'Stale item');
  stream.listeners.runtime_event();
  await flush();
  assert(!messages(h.root).some(text => text?.includes('Stale item')));
  assert(messages(h.root).some(text => text?.includes('Recovered item')));
  h.detail.execution_todo = {revision: 10, items: []};
  stream.listeners.runtime_event();
  await flush();
  assert(messages(h.root).includes('执行清单为空'));
  assert(!messages(h.root).some(text => text?.includes('Recovered item')));
});

test('pending question survives refresh, keeps the answer draft, and submits its revision', async () => {
  const h = await harness({ pendingQuestion: {
    interaction_id: 'q1', revision: 3, kind: 'question', payload: {
      question: 'Which format?', options: [{ id: 'md', label: 'Markdown' }], allow_free_text: true,
    },
  }});
  await h.open();
  const form = h.forms.findLast(item => item.title === '发送回答');
  form.values.answer.value = 'PDF';
  await h.tick();
  assert.equal(h.forms.findLast(item => item.title === '发送回答'), form);
  assert.equal(form.values.answer.value, 'PDF');
  await h.findButton('Markdown').action();
  assert.deepEqual(h.calls.find(call => call.url.endsWith('/q1/resolve')).body, {
    expected_revision: 3, decision: { kind: 'choose_option', option_id: 'md' },
  });
  assert.equal(h.findButton('Markdown'), undefined);
});

test('polling retains the edited artifact path and its input node', async () => {
  const h = await harness(); await h.open();
  const input = h.artifactPath(); input.value = 'outputs/report.txt';
  await h.tick();
  assert.equal(h.artifactPath().value, 'outputs/report.txt');
  assert.equal(h.artifactPath(), input, 'unchanged artifacts must retain their editing controls');
});

test('new artifacts do not discard an existing artifact path draft', async () => {
  const h = await harness(); await h.open();
  const input = h.artifactPath(); input.value = 'outputs/report.txt';
  h.detail.artifacts.unshift({ artifact_id: 'new-artifact', size: 2 });
  await h.tick();
  assert(input.isConnected, 'the existing artifact control must remain in the table');
  assert.equal(input.value, 'outputs/report.txt');
});

test('session pagination loads the next cursor and refresh can return to the first page', async () => {
  const h = await harness();
  const next = h.findButton('下一页'); assert(next && !next.hidden, 'next_cursor must have a UI control');
  await next.action();
  assert(h.calls.some(call => call.url.includes('cursor=older')));
  assert(h.findButton('下一页').hidden, 'the final page must hide the next-page button');
  await h.findButton('打开对话').action();
  assert(h.calls.some(call => call.url === '/api/v1/sessions/s2'));
  await h.findButton('刷新会话').action();
  assert(!h.calls.findLast(call => call.url.includes('workspace_id=')).url.includes('cursor='));
});

test('an idle session starts polling while its prompt POST is still pending', async () => {
  const h = await harness({ active: false, artifacts: false }); await h.open();
  const before = h.calls.length, pending = h.submit(); await flush();
  const polling = h.timers.size, refreshed = h.calls.slice(before).some(call => call.method === 'GET');
  h.resolvePrompt(); await pending;
  assert(polling > 0 && refreshed, 'a pending prompt must start detail refresh and polling');
});

test('a timed-out prompt refreshes server state and retry preserves its turn ID', async () => {
  const h = await harness({ active: false, artifacts: false }); await h.open();
  const pending = h.submit(); await flush();
  const first = h.calls.find(call => call.url.endsWith('/prompts'));
  h.detail.tasks = [{ turn_id: first.body.turn_id, input_text: 'long prompt', lifecycle_state: 'EXECUTING', updated_at: '2026-11-17T00:01:00Z' }];
  const before = h.calls.length;
  h.rejectPrompt(); await pending.catch(() => {}); await flush();
  assert(h.calls.slice(before).some(call => call.url === '/api/v1/sessions/s1'), 'timeout must reconcile server state');
  assert([...h.timers.values()].some(timer => timer.delay === 2500), 'the running server task must remain tracked');
  assert(first.body.turn_id, 'prompt retries need a stable turn ID');
  const retry = h.submit(); await flush();
  const second = h.calls.findLast(call => call.url.endsWith('/prompts'));
  h.resolvePrompt(); await retry;
  assert.equal(second.body.turn_id, first.body.turn_id, 'retry must not create a second turn');
});

test('polling retries a transient detail error and stops after leaving the workspace', async () => {
  const h = await harness(); await h.open(); h.failDetail();
  await h.tick();
  assert(h.timers.size > 0, 'a transient error must not permanently stop task tracking');
  await h.tick();
  h.root.replaceChildren();
  const before = h.calls.length;
  await h.tick();
  assert.equal(h.calls.length, before, 'a detached view must not issue more polling requests');
  assert.equal(h.timers.size, 0);
});

test('a failed final read after prompt completion is retried from an idle session', async () => {
  const h = await harness({ active: false, artifacts: false }); await h.open();
  const pending = h.submit(); await flush();
  h.failDetail(); h.resolvePrompt(); await pending;
  assert(h.timers.size > 0, 'the final read must actually retry after announcing an automatic retry');
  await h.tick();
  assert.equal(h.timers.size, 0, 'a successful idle-state read must stop polling');
});

test('retrying an accepted turn reconciles its conflict without reporting a new failure', async () => {
  const h = await harness({ active: false, artifacts: false }); await h.open();
  const pending = h.submit(); await flush();
  const first = h.calls.find(call => call.url.endsWith('/prompts'));
  h.detail.tasks = [{ turn_id: first.body.turn_id, input_text: first.body.prompt_text, lifecycle_state: 'EXECUTING', updated_at: '2026-11-17T00:01:00Z' }];
  h.rejectPrompt(); await pending.catch(() => {});
  const retry = h.submit(); await flush(); h.rejectConflict();
  await assert.doesNotReject(retry, 'an accepted turn conflict should recover through its existing task');
  assert.equal(h.forms.findLast(form => form.title === '发送消息').values.prompt.value, '');
});

test('an unrelated prompt conflict is not mistaken for an accepted turn', async () => {
  const h = await harness({ active: false, artifacts: false }); await h.open();
  const pending = h.submit(); await flush(); h.rejectConflict();
  await assert.rejects(pending, error => error.status === 409);
  assert.equal(h.forms.findLast(form => form.title === '发送消息').values.prompt.value, 'long prompt');
});

test('a prompt completing after navigation does not refresh the detached view', async () => {
  const h = await harness({ active: false, artifacts: false }); await h.open();
  const pending = h.submit(); await flush();
  h.root.replaceChildren(); const before = h.calls.length;
  h.resolvePrompt(); await pending;
  assert.equal(h.calls.length, before);
});

function createFullAppHarness({ initialAuthed = false } = {}) {
  const byId = new Map();
  class DomNode {
    constructor(tag, id = '') {
      this.tag = tag;
      this.id = id;
      this.textContent = '';
      this.value = '';
      this.hidden = false;
      this.disabled = false;
      this.readOnly = false;
      this.required = false;
      this.className = '';
      this.children = [];
      this.parent = null;
      this.listeners = new Map();
      this.attributes = new Map();
      this.classes = new Set();
      this.classList = {
        toggle: (name, flag) => (flag ? this.classes.add(name) : this.classes.delete(name)),
        contains: name => this.classes.has(name),
      };
    }
    get isConnected() { return this.root || !!this.parent?.isConnected; }
    append(...items) {
      for (const item of items) {
        if (item instanceof DomNode) {
          item.remove();
          item.parent = this;
        }
        this.children.push(item);
      }
    }
    remove() {
      if (this.parent) this.parent.children = this.parent.children.filter(c => c !== this);
      this.parent = null;
    }
    replaceChildren(...items) {
      for (const c of this.children) if (c instanceof DomNode) c.parent = null;
      this.children = [];
      this.append(...items);
    }
    addEventListener(name, fn) {
      const list = this.listeners.get(name) || [];
      list.push(fn);
      this.listeners.set(name, list);
    }
    setAttribute(k, v) { this.attributes.set(k, String(v)); }
    removeAttribute(k) { this.attributes.delete(k); }
    async dispatch(name, event = { preventDefault() {} }) {
      for (const fn of this.listeners.get(name) || []) await fn(event);
    }
    findAll(pred, out = []) {
      if (pred(this)) out.push(this);
      for (const c of this.children) if (c instanceof DomNode) c.findAll(pred, out);
      return out;
    }
  }

  for (const id of [
    'navigation', 'identity', 'logout', 'title', 'notice', 'login',
    'pairing-form', 'pairing-code', 'pairing-label', 'redeem-login',
    'start-login', 'device', 'user-code', 'verification', 'content',
  ]) {
    const node = new DomNode('div', id);
    node.root = true;
    byId.set(id, node);
  }
  byId.get('pairing-label').value = '团队工作台';

  let authed = initialAuthed;
  const requests = [];
  const fetchImpl = async (url, init = {}) => {
    const pathname = new URL(url).pathname;
    const method = (init.method || 'GET').toUpperCase();
    const headers = init.headers instanceof Headers ? Object.fromEntries(init.headers.entries()) : {};
    requests.push({ method, pathname, headers, credentials: init.credentials, body: init.body });
    const jsonResp = (status, payload) => ({
      ok: status >= 200 && status < 300,
      status,
      headers: new Headers({ 'content-type': 'application/json' }),
      json: async () => payload,
    });
    if (pathname === '/auth/pairing/redeem' && method === 'POST') {
      assert.equal(headers['x-zen-requested-with'], 'web');
      assert.equal(init.credentials, 'same-origin');
      const body = JSON.parse(init.body);
      if (body.pairing_code !== 'zen_pair_valid') return jsonResp(400, { error: 'invalid_pairing_code' });
      authed = true;
      return jsonResp(200, { user_id: 'u-1', expires_in: 2592000, auth_mode: 'cookie' });
    }
    if (pathname === '/auth/token/revoke' && method === 'POST') {
      assert.equal(headers['x-zen-requested-with'], 'web');
      authed = false;
      return jsonResp(200, { revoked: true });
    }
    if (pathname === '/auth/device/start' && method === 'POST') {
      return jsonResp(503, { error: 'login_not_configured' });
    }
    if (!authed) return jsonResp(401, { error: 'invalid_token' });
    if (pathname === '/api/v1/me') {
      return jsonResp(200, { user_id: 'u-1', display_name: 'Admin Alice', org_role: 'admin' });
    }
    if (pathname.startsWith('/api/v1/workspaces') && pathname.endsWith('/files')) return jsonResp(200, []);
    if (pathname.startsWith('/api/v1/workspaces')) {
      return jsonResp(200, { items: [{ workspace_id: 'ws-1', name: 'Default WS', is_default: true }], next_cursor: null });
    }
    if (pathname.startsWith('/api/v1/team/projects')) return jsonResp(200, { items: [], next_cursor: null });
    if (pathname.startsWith('/api/v1/approvals/pending')) return jsonResp(200, { items: [] });
    if (pathname.startsWith('/api/v1/sessions')) return jsonResp(200, { items: [], next_cursor: null });
    throw new Error(`unexpected full-app request: ${method} ${pathname}`);
  };

  const sandbox = {
    document: {
      getElementById: id => byId.get(id),
      createElement: tag => new DomNode(tag),
      body: new DomNode('body'),
    },
    location: { origin: 'http://127.0.0.1:8089' },
    fetch: fetchImpl,
    Headers,
    URL,
    URLSearchParams,
    AbortController,
    Blob,
    Node: DomNode,
    crypto: webcrypto,
    navigator: { clipboard: { writeText: async () => {} } },
    confirm: () => true,
    setTimeout,
    clearTimeout,
  };
  Function(...Object.keys(sandbox), source)(...Object.values(sandbox));
  const settle = async () => { for (let i = 0; i < 6; i++) await flush(); };
  return { byId, requests, settle, getAuthed: () => authed };
}

test('full app.js boots unauthenticated, redeems pairing code, enters workspace, switches tabs, refreshes, and logs out', async () => {
  const h = createFullAppHarness({ initialAuthed: false });
  await h.settle();
  assert.equal(h.byId.get('login').hidden, false, 'initial unauthenticated boot must show login panel');
  assert.equal(h.byId.get('content').hidden, true);

  // Trigger optional Feishu button when server has no Feishu configured -> friendly 503 message
  await h.byId.get('start-login').dispatch('click');
  await h.settle();
  assert.match(h.byId.get('notice').textContent, /未启用飞书登录/);

  // Redeem pairing code -> enters workspace without ReferenceError on removed `token`
  h.byId.get('pairing-code').value = 'zen_pair_valid';
  await h.byId.get('pairing-form').dispatch('submit');
  await h.settle();
  assert.equal(h.getAuthed(), true);
  assert.equal(h.byId.get('login').hidden, true, 'login panel must hide after pairing redeem');
  assert.equal(h.byId.get('content').hidden, false, 'workspace content must become visible');
  assert.equal(h.byId.get('identity').textContent, 'Admin Alice');
  assert.equal(h.byId.get('title').textContent, '工作文件');
  assert.equal(h.byId.get('notice').textContent, '', 'entering workspace must not emit any runtime error');

  // Switch tab to approvals
  const approvalsBtn = h.byId.get('navigation').findAll(n => n.tag === 'button' && n.textContent === '待办审批')[0];
  assert(approvalsBtn, 'approvals navigation button must render');
  await approvalsBtn.dispatch('click');
  await h.settle();
  assert.equal(h.byId.get('title').textContent, '待办审批');

  // Simulate page reload while HttpOnly cookie persists -> stays logged in
  const reloaded = createFullAppHarness({ initialAuthed: true });
  await reloaded.settle();
  assert.equal(reloaded.byId.get('login').hidden, true, 'reload with valid cookie must stay logged in');
  assert.equal(reloaded.byId.get('content').hidden, false);
  assert.equal(reloaded.byId.get('title').textContent, '工作文件');

  // Logout revokes token and returns to login panel
  await reloaded.byId.get('logout').dispatch('click');
  await reloaded.settle();
  assert.equal(reloaded.getAuthed(), false);
  assert.equal(reloaded.byId.get('login').hidden, false);
  assert.equal(reloaded.byId.get('content').hidden, true);
  assert.equal(reloaded.byId.get('notice').textContent, '已退出登录');
});
