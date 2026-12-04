const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const utils = require('../web/ui-utils.js');

test('settings validation enforces backend bounds and cross-field constraints', () => {
  const settings = {
    health_check_seconds: '15', failure_threshold: '3', slow_latency_ms: '1500', excellent_latency_ms: '1000',
    slow_checks_threshold: '3', recovery_success_checks: '2', bootstrap_timeout_seconds: '300',
    tester_interval_seconds: '5', bridge_cooldown_seconds: '1800', auto_remove_min_tests: '5', auto_remove_below_score: '40',
    auto_remove_low_score: true, automatic_rotation: true, selection_strategy: 'leastPing'
  };
  assert.equal(utils.validateSettings(settings).ok, true);
  assert.equal(utils.validateSettings({ ...settings, failure_threshold: '0' }).ok, false);
  assert.equal(utils.validateSettings({ ...settings, bridge_cooldown_seconds: '' }).ok, false);
  assert.equal(utils.validateSettings({ ...settings, excellent_latency_ms: '2000' }).ok, false);
  assert.equal(utils.validateSettings({ ...settings, selection_strategy: 'fastest' }).ok, false);
});

test('bridge search, filters, ranking, and stable IDs use backend records', () => {
  const records = [
    { id: 'a', short_id: 'obfs4 · abcd…1234', endpoint_host: 'a.example', type: 'obfs4', rank: 'B', score: 72, avg_latency_ms: 400, successes: 8, last_test: 20 },
    { id: 'b', short_id: 'WebTunnel · bcde…2345', endpoint_host: 'edge.example', webtunnel_host: 'edge.example', type: 'webtunnel', rank: 'A', score: 88, avg_latency_ms: 700, successes: 9, last_test: 10 }
  ];
  assert.deepEqual(utils.filterBridges(records, { transport: 'all', rank: 'all', sort: 'rank' }).map(item => item.id), ['b', 'a']);
  assert.deepEqual(utils.filterBridges(records, { query: 'edge', transport: 'webtunnel', rank: 'A' }).map(item => item.id), ['b']);
  assert.deepEqual(utils.filterBridges(records, { sort: 'latency' }).map(item => item.id), ['a', 'b']);
});

test('redacted log export hides credentials, bridge lines, and token values', () => {
  const message = 'Authorization Bearer secret obfs4 relay.example:443 cert=private iat-mode=0';
  const redacted = utils.redactLogText(message);
  assert.equal(redacted.includes('secret'), false);
  assert.equal(redacted.includes('relay.example'), false);
  assert.equal(redacted.includes('cert=private'), false);
  assert.match(redacted, /redacted/);
});

test('frontend uses same-origin cookies and never stores or exposes bearer tokens', () => {
  const app = fs.readFileSync(path.join(__dirname, '../web/app.js'), 'utf8');
  assert.match(app, /credentials:'same-origin'/);
  assert.match(app, /X-CHETOR-CSRF/);
  assert.match(app, /\/api\/v2\/events/);
  assert.doesNotMatch(app, /state\.token|\?token=/);
});

test('approved workspace exposes bilingual navigation and motion preferences', () => {
  const app = fs.readFileSync(path.join(__dirname, '../web/app.js'), 'utf8');
  const shell = fs.readFileSync(path.join(__dirname, '../web/index.html'), 'utf8');
  const css = fs.readFileSync(path.join(__dirname, '../web/app.css'), 'utf8');
  for (const page of ['overview','workers','bridges','connections','diagnostics','settings']) assert.ok(app.includes(`'${page}'`));
  assert.match(app, /document\.documentElement\.dir=lang==='fa'\?'rtl':'ltr'/);
  assert.match(shell, /ChetorAuthenticationRequired = __CHETOR_AUTH_REQUIRED__/);
  assert.match(css, /prefers-reduced-motion/);
});

