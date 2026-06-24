# Run cargo with E: drive target-dir (clears sandbox CARGO_TARGET_DIR injection).
param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$CargoArgs
)

Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'

& cargo @CargoArgs
exit $LASTEXITCODE
