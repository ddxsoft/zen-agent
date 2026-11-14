/* Same-origin workbench. Credentials live only in this lexical scope. */
(() => {
  'use strict';
  const $ = id => document.getElementById(id);
  let token = null, me = null, epoch = 0, page = 'overview', view = 0;
  const controllers = new Set();
  function el(tag, text, className) {
    const node = document.createElement(tag);
    if (text !== undefined) node.textContent = text;
    if (className) node.className = className;
    return node;
  }
  function notice(text = '', error = false) { $('notice').textContent = text; $('notice').classList.toggle('error', error); }
  function clearLogin(message = '') {
    token = null; me = null; epoch++; view++;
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
    const headers = new Headers(options.headers);
    if (!publicRequest) {
      if (!token) { clearTimeout(timer); controllers.delete(controller); throw Error('请先登录'); }
      headers.set('Authorization', `Bearer ${token}`);
    }
    try {
      const response = await fetch(url, {...options, headers, signal:controller.signal, credentials:'omit', redirect:'error', cache:'no-store'});
      if (generation !== epoch) throw Error('操作已取消');
      if (response.status === 401) { clearLogin('登录已失效，请重新登录'); throw Error('登录已失效'); }
      if (!response.ok) throw Error(({400:'输入无效或状态已过期',403:'当前身份无权执行此操作',404:'资源不存在或当前不可访问',409:'版本冲突，请刷新后决定是否更新',413:'文件超过大小限制',503:'服务暂不可用，请联系管理员'})[response.status] || `操作失败（${response.status}）`);
      // Consume while cancellation and the bounded timeout are still active.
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
  function navigation() {
    const tabs = [['overview','工作概览']];
    if (me.org_role === 'admin') tabs.push(['members','成员与项目'],['quotas','用量与配额'],['policy','策略与审计']);
    $('navigation').replaceChildren(...tabs.map(([id, name]) => { const b = button(name, () => show(id)); b.setAttribute('aria-current', page === id ? 'page' : 'false'); return b; }));
  }
  async function show(id) {
    if (!me || !token) return;
    page = id; const current = ++view, generation = epoch; navigation(); notice();
    const root = el('div'); $('content').replaceChildren(root);
    $('title').textContent = ({overview:'工作概览',members:'成员与项目',quotas:'用量与配额',policy:'策略与审计'})[id];
    try {
      if (id === 'overview') {
        const p = panel(root, `你好，${me.display_name}`, '当前页面只展示此身份可访问的数据。');
        table(p, ['身份','组织角色'], [[me.display_name, me.org_role === 'admin' ? '管理员' : '成员']]);
        p.append(el('p', '工作会话继续使用 CLI、TUI、ACP 或飞书。', 'muted'));
      } else if (id === 'members') await members(root);
      else if (id === 'quotas') await quotas(root);
      else if (id === 'policy') await policy(root);
    } catch (error) { if (current === view && generation === epoch && error.name !== 'AbortError') notice(error.message, true); }
  }
  async function members(root) {
    const usersPanel = panel(root, '团队成员', '新增成员默认为 Member。飞书身份关联由主机管理员使用 team-admin link-feishu-identity 完成。');
    form(usersPanel, '创建成员', f => ({name:field(f,'显示名称')}), async v => { await api('/api/v1/team/users','POST',{display_name:v.name.value}); await show('members'); });
    await pager(usersPanel, '/api/v1/team/users', (host, items) => table(host,['姓名 / ID','角色','状态','操作'],items.map(user => {
      const name = el('div', user.display_name); name.append(el('div',user.user_id,'mono'));
      return [name,user.org_role,user.enabled ? '启用' : '停用',button(user.enabled ? '停用' : '启用', async () => {
        if (user.enabled && !confirm(`停用成员“${user.display_name}”？现有授权将被撤销。`)) return;
        const result = await api(`/api/v1/team/users/${user.user_id}`,'PATCH',{enabled:!user.enabled});
        await show('members'); notice(result.stops_pending ? '已更新，停止可能仍在处理' : '成员状态已更新');
      },user.enabled ? 'danger' : '')];
    })));
    const projects = panel(root,'项目','项目无需绑定 Git 仓库。成员可担任 Developer 或 Maintainer。');
    form(projects,'创建项目',f => ({name:field(f,'项目名称')}),async v => { await api('/api/v1/team/projects','POST',{name:v.name.value}); await show('members'); });
    const detail = el('div');
    await pager(projects,'/api/v1/team/projects',(host,items) => table(host,['项目','状态','成员'],items.map(project => [project.name,project.enabled ? '启用' : '停用',button('管理成员',() => projectMembers(detail,project))])));
    root.append(detail);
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
  $('start-login').addEventListener('click',() => {
    clearLogin();
    return perform($('start-login'),async () => {
    const generation=epoch;
    const login=await request('/auth/device/start',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({device_kind:'web',label:'团队工作台'})},true);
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
      else if (result.status==='complete') {
        token=result.token; me=await api('/api/v1/me'); if (generation!==epoch) return;
        $('login').hidden=true; $('device').hidden=true; $('user-code').textContent=''; $('verification').removeAttribute('href');
        $('content').hidden=false; $('logout').hidden=false; $('identity').textContent=me.display_name;
        await show('overview'); return;
      } else if (result.status!=='authorization_pending') throw Error('登录状态无效，请重新开始');
    }
    if (generation===epoch) throw Error('设备代码已过期，请重新开始登录');
    });
  });
  $('logout').addEventListener('click',() => perform($('logout'),async () => {
    // Revoke before clearing the only in-memory bearer. On failure keep it so logout can be retried.
    await api('/auth/token/revoke','POST'); clearLogin('已退出登录');
  }));
})();