test('workspace actions target existing combined and legacy routes', () => {
  const app = fs.readFileSync(path.join(__dirname, '../web/app.js'), 'utf8');
  const router = fs.readFileSync(path.join(__dirname, '../src/api.rs'), 'utf8');
  for (const endpoint of ['/api/web/login','/api/status','/api/events','/api/v2/status','/api/v2/events','/api/v2/settings','/api/v2/diagnostics','/api/initialize','/api/tester-toggle','/api/test-all','/api/test','/api/bridges','/api/remove','/api/remove-confirmed','/api/recover']) {
    assert.ok(app.includes(endpoint), `frontend should call ${endpoint}`);
    assert.ok(router.includes(endpoint), `router should support ${endpoint}`);
  }
  assert.match(app, /prompt\(t\('confirmRecovery'\)\)/);
  assert.match(app, /confirm\(t\('confirmFinal'\)\)/);
});

test('SSE parser handles split frames, keepalives and escapes untrusted HTML', () => {
  const vm = require('node:vm');
  const app = fs.readFileSync(path.join(__dirname, '../web/app.js'), 'utf8');
  const nodes = new Map();
  const node = () => ({ hidden: false, value: '', dataset: {}, addEventListener() {} });
  const document = { documentElement: {dataset:{}}, addEventListener() {}, querySelectorAll(){return [];}, getElementById(id) { if (!nodes.has(id)) nodes.set(id,node()); return nodes.get(id); } };
  const context = { document, window:{ChetorAuthenticationRequired:true}, localStorage:{getItem(){return null;},setItem(){}}, setInterval(){}, Headers, AbortController, console };
  vm.createContext(context); vm.runInContext(app.replace('startApp();', ''), context);
  const frames = []; let pending = vm.runInContext('parseFrames',context)('event: state\ndata: {"id":1}', (...x)=>frames.push(x));
  assert.equal(frames.length,0);
  pending = vm.runInContext('parseFrames',context)(pending+'\n\n: keepalive\n\n', (...x)=>frames.push(x));
  assert.equal(pending,''); assert.deepEqual(frames[0],['state','{"id":1}']);
  assert.equal(vm.runInContext('esc',context)('<img onerror="x">'), '&lt;img onerror=&quot;x&quot;&gt;');
});

test('authenticated combined refresh uses snapshots without exposing credentials', async () => {
  const vm = require('node:vm');
  const app = fs.readFileSync(path.join(__dirname, '../web/app.js'), 'utf8');
  const nodes = new Map(), calls=[];
  const node = () => ({ hidden:false, value:'', dataset:{}, innerHTML:'', textContent:'', className:'' });
  const document = { documentElement:{dataset:{}}, activeElement:null, addEventListener(){}, querySelectorAll(){return [];}, getElementById(id){if(!nodes.has(id))nodes.set(id,node());return nodes.get(id);} };
  const snapshots = {'/api/v2/status':{gateway:{reconciliation:'succeeded',xray_process:'handle_present',eligible_workers:[],configured_listeners:[]},default_workers:[],custom_workers:[],direct_network_health:{state:'unknown'},resources:{}},'/api/status':{workers:[],bridges:[],settings:{}},'/api/v2/settings':{settings:{}},'/api/v2/diagnostics':{events:[]}};
  const context = {document,window:{ChetorAuthenticationRequired:true},localStorage:{getItem(){return null;},setItem(){throw Error('unexpected storage write');}},setInterval(){},clearTimeout(){},Headers,AbortController,console,fetch:async(url,options)=>{calls.push([url,options.headers.get('Authorization')]);return {status:200,ok:true,json:async()=>snapshots[url]};}};
  vm.createContext(context);vm.runInContext(app.replace('startApp();', ''),context);vm.runInContext("state.authenticated=true",context);
  await vm.runInContext('refresh()',context);
  assert.equal(vm.runInContext('state.mode',context),'combined');
  assert.ok(calls.every(([,token])=>token===null));
  assert.ok(nodes.get('main').innerHTML.includes('Succeeded'));
  assert.ok(!nodes.get('main').innerHTML.includes('synthetic-token'));
});

