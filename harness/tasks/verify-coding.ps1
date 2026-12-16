param([Parameter(Mandatory = $true)][string]$Case)
# Verifies one coding-suite task; the current directory is the agent's workspace.
& python "$PSScriptRoot\coding\verify.py" $Case
exit $LASTEXITCODE
