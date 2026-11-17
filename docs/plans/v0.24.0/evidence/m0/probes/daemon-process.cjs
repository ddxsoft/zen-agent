// Negative wiring observation, using only an owned child and loopback fixtures.
const fs = require('node:fs');
const path = require('node:path');
const net = require('node:net');
const crypto = require('node:crypto');
const {spawn,spawnSync} = require('node:child_process');
const delay = ms => new Promise(resolve=>setTimeout(resolve,ms));
const listen = server => new Promise((resolve,reject)=>{
  server.once('error',reject);server.listen(0,'127.0.0.1',()=>resolve(server.address().port));
});
const close = server => new Promise(resolve=>server.close(resolve));
async function freePort(){const server=net.createServer();const port=await listen(server);await close(server);return port;}
function connect(port){return new Promise(resolve=>{
  const socket=net.connect({host:'127.0.0.1',port});let finished=false;
  const done=result=>{if(!finished){finished=true;socket.destroy();resolve(result);}};
  socket.once('connect',()=>done(true));socket.once('error',()=>done(false));socket.setTimeout(250,()=>done(false));
});}
async function main(){
  const id=process.argv[2]||'t23-daemon-process-r01';
  if(!/^[a-z0-9-]+$/.test(id))throw Error('invalid observation id');
  const output=path.join('docs/plans/v0.24.0/evidence/m0/logs',id+'-data.json');
  if(fs.existsSync(output))throw Error('refusing to overwrite prior evidence');
  const executable=path.resolve('target/v024-m0/win10-x64-rust1991/default/debug/zen-agent-channeld.exe');
  const fixtureRoot=path.resolve('target/v024-m0/win10-x64-rust1991/daemon-fixtures');
  fs.mkdirSync(fixtureRoot,{recursive:true});
  const fixture=fs.mkdtempSync(path.join(fixtureRoot,'r04-'));
  let bridgeConnections=0;
  const bridge=net.createServer(socket=>{bridgeConnections++;socket.destroy();});
  const grpcPort=await listen(bridge);
  const webhookPort=await freePort();const healthPort=await freePort();
  const config=`[service]\ngrpc_endpoint="http://127.0.0.1:${grpcPort}"\nconnect_timeout_ms=500\nrequest_timeout_ms=500\n[feishu_webhook]\nenabled=true\nlisten_addr="127.0.0.1:${webhookPort}"\n[email_poll]\nenabled=true\ninterval_ms=50\nbatch_limit=2\n[health]\nenabled=true\nlisten_addr="127.0.0.1:${healthPort}"\n`;
  const configPath=path.join(fixture,'channeld.toml');fs.writeFileSync(configPath,config);
  const checked=spawnSync(executable,['check-config','--config',configPath],{encoding:'utf8',windowsHide:true,timeout:10000});
  if(checked.error||checked.status!==0){await close(bridge);throw Error('check-config failed: '+(checked.error||checked.stderr));}
  const snapshot=spawnSync(executable,['health-snapshot','--config',configPath],{encoding:'utf8',windowsHide:true,timeout:10000});
  const child=spawn(executable,['serve','--config',configPath],{windowsHide:true,stdio:['ignore','pipe','pipe']});
  let stdout='',stderr='';child.stdout.on('data',d=>stdout+=d);child.stderr.on('data',d=>stderr+=d);
  const exited=new Promise((resolve,reject)=>{child.once('error',reject);child.once('exit',(code,signal)=>resolve({code,signal}));});
  const observations=[];
  const started=Date.now();
  try{
    for(const interval of [300,500,800]){
      await delay(interval);
      observations.push({elapsed_ms:Date.now()-started,webhook_connectable:await connect(webhookPort),
        health_connectable:await connect(healthPort),bridge_connections:bridgeConnections,
        child_alive:child.exitCode===null&&child.signalCode===null});
    }
  }finally{
    if(child.exitCode===null&&child.signalCode===null)child.kill();
    await close(bridge);
  }
  const exit=await exited;
  const record={evidence_level:'real_windows_child_synthetic_config_tcp_bridge_not_real_grpc',
    executable,executable_sha256:crypto.createHash('sha256').update(fs.readFileSync(executable)).digest('hex'),
    config,config_fixture:configPath,check_config_exit:checked.status,
    config_summary:JSON.parse(checked.stdout),snapshot_exit:snapshot.status,
    configuration_snapshot:JSON.parse(snapshot.stdout),observations,bridge_connections:bridgeConnections,
    stdout,stderr,exit,cleanup:'owned child terminated; graceful Ctrl-C shutdown NOT_RUN',
    limitations:'No real service, Feishu, email, authenticated delivery or Linux evidence; no listener is negative evidence only'};
  fs.writeFileSync(output,JSON.stringify(record,null,2)+'\n');
  console.log(JSON.stringify({output,check_config_exit:checked.status,observations,bridge_connections:bridgeConnections,exit}));
}
main().catch(error=>{console.error(error);process.exitCode=1;});