test('RTL state, translated settings, controls and diagnostic labels remain distinct', () => {
  const vm = require('node:vm');
  const app = fs.readFileSync(path.join(__dirname, '../web/app.js'), 'utf8');
  const nodes = new Map();
  const node = () => ({hidden:false,value:'',dataset:{},innerHTML:'',textContent:'',className:''});
  const document = {documentElement:{dataset:{}},activeElement:null,addEventListener(){},querySelectorAll(){return [];},getElementById(id){if(!nodes.has(id))nodes.set(id,node());return nodes.get(id);}};
  const context = {document,window:{ChetorAuthenticationRequired:true},localStorage:{getItem(){return null;},setItem(){}},setInterval(){},Headers,AbortController,console};
  vm.createContext(context);vm.runInContext(app.replace('startApp();', ''),context);
  vm.runInContext("lang='fa'; nav(); state.combined={gateway:{xray_process:'stopped',reconciliation:'succeeded'},default_workers:[{id:'direct',state:'disabled',connectivity:'untested',configured_enabled:false}],custom_workers:[],direct_network_health:{state:'unknown'},resources:{}}; state.events=[{source:'dns_adapter',category:'failure',detail:'dns_timeout'}]",context);
  assert.equal(document.documentElement.lang,'fa');assert.equal(document.documentElement.dir,'rtl');
  const defaults = vm.runInContext('defaults()',context);
  assert.match(defaults,/state-detail/);assert.match(defaults,/آزمایش‌نشده/);assert.doesNotMatch(defaults,/Disableduntested/);
  const overview=vm.runInContext('overview()',context);assert.match(overview,/متوقف/);assert.match(overview,/همگام‌سازی مسیر/);assert.match(overview,/پایان مهلت DNS/);
  assert.match(vm.runInContext("settingLabel('automatic_rotation')",context),/چرخش/);
  assert.match(vm.runInContext("settingInput('automatic_rotation',{configured:'true'})",context),/<select/);
  assert.match(vm.runInContext("settingInput('restart_cooldown_seconds',{configured:'60'})",context),/type="number"/);
  assert.match(vm.runInContext("settingInput('network_identity_id',{configured:'001'})",context),/type="text"/);
  vm.runInContext("lang='en'; nav()",context);assert.equal(document.documentElement.dir,'ltr');assert.equal(document.documentElement.lang,'en');
});

