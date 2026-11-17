// M0 observer: wall time includes process startup, parsing and output generation.
const fs = require('node:fs');
const cp = require('node:child_process');
const path = require('node:path');
const exe = path.resolve(process.argv[2]);
if (!fs.existsSync(exe)) throw Error('built zen executable required');
const scenarios = [
  ['root_help', ['--help']],
  ['nested_help', ['ops', 'approval', 'approve', '--help']],
  ['completions', ['completions', 'powershell']],
];
const results = [];
for (const [id, args] of scenarios) {
  const invoke = () => {
    const start = process.hrtime.bigint();
    const r = cp.spawnSync(exe, args, { windowsHide: true, encoding: 'utf8', timeout: 30000, maxBuffer: 16 * 1024 * 1024 });
    return { elapsed_ms: Number(process.hrtime.bigint() - start) / 1e6, exit_code: r.status, signal: r.signal, error: r.error?.message, stdout_bytes: Buffer.byteLength(r.stdout || ''), stderr_bytes: Buffer.byteLength(r.stderr || ''), failure_output: r.status === 0 ? undefined : (r.stderr || '').slice(0, 1500) };
  };
  const warmup = Array.from({ length: 5 }, invoke);
  const samples = Array.from({ length: 30 }, invoke);
  const sorted = samples.map(x => x.elapsed_ms).sort((a, b) => a - b);
  results.push({ id, args, warmup, samples, median_ms: (sorted[14] + sorted[15]) / 2, p95_ms: sorted[28], all_exit_zero: [...warmup, ...samples].every(x => x.exit_code === 0) });
}
console.log(JSON.stringify({ node: process.version, executable: exe, bytes: fs.statSync(exe).size, measurement: 'spawnSync wall time; warm OS cache; includes process startup and captured output; no parser-only or heap claim', results }, null, 2));
if (results.some(x => !x.all_exit_zero)) process.exitCode = 1;
