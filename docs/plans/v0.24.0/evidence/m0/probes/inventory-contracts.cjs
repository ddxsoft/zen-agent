// Read-only lexical inventory. Human classifications are in 06-contracts.md.
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const root = process.cwd();
const output = 'docs/plans/v0.24.0/evidence/m0/logs';
const named = [
  'crates/zen-agent-app/tests/runtime_architecture_smoke.rs',
  'crates/zen-agent-adapters/tests/v0200_m5_source_closure.rs',
  'bins/zen-agent-cli/tests/cli_dispatch_boundary_smoke.rs',
  'bins/zen-agent-cli/tests/cli_canonical_execution_source_contract.rs',
  'bins/zen-agent-cli/tests/m4_core_gate_validator_contract.rs',
  'bins/zen-agent-tui/tests/tui_next_crate_boundary_smoke.rs',
  'bins/zen-agent-tui/tests/tui_v0_18_4_retirement_contract.rs',
  'bins/zen-agent-service/tests/grpc_smoke.rs',
];
const line = (text, index) => text.slice(0, index).split('\n').length;
const hash = text => crypto.createHash('sha256').update(text).digest('hex');
function mapping(file, name) {
  if (file.includes('runtime_architecture_smoke')) {
    if (/dependency_count|line_count|entry_convergence_baseline/.test(name)) return 'C01';
    if (/v0191_m[23]_frontier/.test(name)) return 'C03';
    if (/do_not_depend_on_sqlite|dependency_direction|does_not_import.*store|no_sqlite|sqlite_dependency_guard/.test(name)) return 'C04';
    if (/object_safe|send_safe|public_api/.test(name)) return 'C05';
    return 'C06'; // Retain every assertion; no blanket retirement authorization.
  }
  if (file.includes('source_closure')) return 'C07';
  if (file.includes('cli_dispatch_boundary')) {
    if (name==='m2_root_responsibilities_match_fixture') return 'C12';
    if (name==='only_root_input_capture_may_probe_terminal_or_read_stdin') return 'C11';
    return 'C10';
  }
  if (file.includes('cli_canonical')) return 'C13';
  if (file.includes('m4_core_gate')) return 'C14';
  if (file.includes('tui_next')) return 'C15';
  if (file.includes('tui_v0_18_4')) return 'C16';
  if (name==='v0231_s1_grpc_modules_stay_under_line_ceiling') return 'C20';
  if (/mapping_only|is_mapping|transport_mapping/.test(name)) return 'C21';
  return 'C22';
}
const gates = named.map(file => {
  const source = fs.readFileSync(file, 'utf8');
  const functions = [...source.matchAll(/^(?:async )?fn (\w+)\b/gm)];
  const tests = [...source.matchAll(/^#\[(?:tokio::)?test(?:\([^\]]*\))?\][\s\S]*?^(?:async )?fn (\w+)\b/gm)].map(test => {
    const start = source.indexOf('fn ' + test[1], test.index);
    const next = functions.find(fn => fn.index > start);
    const end = next ? next.index : source.length;
    const body = source.slice(start, end);
    return { name: test[1], mapping_id:mapping(file,test[1]), line: line(source, start), end_line: line(source, end),
      legacy_facade_early_return:/if\s+legacy_facade_deleted\(\)\s*\{\s*return\s*;/.test(body),
      assertion_lines: [...body.matchAll(/\bassert(?:_eq|_ne)?!\s*\(/g)].map(a => line(source, start+a.index)) };
  });
  return { file, sha256: hash(source), tests };
});
function rustFiles(directory) {
  return fs.readdirSync(directory, { withFileTypes: true }).flatMap(entry => {
    const candidate = path.join(directory, entry.name);
    return entry.isDirectory() ? rustFiles(candidate) : candidate.endsWith('.rs') ? [candidate.replaceAll('\\', '/')] : [];
  });
}
const sources = [...rustFiles('crates'), ...rustFiles('bins')].map(file => ({file, text:fs.readFileSync(file, 'utf8')}));
const symbols = new Map();
for (const source of sources.filter(s => s.file.includes('/src/'))) {
  for (const match of source.text.matchAll(/\b(pub(?:\([^)]*\))?\s+(?:async\s+)?fn\s+|as\s+)(\w+_for_test)\b/g)) {
    const name = match[2];
    if (!symbols.has(name)) symbols.set(name, {name, declarations:[], consumers:[]});
    const alias = match[1].startsWith('as');
    symbols.get(name).declarations.push({file:source.file, line:line(source.text, match.index), kind:alias?'alias_candidate':'function', unit_test_owner:alias?null:source.file});
  }
}
for (const symbol of symbols.values()) {
  const pattern = new RegExp('\\b'+symbol.name+'\\b', 'g');
  for (const source of sources) {
    const hits = [...source.text.matchAll(pattern)];
    if (hits.length) symbol.consumers.push({file:source.file, first_line:line(source.text,hits[0].index), occurrences:hits.length,
      context:source.file.includes('/tests/')?'integration_test':'source_requires_cfg_review'});
  }
}
const symbolInventory = [...symbols.values()].sort((a,b)=>a.name.localeCompare(b.name));
fs.writeFileSync(path.join(root,output,'t22-gates-inventory.json'), JSON.stringify({kind:'lexical_inventory_not_semantic_proof',gates},null,2)+'\n');
fs.writeFileSync(path.join(root,output,'t22-test-exports.json'), JSON.stringify({kind:'candidate_declarations_reexports_and_references_require_cfg_review',symbols:symbolInventory},null,2)+'\n');
function expandedMapping(file) {
  if (/zen-agent-(acp|tui-app|presentation)\/tests\//.test(file)) return 'C30';
  if (/zen-agent-cli\/tests\/(cli_output_boundary|cli_v0_18_4)/.test(file)) return 'C31';
  if (/zen-agent-sandbox-init\/tests\//.test(file) || /adapters\/tests\/v0200_m2_docker/.test(file)) return 'C32';
  if (/service\/tests\/.*(artifact_identity|release|phase[15]_)/.test(file) || file.endsWith('workspace_format_gate_contract.rs')) return 'C33';
  if (/\/tests\/.*(docs_contract|unified_ingress_contract|skill_authoring_boundary|skill_daily_boundary|context_evidence|document_security)/.test(file)) return 'C34';
  return 'C35';
}
const expanded = fs.readFileSync(path.join(root,output,'t22-expanded-scan.log'),'utf16le').replace(/^\uFEFF/,'').split(/\r?\n/).flatMap(text => {
  const match = text.match(/^(.+?\.rs):(\d+):/);
  if (!match) return [];
  const file = match[1].replaceAll('\\','/');
  const number = Number(match[2]);
  const gate = gates.find(g => g.file===file);
  const test = gate?.tests.find(t => t.line<=number && number<t.end_line);
  return [{file,line:number,mapping_id:test?.mapping_id ?? (gate?mapping(file,''):expandedMapping(file)),
    test_function:test?.name ?? null,context:file.includes('/tests/')?'test_or_test_support':'production_io_or_resource_requires_review'}];
});
fs.writeFileSync(path.join(root,output,'t22-expanded-map.json'),JSON.stringify({kind:'retain_by_default_location_map_not_blanket_gate_classification',hits:expanded},null,2)+'\n');
console.log(JSON.stringify({gate_files:gates.length,test_functions:gates.reduce((n,g)=>n+g.tests.length,0),
  assertions:gates.reduce((n,g)=>n+g.tests.reduce((m,t)=>m+t.assertion_lines.length,0),0),for_test_symbols:symbolInventory.length,rust_files:sources.length,
  expanded_hits:expanded.length,expanded_files:new Set(expanded.map(hit=>hit.file)).size,probe_sha256:hash(fs.readFileSync(__filename,'utf8'))}));