test('VLESS generator conceals credentials, uses session requests, and confirms rotation', async () => {
  const vm = require('node:vm');
  const app = fs.readFileSync(path.join(__dirname, '../web/app.js'), 'utf8');
  const handlers = {}, nodes = new Map(), calls = [], copied = [];
  const node = () => ({hidden:false,value:'',dataset:{},innerHTML:'',textContent:'',className:''});
  const document = {documentElement:{dataset:{}},activeElement:null,addEventListener(k,f){handlers[k]=f;},querySelectorAll(){return [];},getElementById(id){if(!nodes.has(id))nodes.set(id,node());return nodes.get(id);}};
  const uuid='00000000-0000-4000-8000-000000000001';
  const uri=`vless://${uuid}@127.0.0.1:443?security=tls&type=tcp`;
  const response={uuid,uri,address:'127.0.0.1',port:443,transport:'tcp',security:'tls',server_name:null,alpn:[],flow:'',gateway_process:'stopped'};
  let confirmed=false;
  const context={document,window:{ChetorAuthenticationRequired:true},localStorage:{getItem(){return null;},setItem(){throw Error('sensitive storage forbidden');}},setInterval(){},clearTimeout(){},Headers,AbortController,console,navigator:{clipboard:{writeText:async text=>copied.push(text)}},confirm:()=>confirmed,fetch:async(url,options)=>{calls.push({url,method:options.method||'GET',body:options.body,csrf:options.headers.get('X-CHETOR-CSRF'),credentials:options.credentials});return {status:200,ok:true,json:async()=>url.endsWith('/rotate')?{rotated:true}:response};}};
  vm.createContext(context);vm.runInContext(app.replace('startApp();',''),context);
  vm.runInContext("state.mode='combined';state.authenticated=true;state.legacy={bridges:[],workers:[]};state.combined={gateway:{configured_listeners:[]}};page='connections'",context);
  await vm.runInContext('loadVless()',context);
  assert.equal(calls[0].url,'/api/v2/vless');assert.equal(calls[0].credentials,'same-origin');
  assert.ok(!nodes.get('main').innerHTML.includes(uuid));assert.ok(!nodes.get('main').innerHTML.includes(uri));
  const event=action=>({target:{closest(selector){return selector==='[data-vless]'?{dataset:{vless:action}}:null;}}});
  await handlers.click(event('copy'));assert.deepEqual(copied,[uri]);assert.ok(!nodes.get('main').innerHTML.includes(uri));
  await handlers.click(event('reveal'));assert.ok(nodes.get('main').innerHTML.includes(uuid));
  await handlers.click(event('reveal'));assert.ok(!nodes.get('main').innerHTML.includes(uuid));
  vm.runInContext("vless.address='example.org';vless.port='8443';vless.serverName='tls.example.org'",context);
  await handlers.submit({target:{id:'vless-form'},preventDefault(){}});
  assert.deepEqual(JSON.parse(calls.at(-1).body),{address:'example.org',port:8443,server_name:'tls.example.org'});
  const validated=calls.length;vm.runInContext("vless.port='70000'",context);
  await handlers.submit({target:{id:'vless-form'},preventDefault(){}});assert.equal(calls.length,validated);
  vm.runInContext("vless.port='8443';lang='fa'",context);assert.match(vm.runInContext('vlessSection()',context),/نشانی مقصد/);
  vm.runInContext("lang='en'",context);
  const before=calls.length;await handlers.click(event('rotate'));assert.equal(calls.length,before);
  confirmed=true;await handlers.click(event('rotate'));assert.equal(calls[before].url,'/api/v2/vless/rotate');assert.equal(calls[before].csrf,'1');assert.deepEqual(JSON.parse(calls[before].body),{confirm:true});
  assert.ok(!nodes.get('main').innerHTML.includes(uuid));
  vm.runInContext('clearSession()',context);assert.equal(nodes.get('main').innerHTML,'');assert.equal(vm.runInContext('vless.result',context),null);
});

test('VLESS generator handles unavailable and validation errors without exposing credentials', async () => {
  const vm = require('node:vm');const app=fs.readFileSync(path.join(__dirname,'../web/app.js'),'utf8');
  const nodes=new Map();const node=()=>({hidden:false,value:'',dataset:{},innerHTML:'',textContent:''});
  const document={documentElement:{dataset:{}},activeElement:null,addEventListener(){},querySelectorAll(){return [];},getElementById(id){if(!nodes.has(id))nodes.set(id,node());return nodes.get(id);}};
  const context={document,window:{ChetorAuthenticationRequired:true},localStorage:{getItem(){return null;},setItem(){}},setInterval(){},Headers,AbortController,console,fetch:async()=>({status:503,ok:false,json:async()=>({error:'unsupported configuration'})})};
  vm.createContext(context);vm.runInContext(app.replace('startApp();',''),context);vm.runInContext("state.mode='combined';state.legacy={bridges:[],workers:[]};state.combined={gateway:{configured_listeners:[]}};page='connections'",context);
  await vm.runInContext('loadVless()',context);assert.equal(vm.runInContext('vless.phase',context),'unavailable');assert.match(nodes.get('main').innerHTML,/unavailable or unsupported/);
  assert.match(vm.runInContext("t(vlessError('invalid port'))",context),/Check the address/);
  assert.match(vm.runInContext("t(vlessError('rollback failed'))",context),/check the gateway/);
});

