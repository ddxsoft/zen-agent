$ErrorActionPreference = 'Stop'
# Windows set_len does not make the existing 4 GiB fixture sparse.
# Keep its full assertion and place temporary files on the workspace volume.
$taskTemp = Join-Path (Get-Location).Path 'target/v024-m1/win10-x64-rust1991/default/tmp'
New-Item -ItemType Directory -Force -Path $taskTemp | Out-Null
$env:TEMP = $taskTemp
$env:TMP = $taskTemp
Write-Output ('T23 process-local TEMP/TMP: ' + $taskTemp)
& cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default --lib -- --nocapture --test-threads=1
exit $LASTEXITCODE
