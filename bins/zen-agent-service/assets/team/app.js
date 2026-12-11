/* Same-origin workbench. Session credentials live in HttpOnly cookies. */
(() => {
  'use strict';
  const $ = id => document.getElementById(id);
  let me = null, epoch = 0, page = 'overview', view = 0;
  const controllers = new Set();
  function el(tag, text, className) {
    const node = document.createElement(tag);
    if (text !== undefined) node.textContent = text;
    if (className) node.className = className;
    return node;
  }
  function notice(text = '', error = false) { $('notice').textContent = text; $('notice').classList.toggle('error', error); }
  function clearLogin(message = '') {
    me = null; epoch++; view++;
    for (const controller of controllers) controller.abort();
    controllers.clear(); $('content').replaceChildren(); $('content').hidden = true;
    $('navigation').replaceChildren(); $('login').hidden = false; $('device').hidden = true;
    $('user-code').textContent = ''; $('verification').removeAttribute('href');
    $('logout').hidden = true; $('identity').textContent = '尚未登录'; $('title').textContent = '欢迎回到工作台';
    $('start-login').disabled = false; notice(message);
  }
  async function request(path, options = {}, publicRequest = false) {
    const url = new URL(path, location.origin);
    if (url.origin !== location.origin || !path.startsWith('/')) throw Error('请求地址无效');
    const generation = epoch, controller = new AbortController();
    controllers.add(controller);
    const timer = setTimeout(() => controller.abort(), 120000);
    const method = (options.method || 'GET').toUpperCase();
    const headers = new Headers(options.headers);
    if (method !== 'GET' && method !== 'HEAD') headers.set('X-Zen-Requested-With', 'web');
    try {
      const response = await fetch(url, {...options, method, headers, signal:controller.signal, credentials:'same-origin', redirect:'error', cache:'no-store'});
      if (generation !== epoch) throw Error('操作已取消');
      if (response.status === 401) { if (!publicRequest) clearLogin('登录已失效，请重新登录'); throw Error('登录已失效'); }
      if (!response.ok) {
        let code = '';
        try { const body = await response.json(); if (body && typeof body.error === 'string') code = body.error; } catch (_) {}
        const byCode = {
          'team.rate_limited': '请求过于频繁，请稍后重试',
          'session.container_capacity': '团队会话容器已达并发上限，请稍后再试',
          'team.tokens.quota_exceeded': '今日 Token 配额已用尽，请联系管理员调整配额',
          'team.governance.last_enabled_admin': '不能停用或降级最后一名启用的管理员',
          'workspace.version_conflict': '文件版本冲突，请刷新后确认覆盖',
          'team.pairing.invalid_code': '配对码无效、已使用或已过期',
          'team.pairing.limit_reached': '该成员有效配对码数量已达上限',
          'session.invalid_prompt': '请输入有效的消息内容（最多 32KiB）',
          'session.unknown_model_profile': '指定的模型 Profile 不存在或未启用',
          'approval.request.conflict': '审批状态已变化，请刷新后重试',
          'approval.conflict': '审批状态已变化，请刷新后重试',
        };
        const byStatus = {400:'输入无效或状态已过期',403:'当前身份无权执行此操作',404:'资源不存在或当前不可访问',409:'版本或配额冲突，请刷新后重试',413:'文件超过大小或配额限制',429:'请求或并发已达上限，请稍后重试',503:'服务暂不可用，请联系管理员'};
        const error = Error(byCode[code] || (code ? `${byStatus[response.status] || '操作失败'}（${code}）` : (byStatus[response.status] || `操作失败（${response.status}）`)));
        error.status = response.status; error.code = code; throw error;
      }
      const value = options.consume ? await options.consume(response) : response.status === 204 ? null : await response.json();
      if (generation !== epoch) throw Error('操作已取消');
      return value;
    } finally { clearTimeout(timer); controllers.delete(controller); }
  }
  const api = (path, method = 'GET', data) => request(path, {method, ...(data === undefined ? {} : {headers:{'Content-Type':'application/json'},body:JSON.stringify(data)})});
  async function perform(button, action) {
    const generation = epoch;
    button.disabled = true; notice();
    try { await action(); } catch (error) { if (generation === epoch && error.name !== 'AbortError') notice(error.message, true); }
    finally { if (button.isConnected) button.disabled = false; }
  }
  function button(text, action, className) {
    const b = el('button', text, className); b.type = 'button';
    b.addEventListener('click', () => perform(b, action)); return b;
  }
  function field(parent, title, type = 'text', value = '') {
    const label = el('label', title), input = el('input'); input.type = type; input.value = value;
    label.append(input); parent.append(label); return input;
  }
  function select(parent, title, items) {
    const label = el('label', title), input = el('select');
    for (const [value, text] of items) { const option = el('option', text); option.value = value; input.append(option); }
    label.append(input); parent.append(label); return input;
  }
  function panel(parent, title, subtitle) {
    const node = el('section', undefined, 'panel'); node.append(el('h2', title));
    if (subtitle) node.append(el('p', subtitle, 'muted')); parent.append(node); return node;
  }
  function table(parent, headings, rows) {
    const wrap = el('div', undefined, 'table-wrap'), t = el('table'), head = el('tr');
    headings.forEach(text => head.append(el('th', text))); const thead = el('thead'); thead.append(head); t.append(thead);
    const body = el('tbody');
    for (const row of rows) { const tr = el('tr'); for (const value of row) { const td = el('td'); td.append(value instanceof Node ? value : el('span', String(value ?? '—'))); tr.append(td); } body.append(tr); }
    t.append(body); wrap.append(t); parent.append(wrap);
    if (!rows.length) parent.append(el('p', '暂无记录', 'empty'));
  }
  function pager(parent, path, render, key = 'items') {
    let cursor = null;
    const host = el('div'); parent.append(host);
    const more = button('下一页', () => load(cursor)); parent.append(more);
    async function load(next) {
      const data = await api(`${path}${path.includes('?') ? '&' : '?'}limit=50${next ? `&cursor=${encodeURIComponent(next)}` : ''}`);
      if (!host.isConnected) return;
      host.replaceChildren(); render(host, data[key]); cursor = data.next_cursor; more.hidden = !cursor;
    }
    return load(null);
  }
  function form(parent, submitText, setup, submit) {
    const f = el('form'), values = setup(f), b = el('button', submitText, 'primary'); b.type = 'submit'; f.append(b);
    f.addEventListener('submit', event => { event.preventDefault(); perform(b, () => submit(values)); }); parent.append(f); return f;
  }
  function textarea(parent, title, placeholder = '') {
    const label = el('label', title), input = document.createElement('textarea');
    input.placeholder = placeholder; label.append(input); parent.append(label); return input;
  }
  function navigation() {
    const tabs = [['overview','工作文件'],['approvals','待办审批'],['devices','我的设备']];
    if (me.org_role === 'admin') tabs.push(['members','成员与项目'],['quotas','用量与配额'],['policy','策略与审计']);
    $('navigation').replaceChildren(...tabs.map(([id, name]) => { const b = button(name, () => show(id)); b.setAttribute('aria-current', page === id ? 'page' : 'false'); return b; }));
  }
  async function show(id) {
    if (!me) return;
    page = id; const current = ++view, generation = epoch; navigation(); notice();
    const root = el('div'); $('content').replaceChildren(root);
    $('title').textContent = ({overview:'工作文件',approvals:'待办审批',devices:'我的设备',members:'成员与项目',quotas:'用量与配额',policy:'策略与审计'})[id];
    try {
      if (id === 'overview') await workspaces(root);
      else if (id === 'approvals') await approvalsInbox(root);
      else if (id === 'devices') await myDevices(root);
      else if (id === 'members') await members(root);
      else if (id === 'quotas') await quotas(root);
      else if (id === 'policy') await policy(root);
    } catch (error) { if (current === view && generation === epoch && error.name !== 'AbortError') notice(error.message, true); }
  }
  async function myDevices(root) {
    const p = panel(root, '我的已登录设备', '可随时单独吊销丢失或不再使用的 Web / CLI / App 设备令牌，不影响其他设备。');
    const host = el('div'); p.append(button('刷新设备', load), host);
    async function load() {
      const data = await api('/api/v1/me/tokens'); if (!host.isConnected) return;
      host.replaceChildren();
      table(host, ['设备标识','类型','备注','最近活跃','过期时间','状态','操作'], data.items.map(t => {
        const active = !t.revoked_at && t.expires_at * 1000 > Date.now();
        const st = t.revoked_at ? '已吊销' : (active ? '有效' : '已过期');
        return [
          el('span', t.token_id, 'mono'), t.device_kind, t.label || '—',
          t.last_used_at ? new Date(t.last_used_at * 1000).toLocaleString() : '—',
          new Date(t.expires_at * 1000).toLocaleString(),
          el('span', st, 'badge'),
          active ? button('吊销此设备', async () => {
            if (!confirm(`吊销设备“${t.label || t.token_id}”？`)) return;
            await api(`/api/v1/me/tokens/${encodeURIComponent(t.token_id)}`, 'DELETE');
            await load(); notice('设备令牌已吊销');
          }, 'danger') : '—'
        ];
      }));
    }
    await load();
  }
  function renderApprovalActions(box, item, afterDecide) {
    const actions = el('div', undefined, 'actions');
    const decide = async (decision, scope) => {
      await api(`/api/v1/sessions/${encodeURIComponent(item.session_id)}/approvals/${encodeURIComponent(item.request_id)}/decide`, 'POST', { decision, ...(scope ? { scope } : {}), expected_updated_at: item.updated_at });
      notice(decision === 'approve' ? '已批准，任务将继续执行' : '已拒绝审批');
      await afterDecide();
    };
    if (item.can_approve && item.legal_scopes.includes('once')) actions.append(button('单次批准', () => decide('approve', 'once'), 'primary'));
    if (item.can_approve && item.legal_scopes.includes('session')) actions.append(button('本会话批准', () => decide('approve', 'session')));
    if (item.can_deny) actions.append(button('拒绝', () => decide('deny'), 'danger'));
    if (!item.can_approve && item.approver_route === 'project_maintainer') box.append(el('p', '等待项目 Maintainer 审批；本人可选择拒绝取消。', 'muted'));
    box.append(actions);
  }
  async function approvalsInbox(root) {
    const p = panel(root, '待办审批', '包含本人等待确认的操作，以及您作为项目 Maintainer 需复核的跨成员请求。');
    const host = el('div'); p.append(button('刷新待办', loadInbox), host);
    async function loadInbox() {
      const data = await api('/api/v1/approvals/pending'); if (!host.isConnected) return;
      host.replaceChildren();
      if (!data.items.length) { host.append(el('p', '当前没有待处理的审批请求', 'empty')); return; }
      for (const item of data.items) {
        const card = el('div', undefined, 'approval-card');
        card.append(el('strong', `${item.tool_name} · ${item.safe_action}`), el('p', `风险：${item.risk_classes.join(', ')} · 路由：${item.approver_route} · 会话：${item.session_id.slice(0, 8)} · 过期：${new Date(item.expires_at).toLocaleString()}`, 'muted'));
        renderApprovalActions(card, item, loadInbox); host.append(card);
      }
    }
    await loadInbox();
  }
  async function workspaces(root) {
    const p=panel(root,'我的 Workspace','文件按本人保存；无需绑定 Git 仓库即可工作。'), detail=el('div');
    let selected=null;
    await pager(p,'/api/v1/workspaces',(area,items) => {
      selected=select(area,'选择 Workspace',items.map(w => [w.workspace_id,`${w.name}${w.is_default ? ' · 默认' : ''}`]));
      const open=() => { const ws=items.find(w => w.workspace_id===selected.value); return ws ? workspaceFiles(detail,ws) : Promise.resolve(); };
      area.append(button('打开 Workspace',open,'primary'));
      // Keep the default choice visible without fetching any other user's workspace.
      const first=items.find(w => w.is_default) || items[0]; if(first) selected.value=first.workspace_id;
    });
    const create=panel(root,'新建 Workspace','项目可选；关联项目需本人仍在该项目中。管理员身份不会扩大私人文件权限。');
    const projects=el('div'); create.append(projects); let project=null; root.append(detail);
    await pager(projects,'/api/v1/team/projects',(area,items) => { project=select(area,'关联项目（可选）',[['','无项目'],...items.map(x => [x.project_id,x.name])]); });
    form(create,'创建',f => ({name:field(f,'Workspace 名称')}),async values => {
      const ws=await api('/api/v1/workspaces','POST',{name:values.name.value,project_id:project?.value || null});
      if (!detail.isConnected) return; await workspaceFiles(detail,ws); notice('Workspace 已创建；刷新页面可在列表中选择');
    });
    root.append(detail);
    const artifact=panel(root,'下载已交付 Artifact','输入已有交付记录中的 Artifact ID。保存到 Workspace、分享至项目仍在原客户端操作，并遵循原审批流程。');
    form(artifact,'下载 Artifact',f => ({id:field(f,'Artifact ID')}),async values => {
      const id=values.id.value.trim(); if(!id || id.length>256) throw Error('请输入有效的 Artifact ID');
      await download(`/api/v1/artifacts/${encodeURIComponent(id)}/content`,'artifact.bin');
    });
  }
  async function workspaceFiles(host, ws) {
    host.replaceChildren(); const root=el('div'); host.append(root);
    const base=`/api/v1/workspaces/${encodeURIComponent(ws.workspace_id)}`, p=panel(root,ws.name,'当前文件与固定历史版本。删除为软删除，不会从已有会话输入中移除引用。');
    const filesArea=el('div'), history=el('div'), picked=el('div'), inputs=new Map();
    let current=[], target, versionNote, conflict=false;
    const uploadPanel=panel(root,'上传文件','支持拖拽或点击选择文件。更新使用当前版本号；冲突时保留已选择的文件，需再次确认后提交。单文件最多 100MiB，实际配额由服务端校验。');
    const uploadForm=el('form'); uploadPanel.append(uploadForm);
    const dropZone=el('div','将文件拖拽到此处，或使用下方文件选择器','drop-zone'); uploadForm.append(dropZone);
    target=select(uploadForm,'上传目标',[['','新文件']]);
    const logical=field(uploadForm,'逻辑路径（例如 input/notes.txt）'), file=field(uploadForm,'选择文件','file'); file.required=true; logical.required=true;
    let droppedFile=null;
    dropZone.addEventListener('dragover',event => { event.preventDefault(); dropZone.classList?.add('dragging'); });
    dropZone.addEventListener('dragleave',() => { dropZone.classList?.remove('dragging'); });
    dropZone.addEventListener('drop',event => {
      event.preventDefault(); dropZone.classList?.remove('dragging');
      const f=event.dataTransfer?.files?.[0];
      if (f) { droppedFile=f; file.required=false; if (!target.value && !logical.value) logical.value=f.name; dropZone.textContent=`已拖入：${f.name}（${f.size} 字节）`; }
    });
    versionNote=el('p','','mono'); uploadForm.append(versionNote);
    function updateTarget() { const item=current.find(x => x.file_id===target.value); if(item) logical.value=item.logical_path; versionNote.textContent=item ? `更新依据 / v${item.version}` : '新建文件 / 无预期版本'; logical.readOnly=!!item; }
    target.addEventListener('change',updateTarget);
    file.addEventListener('change',() => { droppedFile=null; if (!target.value && !logical.value && file.files[0]) logical.value=file.files[0].name; });
    const upload=el('button','上传','primary'); upload.type='submit'; uploadForm.append(upload);
    uploadForm.addEventListener('submit',event => { event.preventDefault(); perform(upload,async () => {
      const data=file.files?.[0] || droppedFile; if(!data) throw Error('请选择文件'); if(data.size>100*1024*1024) throw Error('单文件不能超过 100MiB');
      if(conflict && !confirm('当前版本已经刷新。确认使用新版本号更新此文件？')) return;
      const item=current.find(x => x.file_id===target.value), q=new URLSearchParams({logical_path:logical.value}); if(item) q.set('expected_version',String(item.version));
      try {
        // A File body lets the browser generate Content-Length; never set the forbidden header.
        await request(`${base}/files?${q}`,{method:'POST',body:data}); if(!root.isConnected) return;
        file.value=''; droppedFile=null; dropZone.textContent='将文件拖拽到此处，或使用下方文件选择器'; conflict=false; await refreshFiles(); notice('文件已上传');
      } catch(error) {
        if(error.status===409 && root.isConnected) { conflict=true; await refreshFiles(); notice('版本冲突：已保留待上传文件并刷新版本。请核对目标后再次点击上传并确认。',true); }
        else throw error;
      }
    }); });
    function renderInputs() {
      picked.replaceChildren(); table(picked,['文件 / 固定版本','容器内目标路径','操作'],[...inputs.values()].map(item => {
        const wrap=el('div'), input=field(wrap,'目标路径','text',item.target_path); input.addEventListener('input',() => {item.target_path=input.value;});
        return [`${item.logical_path} · v${item.version}`,wrap,button('移除',() => { inputs.delete(item.file_id); renderInputs(); })];
      }));
    }
    function choose(item) { inputs.set(item.file_id,{...item,target_path:item.logical_path}); renderInputs(); notice(`已选择 ${item.logical_path} 的固定 v${item.version}`); }
    async function versions(item) {
      history.replaceChildren(); const h=panel(history,`${item.logical_path} · 历史版本`,'只展示当前本人可访问的版本元数据。旧版本创建时间可能未记录。');
      await pager(h,`${base}/files/${encodeURIComponent(item.file_id)}/versions`,(area,items) => table(area,['版本','大小 / 字节','SHA256','创建时间','操作'],items.map(v => {
        const actions=el('div'); actions.append(button('下载',() => download(`${base}/files/${encodeURIComponent(v.file_id)}/versions/${v.version}/content`,v.logical_path.split('/').pop())),button('作为输入',() => choose(v)));
        return [`v${v.version}`,v.size,el('span',v.sha256,'mono'),v.created_at == null ? '未记录' : new Date(v.created_at*1000).toLocaleString(),actions];
      })));
    }
    async function refreshFiles() {
      const result=await api(`${base}/files`); if(!root.isConnected) return; current=result;
      const previous=target.value; target.replaceChildren(); for(const [value,text] of [['','新文件'],...current.map(x => [x.file_id,`${x.logical_path} · v${x.version}`])]) { const option=el('option',text); option.value=value; target.append(option); }
      target.value=current.some(x => x.file_id===previous) ? previous : ''; updateTarget();
      filesArea.replaceChildren(); table(filesArea,['逻辑路径','当前版本','大小 / 字节','操作'],current.map(item => {
        const actions=el('div'); actions.append(button('历史版本',() => versions(item)),button('下载',() => download(`${base}/files/${encodeURIComponent(item.file_id)}/versions/${item.version}/content`,item.logical_path.split('/').pop())),button('作为输入',() => choose(item)),button('软删除',async () => {
          if(!confirm(`软删除“${item.logical_path}”？`)) return; await api(`${base}/files/${encodeURIComponent(item.file_id)}`,'DELETE'); await refreshFiles(); history.replaceChildren(); notice('已软删除');
        },'danger')); return [item.logical_path,`v${item.version}`,item.size,actions];
      }));
    }
    p.append(button('刷新文件列表',refreshFiles),filesArea); root.append(history);
    const sessionsArea=el('div'), activeSession=el('div'), sessionsPanel=panel(root,'本 Workspace 会话','查看并进入已有会话，在线发送消息、审批工具执行与保存产物。');
    let sessionCursor=null, nextSessionCursor=null, closeActiveSession=null;
    const moreSessions=button('下一页',() => refreshSessions(nextSessionCursor)); moreSessions.hidden=true;
    sessionsPanel.append(button('刷新会话',() => refreshSessions(null)),sessionsArea,moreSessions); root.append(sessionsPanel,activeSession);
    async function openSession(sid) {
      if (closeActiveSession) { closeActiveSession(); closeActiveSession=null; }
      activeSession.replaceChildren();
      const sPanel=panel(activeSession,`会话 · ${sid.slice(0,8)}`,'支持 SSE 实时流式同步与断线轮询回退、停止生成、审批工具执行与产物保存。');
      const headerRow=el('div',undefined,'actions'), approvalsBox=el('div'), msgBox=el('div'), tasksBox=el('div'), artifactsBox=el('div');
      const interactionBox=el('div'), todoBox=el('div'), researchBox=el('div');
      const sessionPath=`/api/v1/sessions/${encodeURIComponent(sid)}`;
      const interactionPath=`${sessionPath}/interactions`, researchPath=`${sessionPath}/web-research-grant`;
      let interaction=null, renderedInteraction=null, supportsInteractions=false, planMode=false;
      let timer=null, activeGen=epoch, posting=false, pollActive=false, detailRequest=null, retryPrompt=null, sse=null;
      let todoRevision=0, detailRefreshPending=false;
      const artifactControls=new Map(); let artifactSignature=null;
      function appendInlineMd(parent, line) {
        const parts = String(line).split(/(`[^`]+`|\*\*[^*]+\*\*)/g);
        for (const part of parts) {
          if (!part) continue;
          if (part.startsWith('`') && part.endsWith('`') && part.length > 2) parent.append(el('code', part.slice(1, -1), 'inline-code'));
          else if (part.startsWith('**') && part.endsWith('**') && part.length > 4) parent.append(el('strong', part.slice(2, -2)));
          else parent.append(el('span', part));
        }
      }
      function renderSafeMarkdown(text) {
        const wrap = el('div', undefined, 'md-body');
        const lines = String(text ?? '').split('\n');
        let inCode = false, codeLang = '', codeLines = [], listEl = null;
        const flushList = () => { if (listEl) { wrap.append(listEl); listEl = null; } };
        for (const line of lines) {
          if (line.startsWith('```')) {
            flushList();
            if (!inCode) { inCode = true; codeLang = line.slice(3).trim(); codeLines = []; }
            else {
              const codeWrap = el('div', undefined, 'code-block'), codeText = codeLines.join('\n');
              const bar = el('div', undefined, 'code-bar');
              bar.append(el('span', codeLang || 'code', 'mono'));
              if (typeof navigator !== 'undefined' && navigator.clipboard) {
                bar.append(button('复制', async () => { await navigator.clipboard.writeText(codeText); notice('代码已复制'); }));
              }
              codeWrap.append(bar, el('pre', codeText)); wrap.append(codeWrap);
              inCode = false; codeLang = ''; codeLines = [];
            }
            continue;
          }
          if (inCode) { codeLines.push(line); continue; }
          if (/^#{1,3}\s+/.test(line)) {
            flushList();
            const level = Math.min(3, line.match(/^#+/)[0].length);
            wrap.append(el(`h${level + 2}`, line.replace(/^#+\s+/, '')));
          } else if (/^\s*[-*]\s+/.test(line)) {
            if (!listEl) listEl = el('ul', undefined, 'md-list');
            const li = el('li'); appendInlineMd(li, line.replace(/^\s*[-*]\s+/, '')); listEl.append(li);
          } else if (!line.trim()) {
            flushList();
          } else {
            flushList();
            const pNode = el('p'); appendInlineMd(pNode, line); wrap.append(pNode);
          }
        }
        flushList();
        if (inCode && codeLines.length) wrap.append(el('pre', codeLines.join('\n')));
        return wrap;
      }
      function closeSse() { clearTimeout(timer); if (sse) { try { sse.close(); } catch (_) {} sse = null; } }
      closeActiveSession = closeSse;
      function ensureSse() {
        if (sse || typeof EventSource !== 'function' || !sPanel.isConnected || activeGen !== epoch) return;
        try {
          sse = new EventSource(`/api/v1/sessions/${encodeURIComponent(sid)}/events`);
          const refreshOnEvent = () => {
            if (!sPanel.isConnected || activeGen !== epoch) { closeSse(); return; }
            if (detailRequest) detailRefreshPending=true;
            else refreshDetail().catch(() => {});
          };
          sse.addEventListener('runtime_event', refreshOnEvent);
          sse.addEventListener('open', refreshOnEvent);
          sse.onerror = () => { if (!sPanel.isConnected || activeGen !== epoch) closeSse(); };
        } catch (_) { closeSse(); }
      }
      function scheduleRefresh() {
        clearTimeout(timer);
        if (!sPanel.isConnected || activeGen !== epoch) { closeSse(); return; }
        if (posting || pollActive) {
          ensureSse();
          timer=setTimeout(() => refreshDetail().catch(error => { if (sPanel.isConnected && activeGen===epoch) notice(error.message,true); }),2500);
        }
      }
      async function refreshDetail() {
        clearTimeout(timer);
        if (!sPanel.isConnected || activeGen !== epoch) { closeSse(); return; }
        if (detailRequest) return detailRequest;
        detailRequest=loadDetail();
        try { await detailRequest; } finally {
          detailRequest=null;
          if (detailRefreshPending) {
            detailRefreshPending=false;
            refreshDetail().catch(() => {});
          } else scheduleRefresh();
        }
      }
      function renderExecutionTodo(todo) {
        if (!Number.isSafeInteger(todo?.revision) || todo.revision<=todoRevision || !Array.isArray(todo.items)) return;
        todoRevision=todo.revision;
        todoBox.replaceChildren(el('h3','执行清单'));
        if (!todo.items.length) { todoBox.append(el('p','执行清单为空','muted')); return; }
        const list=el('ul');
        const statuses={pending:'待办',in_progress:'进行中',completed:'已完成'};
        for (const item of todo.items) list.append(el('li',`${statuses[item.status]} · ${item.text}`));
        todoBox.append(list);
      }
      function renderResearchGrant(grant) {
        researchBox.replaceChildren();
        if (!grant) return;
        const labels={active:'有效', revoked:'已撤销', expired:'已过期', exhausted:'额度用尽'};
        researchBox.append(el('p',`网页研究授权 · ${labels[grant.status] || grant.status} · credit ${grant.credits_used}/${grant.credit_cap} · 调用 ${grant.calls_used}/${grant.call_cap} · 到期 ${new Date(grant.expires_at).toLocaleString()}`));
        if (grant.status==='active') {
          researchBox.append(button('撤销网页研究授权',async () => {
            try {
              await api(researchPath,'DELETE',{grant_id:grant.grant_id,authorization_revision:grant.authorization_revision});
            } finally { await refreshDetail(); }
          },'danger'));
        }
      }
      function renderInteraction(pending) {
        interaction=pending;
        const signature=pending && `${pending.interaction_id}:${pending.revision}`;
        if (renderedInteraction===signature) return;
        renderedInteraction=signature;
        interactionBox.replaceChildren();
        if (!pending) return;
        const card=el('div',undefined,'approval-card');
        const decide=async decision => {
          try {
            await api(`${interactionPath}/${encodeURIComponent(pending.interaction_id)}/resolve`,'POST',{
              expected_revision:pending.revision, decision,
            });
          } finally {
            if (detailRequest) await detailRequest.catch(() => {});
            await refreshDetail();
          }
        };
        if (pending.kind==='plan_review') {
          const {plan_id,plan_revision,digest,markdown}=pending.payload;
          const version={plan_id,plan_revision,digest};
          card.append(el('strong',`审阅计划 · 修订 ${plan_revision}`),renderSafeMarkdown(markdown));
          const actions=el('div',undefined,'actions');
          actions.append(
            button('批准计划',() => decide({kind:'approve_plan',...version}),'primary'),
            button('取消审阅',() => decide({kind:'cancel_interaction'})),
          );
          card.append(actions);
          form(card,'退回修改',f => ({feedback:textarea(f,'修改意见','')}),values => {
            const feedback=values.feedback.value.trim();
            if (!feedback) throw Error('请输入修改意见');
            return decide({kind:'return_plan',...version,feedback});
          });
          interactionBox.append(card);
          return;
        }
        if (pending.kind!=='question') return;
        const question=pending.payload;
        card.append(el('strong',question.question));
        const options=question.options ?? [];
        const actions=el('div',undefined,'actions');
        for (const option of options) actions.append(button(option.label,() => decide({kind:'choose_option',option_id:option.id}),'primary'));
        actions.append(button('取消问询',() => decide({kind:'cancel_interaction'})));
        card.append(actions);
        if (!options.length || question.allow_free_text) {
          form(card,'发送回答',f => ({answer:textarea(f,'回答','')}),values => {
            const text=values.answer.value.trim();
            if (!text) throw Error('请输入回答');
            return decide({kind:'answer_text',text});
          });
        }
        interactionBox.append(card);
      }
      async function loadDetail() {
        const d=await api(sessionPath);
        if (!sPanel.isConnected || activeGen !== epoch) return;
        renderExecutionTodo(d.execution_todo);
        renderResearchGrant(d.web_research_grant);
        try {
          const pending=await api(`${interactionPath}/pending`);
          if (!sPanel.isConnected || activeGen !== epoch) return;
          supportsInteractions=Object.hasOwn(pending ?? {}, 'interaction');
          renderInteraction(pending?.interaction ?? null);
        } catch (error) {
          if (error.status!==404 && error.status!==501) throw error;
          supportsInteractions=false;
        }
        planMode=d.plan_mode===true;
        planToggle.hidden=!Object.hasOwn(d,'plan_mode');
        planToggle.textContent=planMode ? '退出规划模式' : '进入规划模式';
        planToggle.disabled=interaction?.kind==='plan_review';
        approvalsBox.replaceChildren();
        for (const req of d.pending_approvals) {
          const card=el('div',undefined,'approval-card');
          card.append(el('strong',`${req.tool_name} · ${req.safe_action}`),el('p',`风险：${req.risk_classes.join(', ')} · 过期：${new Date(req.expires_at).toLocaleString()}`,'muted'));
          renderApprovalActions(card,req,async () => { await refreshDetail(); await refreshSessions(); });
          approvalsBox.append(card);
        }
        msgBox.replaceChildren(); const list=el('div',undefined,'msg-list');
        if (!d.messages.length) msgBox.append(el('p','暂无对话消息，可在下方输入首条指令。','empty'));
        else {
          for (const m of d.messages) {
            const box=el('div',undefined,`msg msg-${m.role}`), head=el('div',undefined,'msg-head');
            head.append(el('span',({user:'我',assistant:'助手',tool:'工具'})[m.role] || m.role),el('span',new Date(m.recorded_at).toLocaleTimeString()));
            if (m.role === 'tool') {
              const details = el('details', undefined, 'tool-card');
              details.append(el('summary', `工具输出 · ${m.source_event_type || 'tool'}（点击展开）`), el('pre', m.text));
              box.append(head, details);
            } else if (m.role === 'assistant') {
              box.append(head, renderSafeMarkdown(m.text));
            } else {
              box.append(head, el('pre', m.text));
            }
            list.append(box);
          }
          msgBox.append(list); list.scrollTop=list.scrollHeight;
        }
        tasksBox.replaceChildren();
        table(tasksBox,['任务指令','状态','更新时间'],d.tasks.map(t => [t.input_text,el('span',t.lifecycle_state,'badge'),new Date(t.updated_at).toLocaleString()]));
        const signature=JSON.stringify(d.artifacts);
        if (signature !== artifactSignature) {
          artifactSignature=signature;
          artifactsBox.replaceChildren();
          table(artifactsBox,['Artifact ID','大小 / 字节','保存路径与操作'],d.artifacts.map(a => {
            let wrap=artifactControls.get(a.artifact_id);
            if (!wrap) {
              wrap=el('div',undefined,'row'); const pathInput=field(wrap,'保存逻辑路径','text',`outputs/${a.artifact_id.slice(0,8)}.bin`);
              wrap.append(button('下载',() => download(`/api/v1/artifacts/${encodeURIComponent(a.artifact_id)}/content`,`${a.artifact_id.slice(0,8)}.bin`)),
                button('保存回 Workspace',async () => {
                  const targetPath=pathInput.value.trim(); if (!targetPath) throw Error('请输入保存路径');
                  try {
                    await api(`/api/v1/sessions/${encodeURIComponent(sid)}/artifacts/${encodeURIComponent(a.artifact_id)}/save`,'POST',{logical_path:targetPath});
                  } catch (error) {
                    const existing=current.find(f => f.logical_path===targetPath);
                    if (error.status===409 && existing && confirm(`文件“${targetPath}”已存在（v${existing.version}）。确认覆盖为下一版本？`)) {
                      await api(`/api/v1/sessions/${encodeURIComponent(sid)}/artifacts/${encodeURIComponent(a.artifact_id)}/save`,'POST',{logical_path:targetPath,expected_version:existing.version});
                    } else throw error;
                  }
                  await refreshFiles(); notice(`已保存至 Workspace：${targetPath}`);
                },'primary'));
              artifactControls.set(a.artifact_id,wrap);
            }
            return [el('span',a.artifact_id,'mono'),a.size,wrap];
          }));
        }
        pollActive=d.tasks.some(t => ['QUEUED','PLANNED','EXECUTING','WAITING_TOOL','WAITING_APPROVAL','WAITING_INTERACTION'].includes(t.lifecycle_state));
      }
      const planToggle=button('进入规划模式',async () => {
        await api(`/api/v1/sessions/${encodeURIComponent(sid)}/plan-mode`,'POST',{enabled:!planMode});
        await refreshDetail();
      });
      planToggle.hidden=true;
      headerRow.append(
        button('刷新对话',refreshDetail),
        planToggle,
        button('停止生成',async () => {
          const res = await api(`/api/v1/sessions/${encodeURIComponent(sid)}/cancel`, 'POST');
          notice(res.cancelled ? '已请求停止当前任务' : '当前没有可停止的运行中任务');
          await refreshDetail(); await refreshSessions();
        },'danger'),
        el('span',`Session ID: ${sid}`,'mono')
      );
      sPanel.append(headerRow,interactionBox,todoBox,researchBox,el('h3','待决审批'),approvalsBox,el('h3','对话记录'),msgBox);
      form(sPanel,'发送消息',f => ({prompt:textarea(f,'输入指令或消息','向助手发送工作指令…')}),async values => {
        const text=values.prompt.value.trim(); if (!text) throw Error('请输入消息内容');
        if (interaction) throw Error('请先处理当前交互');
        if (retryPrompt?.text !== text) retryPrompt={text,turn_id:crypto.randomUUID()};
        posting=true; refreshDetail().catch(() => {});
        try {
          const useAsync = typeof EventSource === 'function';
          const reply=await api(`/api/v1/sessions/${encodeURIComponent(sid)}/prompts`,'POST',{prompt_text:text,turn_id:retryPrompt.turn_id,...(useAsync ? {async_mode:true} : {}),...(supportsInteractions ? {interaction_capabilities:['QUESTION','PLAN_REVIEW']} : {})});
          retryPrompt=null;
          if (!sPanel.isConnected || activeGen!==epoch) return; values.prompt.value='';
          notice(reply.accepted ? '消息已受理，正在实时同步输出…' : (reply.approval_request_id ? '任务已暂停等待审批，请核对上方审批卡片' : '消息已处理完成'));
        } catch(error) {
          pollActive=true;
          if (error.status===409 && retryPrompt) {
            const existing=await api(`/api/v1/sessions/${encodeURIComponent(sid)}`).catch(() => null);
            if (existing?.tasks.some(t => t.turn_id===retryPrompt.turn_id && t.input_text===text)) {
              retryPrompt=null;
              if (sPanel.isConnected && activeGen===epoch) { values.prompt.value=''; notice('此消息已受理，正在同步最新任务状态。'); }
              return;
            }
          }
          if (sPanel.isConnected && activeGen===epoch) notice('请求未确认完成，正在同步最新状态；任务可能仍在执行，请核对状态后再重试。',true);
          throw error;
        } finally {
          posting=false;
          // Finish any pre-submit read before requesting the latest server state.
          if (detailRequest) await detailRequest.catch(() => {});
          if (sPanel.isConnected && activeGen===epoch) {
            pollActive=true;
            await refreshDetail().catch(() => { if (sPanel.isConnected && activeGen===epoch) notice('状态刷新失败，将自动重试。',true); });
            if (sPanel.isConnected && activeGen===epoch) await refreshSessions();
          }
        }
      });
      sPanel.append(el('h3','任务与执行状态'),tasksBox,el('h3','本会话产物（Artifacts）'),artifactsBox);
      ensureSse();
      await refreshDetail();
    }
    async function refreshSessions(cursor=sessionCursor) {
      const data=await api(`/api/v1/sessions?workspace_id=${encodeURIComponent(ws.workspace_id)}&limit=50${cursor ? `&cursor=${encodeURIComponent(cursor)}` : ''}`);
      if (!root.isConnected) return; sessionsArea.replaceChildren();
      sessionCursor=cursor; nextSessionCursor=data.next_cursor; moreSessions.hidden=!nextSessionCursor;
      table(sessionsArea,['会话摘要 / ID','状态','待决审批','更新时间','操作'],data.items.map(s => [
        el('span',s.title_summary || s.session_id.slice(0,8),s.title_summary ? '' : 'mono'),
        el('span',s.latest_task_state || s.lifecycle_state,'badge'),
        s.pending_approval_count ? el('span',`${s.pending_approval_count} 条待批`,'badge') : '0',
        new Date(s.updated_at).toLocaleString(),
        button('打开对话',() => openSession(s.session_id),'primary')
      ]));
    }
    const session=panel(root,'用固定输入创建 Session','输入版本固定后不会随新上传变化。创建成功后可直接在上方会话面板对话与审批。'); session.append(picked); renderInputs();
    session.append(button('创建 Session',async () => {
      const selected=[...inputs.values()].map(item => ({kind:'workspace_file',file_id:item.file_id,version:item.version,target_path:item.target_path}));
      const result=await api(`${base}/sessions`,'POST',{inputs:selected}); if(!root.isConnected) return;
      await refreshSessions(null); await openSession(result.session_id); notice(`Session ${result.session_id.slice(0,8)} 已就绪`);
    },'primary'));
    const repo=panel(root,'可选仓库','凭据登记及绑定继续使用既有主机命令 / session repository CLI；此处只读。');
    // File access remains usable even when optional repository configuration is unavailable.
    await refreshFiles(); await refreshSessions();
    try { const binding=await api(`${base}/repository`); if(!root.isConnected) return;
      if(!binding) repo.append(el('p','未绑定，可直接处理文件','empty'));
      else table(repo,['远端','Ref','绑定版本','发布'],[[binding.remote_url,binding.default_ref,binding.binding_version,binding.publish_enabled ? '启用（遵循审批）' : '停用']]);
    } catch(error) { if(root.isConnected) repo.append(el('p',error.message,'muted')); }
  }
  async function members(root) {
    const usersPanel = panel(root, '团队成员', '新增成员默认为 Member。管理员可签发配对码、升降组织角色、单独吊销设备令牌或停用成员。');
    const pairingBox = el('div');
    form(usersPanel, '创建成员', f => ({name:field(f,'显示名称')}), async v => { await api('/api/v1/team/users','POST',{display_name:v.name.value}); await show('members'); });
    await pager(usersPanel, '/api/v1/team/users', (host, items) => table(host,['姓名 / ID','角色','状态','操作'],items.map(user => {
      const name = el('div', user.display_name); name.append(el('div',user.user_id,'mono'));
      const ops = el('div', undefined, 'actions');
      if (user.enabled) ops.append(button('配对码', () => userPairings(pairingBox, user)));
      ops.append(button('设备令牌', () => adminUserTokens(pairingBox, user)));
      const nextRole = user.org_role === 'admin' ? 'member' : 'admin';
      ops.append(button(nextRole === 'admin' ? '升为 Admin' : '降为 Member', async () => {
        if (!confirm(`将“${user.display_name}”角色调整为 ${nextRole}？`)) return;
        await api(`/api/v1/team/users/${user.user_id}`,'PATCH',{org_role:nextRole});
        await show('members'); notice('组织角色已更新');
      }));
      ops.append(button(user.enabled ? '停用' : '启用', async () => {
        if (user.enabled && !confirm(`停用成员“${user.display_name}”？现有授权与未用配对码将被撤销。`)) return;
        const result = await api(`/api/v1/team/users/${user.user_id}`,'PATCH',{enabled:!user.enabled});
        await show('members'); notice(result.stops_pending ? '已更新，停止可能仍在处理' : '成员状态已更新');
      },user.enabled ? 'danger' : ''));
      return [name,user.org_role,user.enabled ? '启用' : '停用',ops];
    })));
    usersPanel.append(pairingBox);
    const projects = panel(root,'项目','项目无需绑定 Git 仓库。成员可担任 Developer 或 Maintainer，可按需启停项目。');
    form(projects,'创建项目',f => ({name:field(f,'项目名称')}),async v => { await api('/api/v1/team/projects','POST',{name:v.name.value}); await show('members'); });
    const detail = el('div');
    await pager(projects,'/api/v1/team/projects',(host,items) => table(host,['项目','状态','操作'],items.map(project => {
      const ops = el('div', undefined, 'actions');
      ops.append(button('管理成员',() => projectMembers(detail,project)));
      ops.append(button(project.enabled ? '停用项目' : '启用项目', async () => {
        if (project.enabled && !confirm(`停用项目“${project.name}”？该项目下的会话权限将被回收。`)) return;
        await api(`/api/v1/team/projects/${project.project_id}`,'PATCH',{enabled:!project.enabled});
        await show('members'); notice('项目状态已更新');
      }, project.enabled ? 'danger' : ''));
      return [project.name,project.enabled ? '启用' : '停用',ops];
    })));
    root.append(detail);
  }
  async function adminUserTokens(host, user) {
    host.replaceChildren();
    const p = panel(host, `设备令牌 · ${user.display_name}`, '按单个设备精确吊销，仅展示哈希前 16 位标识。');
    const listHost = el('div'); p.append(listHost);
    async function render() {
      const data = await api(`/api/v1/team/users/${user.user_id}/tokens`); if (!listHost.isConnected) return;
      listHost.replaceChildren();
      table(listHost, ['设备标识','类型','备注','最近活跃','状态','操作'], data.items.map(t => {
        const active = !t.revoked_at && t.expires_at * 1000 > Date.now();
        const st = t.revoked_at ? '已吊销' : (active ? '有效' : '已过期');
        return [
          el('span', t.token_id, 'mono'), t.device_kind, t.label || '—',
          t.last_used_at ? new Date(t.last_used_at * 1000).toLocaleString() : '—',
          el('span', st, 'badge'),
          active ? button('吊销', async () => {
            if (!confirm(`吊销“${user.display_name}”的设备 ${t.label || t.token_id}？`)) return;
            await api(`/api/v1/team/users/${user.user_id}/tokens/${encodeURIComponent(t.token_id)}`, 'DELETE');
            await render(); notice('设备令牌已吊销');
          }, 'danger') : '—'
        ];
      }));
    }
    await render();
  }
  async function projectMembers(host, project) {
    host.replaceChildren(); const p = panel(host,project.name,'添加成员或调整角色；移除将撤销该项目授权。');
    const pick = el('div'); p.append(pick); let chosen = null;
    await pager(pick,'/api/v1/team/users',(area,users) => { chosen = select(area,'选择团队成员',users.filter(u => u.enabled).map(u => [u.user_id,u.display_name])); });
    const role = select(p,'项目角色',[['developer','Developer'],['maintainer','Maintainer']]);
    p.append(button('添加 / 更新角色',async () => { if (!chosen?.value) throw Error('请选择成员'); const r = await api(`/api/v1/team/projects/${project.project_id}/members/${chosen.value}`,'PUT',{role:role.value}); await projectMembers(host,project); notice(r.stops_pending ? '已更新，停止可能仍在处理' : '成员角色已更新'); },'primary'));
    await pager(p,`/api/v1/team/projects/${project.project_id}/members`,(area,items) => table(area,['成员','角色','状态','操作'],items.map(user => [user.display_name,user.role,user.enabled ? '启用' : '停用',button('移除',async () => {
      if (!confirm(`从“${project.name}”移除“${user.display_name}”？`)) return;
      const r = await api(`/api/v1/team/projects/${project.project_id}/members/${user.user_id}`,'DELETE'); await projectMembers(host,project); notice(r.stops_pending ? '已更新，停止可能仍在处理' : '已移除项目成员');
    },'danger')])));
  }
  async function quotas(root) {
    const usagePanel = panel(root, '今日成员 Token 用量', '按 UTC 日统计实际结算与预占 Token；上游 429/5xx 失败会自动退还预占配额。');
    const usageHost = el('div'); usagePanel.append(usageHost);
    try {
      const usage = await api('/api/v1/team/usage');
      if (usageHost.isConnected) {
        table(usageHost, ['成员','UTC 日期','已结算 Token','预占中 Token','日配额上限'], usage.items.map(u => [u.display_name, u.date_utc, u.settled_tokens, u.reserved_tokens, u.daily_token_quota]));
      }
    } catch (error) { if (usageHost.isConnected) usageHost.append(el('p', error.message, 'muted')); }
    for (const [kind,title,idKey,nameKey] of [['users','用户配额','user_id','display_name'],['projects','项目配额','project_id','name']]) {
      const p = panel(root,title,'数值为原始 token / 会话数 / 字节数；实际生效上限由服务端决定。'), detail = el('div');
      await pager(p,`/api/v1/team/${kind}`,(area,items) => table(area,['对象','操作'],items.map(item => [item[nameKey],button('查看 / 修改',async () => {
        const path = `/api/v1/team/${kind}/${item[idKey]}/quotas`, data = await api(path);
        if (!detail.isConnected) return; detail.replaceChildren(); detail.append(el('h3',item[nameKey]));
        table(detail,['当前指标','值'],Object.entries(data).filter(([key]) => !key.endsWith('_id')).map(([key,value]) => [key,value]));
        const keys = kind === 'users' ? ['daily_token_quota','max_concurrent_sessions','max_storage_bytes'] : ['max_storage_bytes'];
        form(detail,'保存配额',f => Object.fromEntries(keys.map(key => { const input = field(f,key,'number',data[key]); input.min='0'; input.step='1'; input.required=true; return [key,input]; })),async inputs => {
          const patch = {};
          for (const [key,input] of Object.entries(inputs)) { const n = Number(input.value); if (!Number.isSafeInteger(n) || n < 0) throw Error('配额必须为非负安全整数'); patch[key]=n; }
          await api(path,'PATCH',patch); await show('quotas'); notice('配额已保存');
        });
      })]))); p.append(detail);
    }
  }
  async function policy(root) {
    const p = panel(root,'当前生效策略','只读。主机管理员修改原 TOML 并按正常流程重启后生效。');
    const data = await api('/api/v1/team/policy');
    p.append(el('p',`Revision / ${data.revision}`,'mono'));
    table(p,['风险等级','决定'],Object.entries(data.risk));
    table(p,['工具覆盖','风险等级','决定'],Object.entries(data.tools).map(([name,value]) => [name,value.risk_class,value.decision]));
    const audit = panel(root,'审计记录','默认最近 7 天，单次筛选最多 31 天。导出完整接收后才生成下载文件。');
    const filters = el('div',undefined,'row'); audit.append(filters);
    const from = field(filters,'起始时间（本地）','datetime-local'), to = field(filters,'结束时间（本地）','datetime-local');
    const project = field(filters,'项目 ID（可选）'), session = field(filters,'Session ID（可选）');
    let query = '', cursor = null; const results = el('div');
    const params = () => { const q = new URLSearchParams(), end=to.value ? new Date(to.value) : new Date(), start=from.value ? new Date(from.value) : new Date(end.getTime()-7*86400000); q.set('from',start.toISOString()); q.set('to',end.toISOString()); if (project.value.trim()) q.set('project_id',project.value.trim()); if (session.value.trim()) q.set('session_id',session.value.trim()); return q; };
    async function load(next) {
      const q = new URLSearchParams(query); q.set('limit','50'); if (next) q.set('cursor',next);
      const result = await api(`/api/v1/team/audit?${q}`); if (!results.isConnected) return;
      results.replaceChildren(); table(results,['时间','事件','操作者','状态','元数据'],result.events.map(event => [event.occurred_at,event.reason_code,event.actor_user_id,event.execution_status,el('pre',JSON.stringify(event,null,2))]));
      cursor=result.next_cursor; more.hidden=!cursor;
    }
    const actions=el('div',undefined,'actions'), more=button('下一页',() => load(cursor)); more.hidden=true;
    actions.append(button('查询',async () => { query=params().toString(); await load(null); },'primary'));
    for (const format of ['csv','jsonl']) actions.append(button(`导出 ${format.toUpperCase()}`,async () => { const q=params(); q.set('format',format); await download(`/api/v1/team/audit/export?${q}`,`team-audit.${format}`); notice('完整导出已接收，已发起下载'); }));
    audit.append(actions,results,more); query=params().toString(); await load(null);
  }
  async function download(path, filename) {
    const generation = epoch;
    const blob = await request(path,{consume:async response => {
      const reader = response.body.getReader(), chunks = []; let size=0;
      try { for (;;) { const {done,value}=await reader.read(); if (done) break; size+=value.byteLength; if (size>100*1024*1024) throw Error('下载超过 100MiB，缩小筛选范围后重试'); chunks.push(value); } return new Blob(chunks,{type:response.headers.get('content-type') || 'application/octet-stream'}); }
      catch (error) { chunks.length=0; await reader.cancel().catch(() => {}); throw error; }
      finally { reader.releaseLock(); }
    }});
    if (generation !== epoch) throw Error('操作已取消');
    const url=URL.createObjectURL(blob), a=el('a'); a.href=url; a.download=filename; document.body.append(a); a.click(); a.remove(); setTimeout(() => URL.revokeObjectURL(url),1000);
  }
  async function userPairings(host, user) {
    host.replaceChildren();
    const p = panel(host, `一次性配对码 · ${user.display_name}`, '明文仅在签发时展示一次，默认 10 分钟有效。');
    const issuedBox = el('div'), listHost = el('div'); p.append(issuedBox, listHost);
    form(p, '生成配对码', f => ({kind:select(f,'限定设备类型',[['','不限'],['web','Web 工作台'],['mobile','手机 App'],['cli','CLI']]), label:field(f,'默认备注','text',`${user.display_name} 设备`)}), async v => {
      const body = {label:v.label.value}; if (v.kind.value) body.device_kind = v.kind.value;
      const res = await api(`/api/v1/team/users/${user.user_id}/pairing-codes`, 'POST', body);
      issuedBox.replaceChildren(el('p', `请复制并在 ${res.expires_in} 秒内发给成员（仅显示一次）：`), el('pre', res.pairing_code, 'mono'), button('复制配对码', async () => { await navigator.clipboard.writeText(res.pairing_code); notice('配对码已复制'); }));
      await renderList();
    });
    async function renderList() {
      const data = await api(`/api/v1/team/users/${user.user_id}/pairing-codes?limit=20`); if (!listHost.isConnected) return;
      listHost.replaceChildren();
      table(listHost, ['设备类型','备注','状态','操作'], data.items.map(it => {
        const st = it.revoked_at ? '已撤销' : it.redeemed_at ? '已使用' : (it.expires_at * 1000 <= Date.now() ? '已过期' : '待兑换');
        return [it.allowed_device_kind || '不限', it.label || '—', st, st === '待兑换' ? button('撤销', async () => { await api(`/api/v1/team/pairing-codes/${it.pairing_id}`, 'DELETE'); await renderList(); notice('配对码已撤销'); }, 'danger') : '—'];
      }));
    }
    await renderList();
  }
  async function enterWorkspace(generation) {
    me = await api('/api/v1/me'); if (generation !== epoch) return;
    $('login').hidden = true; $('device').hidden = true; $('user-code').textContent = ''; $('verification').removeAttribute('href');
    $('content').hidden = false; $('logout').hidden = false; $('identity').textContent = me.display_name; await show('overview');
  }
  $('pairing-form').addEventListener('submit', event => { event.preventDefault(); return perform($('redeem-login'), async () => {
    const generation = epoch;
    await request('/auth/pairing/redeem', {method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify({pairing_code:$('pairing-code').value.trim(), device_kind:'web', label:$('pairing-label').value.trim()})}, true);
    if (generation !== epoch) return; $('pairing-code').value = ''; await enterWorkspace(generation);
  }); });
  $('start-login').addEventListener('click',() => {
    clearLogin();
    return perform($('start-login'),async () => {
    const generation=epoch;
    const login = await request('/auth/device/start', {method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify({device_kind:'web', label:'团队工作台'})}, true)
      .catch(error => { if (error.status === 503) throw Error('当前节点未启用飞书登录，请使用管理员签发的一次性配对码登录'); throw error; });
    if (generation !== epoch) return;
    const verification=new URL(login.verification_uri);
    if (verification.origin !== location.origin || verification.pathname !== '/auth/device' || verification.search || verification.hash) throw Error('设备确认地址无效');
    $('user-code').textContent=login.user_code; $('verification').href=verification.href; $('device').hidden=false;
    let interval=Math.max(1,Number(login.interval)||5); const expires=Date.now()+Number(login.expires_in)*1000;
    while (generation===epoch && Date.now()<expires) {
      await new Promise(resolve => setTimeout(resolve,interval*1000)); if (generation!==epoch) return;
      const result=await request('/auth/device/poll',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({device_secret:login.device_secret})},true);
      if (generation!==epoch) return;
      if (result.status==='slow_down') interval=Math.max(interval,Number(result.interval)||5);
      else if (result.status==='complete') { clearLogin('飞书设备登录仅签发 CLI/App Bearer 令牌；Web 工作台请使用管理员一次性配对码登录'); return; }
      else if (result.status!=='authorization_pending') throw Error('登录状态无效，请重新开始');
    }
    if (generation===epoch) throw Error('设备代码已过期，请重新开始登录');
    });
  });
  $('logout').addEventListener('click',() => perform($('logout'),async () => {
    await api('/auth/token/revoke','POST'); clearLogin('已退出登录');
  }));
  (async () => { try { await enterWorkspace(epoch); } catch (_) { clearLogin(); } })();
})();
