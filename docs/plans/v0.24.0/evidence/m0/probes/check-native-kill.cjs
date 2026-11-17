const result = require('node:child_process').spawnSync('kill', ['--help']);
console.log(JSON.stringify({ error: result.error?.code, status: result.status }));
process.exit(result.error?.code === 'ENOENT' ? 0 : 1);
