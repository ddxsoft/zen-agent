'use strict';
const fs=require('node:fs');
const path=require('node:path');
const crypto=require('node:crypto');
const {spawnSync}=require('node:child_process');
const root=process.cwd();
const evidence='docs/plans/v0.24.0/evidence/m0';
function requireThat(condition,message){if(!condition)throw new Error(message);}
function readJson(p){return JSON.parse(fs.readFileSync(p,'utf8').replace(/^\uFEFF/,''));}
function git(args){const r=spawnSync('git',args,{encoding:'utf8'});requireThat(r.status===0,`git ${args.join(' ')} failed: ${r.stderr}`);return r.stdout.trim();}
const docs=[
 'docs/plans/v0.24.0/README.md',
 'docs/plans/v0.24.0/2026-11-17-v0.24.0-execution-evidence.md',
 'docs/plans/v0.24.0/2026-11-17-v0.24.0-m0-implementation-plan.md',
 'docs/plans/v0.24.0/2026-11-17-v0.24.0-architecture-convergence-implementation-plan.md',
 'docs/architecture/v0.24/v0.24.0/2026-11-17-zen-agent-v0.24.0-development-milestones.md',
 'docs/architecture/v0.24/v0.24.0/2026-11-17-zen-agent-v0.24.0-architecture-convergence-design.md',
 ...fs.readdirSync(evidence).filter(p=>/^\d\d-.*\.md$/.test(p)).map(p=>`${evidence}/${p}`),
];
const links=[];
for(const doc of docs){
 const content=fs.readFileSync(doc,'utf8');
 for(const match of content.matchAll(/\[[^\]\n]*\]\(([^)\n]+)\)/g)){
  let target=match[1].replace(/^<|>$/g,'');
  if(/^(?:https?:|mailto:|#)/.test(target))continue;
  target=decodeURIComponent(target.split('#')[0]);
  requireThat(fs.existsSync(path.resolve(path.dirname(doc),target)),`Broken link ${doc}: ${target}`);
  links.push({from:doc,to:target});
 }
}
requireThat(docs.length===17,'Missing evidence document');
for(const doc of docs.slice(0,6)){
 const content=fs.readFileSync(doc,'utf8');
 requireThat(content.includes('2/3')&&content.includes('2/21'),'Status not synchronized: '+doc);
 requireThat(content.includes('implementation_complete=false')&&content.includes('release_ready=false'),'Release flags missing: '+doc);
}
const sources=git(['diff','--name-only','fa72497c','--','crates','bins','Cargo.toml','Cargo.lock']);
requireThat(!sources,'Production/test/Cargo changes in M0: '+sources);
git(['diff','--check']);
let commandRecords=0;
for(const name of fs.readdirSync(`${evidence}/logs`).filter(p=>p.endsWith('.json'))){
 const record=readJson(`${evidence}/logs/${name}`);
 if(!record.executable||!record.id||!record.log)continue;
 requireThat(Number.isInteger(record.exit_code)&&record.source_commit&&record.utc&&Array.isArray(record.arguments),'Malformed command metadata '+name);
 requireThat(fs.existsSync(path.join(evidence,record.log)),'Missing full log '+name);
 commandRecords++;
}
let snapshots=0;
for(const name of fs.readdirSync(`${evidence}/logs`).filter(p=>/^t(?:23|32)-.*-binding\.json$/.test(p))){
 const binding=readJson(`${evidence}/logs/${name}`);
 const snapshot=`${evidence}/logs/${name.replace('-binding.json','-source.rs')}`;
 requireThat(crypto.createHash('sha256').update(fs.readFileSync(snapshot)).digest('hex')===binding.probe_sha256,'Source SHA mismatch '+name);
 snapshots++;
}
const counts={};
for(const [id,fields] of Object.entries({t21:{passed:200,failed:23,ignored:1},t22:{passed:374,failed:29,ignored:1},t23:{passed:108,failed:1,ignored:0},t32:{cargo_passed:7,cargo_failed:2,internal_skip_counted_as_cargo_pass:1},t33:{rust_passed:13,node_passed:10}})){
 const record=readJson(`${evidence}/logs/${id==='t21'?'t21-rerun-results':id+'-results-audit'}.json`);
 // T21's authoritative count is the sum of initial per-target results, not reruns.
 const observed=id==='t21'?Object.fromEntries(Object.keys(fields).map(k=>[k,record.initial_targets.reduce((sum,t)=>sum+t[k],0)])):record;
 for(const [key,expected] of Object.entries(fields))requireThat(observed[key]===expected,`Count drift ${id}.${key}: ${observed[key]}`);
 counts[id]=Object.fromEntries(Object.keys(fields).map(k=>[k,observed[k]]));
}
const result={utc:new Date().toISOString(),source_commit:git(['rev-parse','HEAD']),base_commit:'fa72497ce57a84ad7acbb5c044a69dc9cc729d14',documents_checked:docs.length,local_links_checked:links.length,command_records_checked:commandRecords,source_snapshots_checked:snapshots,counts,production_changes:[],parent_tasks_complete:2,parent_tasks_total:3,version_tasks_complete:2,version_tasks_total:21,m0_exit_passed:false,blocked:['B01_data_floor','B02_client_floor_window','B03_safe_rollback_post_backup_writes'],implementation_complete:false,release_ready:false,review:'author self-review; no subagents per user instruction'};
fs.writeFileSync(`${evidence}/logs/t34-results-audit.json`,JSON.stringify(result,null,2)+'\n');
process.stdout.write(JSON.stringify(result,null,2)+'\n');
