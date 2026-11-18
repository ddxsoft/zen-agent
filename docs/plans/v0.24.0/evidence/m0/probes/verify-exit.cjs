'use strict';
const fs=require('node:fs');
const path=require('node:path');
const crypto=require('node:crypto');
const {spawnSync}=require('node:child_process');
const root=process.cwd();
const evidence='docs/plans/v0.24.0/evidence/m0';
const newProject=process.argv.includes('--new-project');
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
requireThat(docs.length===(newProject?18:17),'Missing evidence document');
for(const doc of docs.slice(0,6)){
 const content=fs.readFileSync(doc,'utf8');
 requireThat(content.includes(newProject?'3/3':'2/3')&&content.includes(newProject?'3/21':'2/21'),'Status not synchronized: '+doc);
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
let scope=null;
if(newProject){
 scope=readJson(`${evidence}/logs/t32-new-project-decision.json`);
 const drill=readJson(`${evidence}/logs/t32-current-recovery-r02-data.json`);
 requireThat(scope.decided_by==='user'&&scope.baseline_commit==='5c72a0ec9e6f54302b139c78f4a7cc63bb047133'&&drill.baseline_commit===scope.baseline_commit,'Missing pinned user decision');
 requireThat(scope.published_release_exists===false&&scope.historical_data_compatibility_required===false&&scope.historical_client_compatibility_required===false,'Unexpected compatibility scope');
 requireThat(scope.rollback.preserve_post_snapshot_writes&&scope.rollback.preserve_revocations&&scope.rollback.restore_into_new_path&&scope.rollback.automatically_replay_authority_or_unknown_effects===false,'Rollback policy incomplete');
 for(const id of ['t32-current-recovery-r01','t32-current-recovery-r02'])for(const phase of ['compile','run'])requireThat(readJson(`${evidence}/logs/${id}-${phase}.json`).exit_code===0,`Drill did not pass ${id}/${phase}`);
 const booleans=['writer_interrupted_after_uncommitted_barrier','uncommitted_write_rolled_back','negative_recovery_gate_rejected','pre_repair_token_would_be_valid','revocation_preserved','unknown_effect_excluded_from_runnable','epoch_unchanged','snapshots_unchanged'];
 for(const key of booleans)requireThat(drill[key]===true,'Drill evidence missing '+key);
 requireThat(drill.fresh_kind==='FreshInstall'&&drill.repeat_kind==='AlreadyFenced'&&drill.unknown_effect_execution_state==='RecoveryRequired'&&drill.unknown_effect_executed_by_probe===false&&drill.live_writes_permitted_after_restore===false&&drill.active_grants===0&&drill.service_gate_exit===0&&drill.service_gate.data_ready===true,'Unsafe recovery evidence');
 requireThat(drill.post_backup_data_reconciled.memories===2&&drill.post_backup_data_reconciled.sessions===2&&drill.post_backup_data_reconciled.receipt_original_ids_preserved&&drill.post_backup_data_reconciled.other_owner_receipt_denied&&drill.post_backup_data_reconciled.artifact_and_checkpoint_latest,'Post-backup data not preserved');
 for(const manifest of [drill.backup_manifest,drill.preserved_manifest])requireThat(manifest.baseline_commit===scope.baseline_commit&&manifest.files.length===5&&new Set(manifest.files.map(f=>f.path)).size===5&&manifest.files.every(f=>/^[a-f0-9]{64}$/.test(f.sha256)&&f.bytes>0),'Incomplete snapshot manifest');
 const exportPath=`${evidence}/logs/t32-current-recovery-r02-export.json`;
 requireThat(crypto.createHash('sha256').update(fs.readFileSync(exportPath)).digest('hex')===drill.export_sha256,'Post-backup export SHA mismatch');
 const exported=readJson(exportPath);
 requireThat(exported.baseline_commit===scope.baseline_commit&&exported.memory.content==='PRESERVE_POST_BACKUP_BODY'&&exported.job_outcome==='UNKNOWN_DO_NOT_REPLAY','Post-backup export not reviewable');
 counts.current_recovery={passed_observation_programs:2,current_binary_read_gate_exit:drill.service_gate_exit,unknown_effect_executed:false,live_writes_permitted:false};
}
const result={utc:new Date().toISOString(),source_commit:git(['rev-parse','HEAD']),base_commit:'fa72497ce57a84ad7acbb5c044a69dc9cc729d14',documents_checked:docs.length,local_links_checked:links.length,command_records_checked:commandRecords,source_snapshots_checked:snapshots,counts,production_changes:[],parent_tasks_complete:newProject?3:2,parent_tasks_total:3,version_tasks_complete:newProject?3:2,version_tasks_total:21,m0_exit_passed:newProject,blocked:newProject?[]:['B01_data_floor','B02_client_floor_window','B03_safe_rollback_post_backup_writes'],resolved_by_user_scope:newProject?['B01','B02','B03']:[],development_baseline:scope?.baseline_commit??null,implementation_complete:false,release_ready:false,review:'author self-review; no subagents per user instruction'};
fs.writeFileSync(`${evidence}/logs/${newProject?'t34-new-project-results-audit':'t34-results-audit'}.json`,JSON.stringify(result,null,2)+'\n');
process.stdout.write(JSON.stringify(result,null,2)+'\n');