test('VLESS response arriving after logout is discarded', async () => {
  const vm=require('node:vm');const app=fs.readFileSync(path.join(__dirname,'../web/app.js'),'utf8');
  const nodes=new Map();const node=()=>({hidden:false,value:'',dataset:{},innerHTML:'',textContent:''});
  const document={documentElement:{dataset:{}},activeElement:null,addEventListener(){},querySelectorAll(){return [];},getElementById(id){if(!nodes.has(id))nodes.set(id,node());return nodes.get(id);}};
  let finish;const pending=new Promise(resolve=>{finish=resolve;});
  const context={document,window:{ChetorAuthenticationRequired:true},localStorage:{getItem(){return null;},setItem(){}},setInterval(){},clearTimeout(){},Headers,AbortController,console,fetch:async()=>pending};
  vm.createContext(context);vm.runInContext(app.replace('startApp();',''),context);vm.runInContext("state.mode='combined';state.authenticated=true;state.legacy={bridges:[],workers:[]};state.combined={gateway:{configured_listeners:[]}};page='connections'",context);
  const loading=vm.runInContext('loadVless()',context);vm.runInContext('clearSession()',context);
  finish({status:200,ok:true,json:async()=>({uuid:'synthetic-secret',uri:'vless://synthetic-secret'})});await loading;
  assert.equal(vm.runInContext('vless.result',context),null);assert.ok(!nodes.get('main').innerHTML.includes('synthetic-secret'));
});

test('Connections keeps VLESS generator visible without a configured VLESS listener', () => {
  const vm=require('node:vm');const app=fs.readFileSync(path.join(__dirname,'../web/app.js'),'utf8');
  const nodes=new Map();const node=()=>({hidden:false,value:'',dataset:{},innerHTML:'',textContent:''});
  const document={documentElement:{dataset:{}},activeElement:null,addEventListener(){},querySelectorAll(){return [];},getElementById(id){if(!nodes.has(id))nodes.set(id,node());return nodes.get(id);}};
  const context={document,window:{ChetorAuthenticationRequired:true},localStorage:{getItem(){return null;},setItem(){}},setInterval(){},Headers,AbortController,console};
  vm.createContext(context);vm.runInContext(app.replace('startApp();',''),context);
  vm.runInContext("state.mode='combined';state.combined={gateway:{configured_listeners:[{protocol:'socks',listen:'127.0.0.1',port_start:21080,port_end:21080,internal:false}]}};page='connections';vless.phase='unavailable';vless.error='vlessUnavailable'",context);
  const html=vm.runInContext('connections()',context);
  assert.match(html,/data-vless-jump/);assert.match(html,/id="vless-title"/);assert.match(html,/unavailable or unsupported/);assert.match(html,/127\.0\.0\.1/);
});

test('an expired session during refresh cannot restore a connected workspace', async () => {
  const vm=require('node:vm');const app=fs.readFileSync(path.join(__dirname,'../web/app.js'),'utf8');
  const nodes=new Map();const node=()=>({hidden:false,value:'',dataset:{},innerHTML:'',textContent:'',className:''});
  const document={documentElement:{dataset:{}},activeElement:null,addEventListener(){},querySelectorAll(){return [];},getElementById(id){if(!nodes.has(id))nodes.set(id,node());return nodes.get(id);}};
  const snapshots={'/api/v2/status':{gateway:{},default_workers:[],custom_workers:[],direct_network_health:{},resources:{}},'/api/status':{workers:[],bridges:[],settings:{}},'/api/v2/diagnostics':{events:[]}};
  const context={document,window:{ChetorAuthenticationRequired:true},localStorage:{getItem(){return null;},setItem(){}},setInterval(){},clearTimeout(){},Headers,AbortController,console,fetch:async(url)=>url==='/api/v2/settings'?{status:401,ok:false,json:async()=>({})}:{status:200,ok:true,json:async()=>snapshots[url]}};
  vm.createContext(context);vm.runInContext(app.replace('startApp();',''),context);vm.runInContext('state.authenticated=true',context);
  assert.equal(await vm.runInContext('refresh()',context),false);
  assert.equal(vm.runInContext('state.authenticated',context),false);
  assert.notEqual(vm.runInContext('state.connection',context),'connected');
  assert.equal(nodes.get('app').hidden,true);assert.equal(nodes.get('login').hidden,false);
  assert.match(nodes.get('login-error').textContent,/Session expired/);
});
