// Observational M0 probe. Direct SQLite SQL, not the Rust service request path.
const fs = require('node:fs');
const { DatabaseSync } = require('node:sqlite');
const v2Source = fs.readFileSync('crates/zen-agent-adapters/src/sqlite/memory_fts_v2.rs', 'utf8');
const oldSource = fs.readFileSync('crates/zen-agent-adapters/src/sqlite/mod.rs', 'utf8');
function extract(source, pattern) {
  const hit = source.match(pattern);
  if (!hit) throw Error('production query not found');
  return hit[0].slice(1, -1).replace(/\s+/g, ' ');
}
const v2 = extract(v2Source, /"SELECT \(SELECT COUNT\(\*\) FROM memories\)[\s\S]*?FROM memory_fts_v2 f LEFT JOIN memories m ON m.memory_id=f.memory_id"/);
const old = extract(oldSource, /"SELECT COUNT\(\*\) AS count, COUNT\(DISTINCT f.memory_id\)[^"]+"/);
const results = [];
for (const count of [1000, 10000, 100000]) {
 const db = new DatabaseSync(':memory:');
 db.exec("CREATE TABLE memories(memory_id TEXT PRIMARY KEY,title TEXT,content TEXT); CREATE VIRTUAL TABLE memory_fts_v2 USING fts5(memory_id UNINDEXED,title,content,tokenize='unicode61'); CREATE VIRTUAL TABLE memory_fts USING fts5(memory_id UNINDEXED,title,content); CREATE TABLE memory_fts_v2_metadata(singleton INTEGER PRIMARY KEY,lexical_revision INTEGER); INSERT INTO memory_fts_v2_metadata VALUES(1,2);");
 const a=db.prepare('INSERT INTO memories VALUES(?,?,?)'), b=db.prepare('INSERT INTO memory_fts_v2 VALUES(?,?,?)'), c=db.prepare('INSERT INTO memory_fts VALUES(?,?,?)');
 db.exec('BEGIN');
 for(let i=0;i<count;i++){const args=[String(i),'synthetic title','synthetic body']; a.run(...args);b.run(...args);c.run(...args);}
 db.exec('COMMIT');
 for (const [name,sql] of [['ready_on',v2],['legacy_count_join',old]]) {
  const q=db.prepare(sql);
  for(let i=0;i<20;i++)q.get();
  const samples=[];
  for(let i=0;i<100;i++){const start=process.hrtime.bigint();const r=q.get();samples.push(Number(process.hrtime.bigint()-start)/1e6);if(Number(r.indexed??r.count)!==count)throw Error('count mismatch');}
  const sorted=[...samples].sort((a,b)=>a-b);
  results.push({name,rows:count,synthetic_identity:'minimal schema has no owner/scope columns; readiness SQL checks global index; no authorization exercised',warmup:20,samples_ms:samples,p50_ms:sorted[49],p95_ms:sorted[94],sql,query_plan:db.prepare('EXPLAIN QUERY PLAN '+sql).all(),asserted_count:count,statement_count:1});
 }
 db.close();
}
console.log(JSON.stringify({node:process.version,sqlite:new DatabaseSync(':memory:').prepare('select sqlite_version() as version').get().version,evidence_level:'direct SQLite production-query microbenchmark; no SQLx/service end-to-end or actual row-visit counter',memory_note:'No Rust heap budget evidence; Node memory is unrelated',results},null,2));
