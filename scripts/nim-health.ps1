<#
.SYNOPSIS
Probes NVIDIA NIM for the Ramya engine development provider.

.DESCRIPTION
Sends one small Chat Completions request to Nemotron 3.5 Super and falls back to
Nemotron 3.5 Lightning when Super is unavailable (HTTP 404/408/429, any 5xx, or
a network timeout). The API key is read from NVIDIA_API_KEY, or from .env.local
when the variable is not already set, and is never printed.

This is a development check. NIM is not a production engine path and the engine
reaches it directly over Chat Completions, without a gateway.

Exit codes:
  0  at least one model answered
  1  NVIDIA_API_KEY is missing
  2  no model answered
#>
param(
    [string]$PrimaryModel = 'nvidia/nemotron-3.5-super-vl-120b-a12b',
    [string]$FallbackModel = 'nvidia/nemotron-3.5-lightning-30b-a3b',
    [string]$BaseUrl = 'https://integrate.api.nvidia.com/v1',
    [int]$TimeoutSec = 90,
    [switch]$Json
)

$ErrorActionPreference = 'Stop'

if (-not $env:NVIDIA_API_KEY) {
    . (Join-Path $PSScriptRoot 'load-env.ps1')
}

if (-not $env:NVIDIA_API_KEY) {
    if ($Json) {
        [pscustomobject]@{ health = 'FAIL'; reason = 'NVIDIA_API_KEY is not set' } | ConvertTo-Json -Compress
    } else {
        'NIM health: FAIL (NVIDIA_API_KEY is not set)'
    }
    exit 1
}

function Invoke-ChatProbe {
    param([string]$Model)

    $body = @{
        model       = $Model
        messages    = @(@{ role = 'user'; content = 'Reply with exactly the single word: ready' })
        max_tokens  = 1024
        stream      = $false
    } | ConvertTo-Json -Depth 8 -Compress

    $watch = [Diagnostics.Stopwatch]::StartNew()
    try {
        $response = Invoke-WebRequest `
            -Uri "$BaseUrl/chat/completions" `
            -Method Post `
            -Headers @{ Authorization = "Bearer $env:NVIDIA_API_KEY" } `
            -ContentType 'application/json' `
            -Body $body `
            -UseBasicParsing `
            -TimeoutSec $TimeoutSec
        $watch.Stop()
        $parsed = $response.Content | ConvertFrom-Json
        $choice = @($parsed.choices)[0]
        $message = $choice.message
        $content = if ($message.content) { [string]$message.content } else { $null }
        $reasoning = if ($message.reasoning_content) { [string]$message.reasoning_content } else { $null }
        $usage = $parsed.usage
        return [pscustomobject]@{
            Ok          = $true
            Model       = $Model
            Status      = [int]$response.StatusCode
            Seconds     = [math]::Round($watch.Elapsed.TotalSeconds, 2)
            Reply       = $content
            Reasoning   = $reasoning
            Finish      = [string]$choice.finish_reason
            PromptTokens     = $usage.prompt_tokens
            CompletionTokens = $usage.completion_tokens
            TotalTokens      = $usage.total_tokens
            Error       = $null
            Retryable   = $false
        }
    } catch {
        $watch.Stop()
        $status = $null
        $response = $_.Exception.Response
        if ($response) {
            try { $status = [int]$response.StatusCode } catch { $status = $null }
        }
        $retryable = ($null -eq $status) -or
            ($status -in 404, 408, 429) -or
            ($null -ne $status -and $status -ge 500 -and $status -le 599)
        return [pscustomobject]@{
            Ok          = $false
            Model       = $Model
            Status      = $status
            Seconds     = [math]::Round($watch.Elapsed.TotalSeconds, 2)
            Reply       = $null
            Reasoning   = $null
            Finish      = $null
            PromptTokens     = $null
            CompletionTokens = $null
            TotalTokens      = $null
            Error       = $_.Exception.Message
            Retryable   = $retryable
        }
    }
}

function Format-ProbeLine {
    param($Probe, [string]$Label)
    $status = if ($null -ne $Probe.Status) { "HTTP $($Probe.Status)" } else { 'no response' }
    $outcome = if ($Probe.Ok) { 'ok' } elseif ($Probe.Retryable) { 'unavailable, falling back' } else { 'failed' }
    "  ${Label}: $($Probe.Model) -> $status in $($Probe.Seconds)s ($outcome)"
}

$primary = Invoke-ChatProbe $PrimaryModel
$selected = $null
$probes = @($primary)

if ($primary.Ok) {
    $selected = $primary
} elseif ($primary.Retryable) {
    $fallback = Invoke-ChatProbe $FallbackModel
    $probes += $fallback
    if ($fallback.Ok) {
        $selected = $fallback
    }
}

if ($Json) {
    [pscustomobject]@{
        health   = if ($selected) { 'OK' } else { 'FAIL' }
        selected = if ($selected) { $selected.Model } else { $null }
        reply    = if ($selected) { $selected.Reply } else { $null }
        finish   = if ($selected) { $selected.Finish } else { $null }
        usage    = if ($selected) {
            @{
                prompt_tokens     = $selected.PromptTokens
                completion_tokens = $selected.CompletionTokens
                total_tokens      = $selected.TotalTokens
            }
        } else { $null }
        probes   = @($probes | ForEach-Object {
            @{
                model     = $_.Model
                status    = $_.Status
                seconds   = $_.Seconds
                ok        = $_.Ok
                retryable = $_.Retryable
                error     = $_.Error
            }
        })
    } | ConvertTo-Json -Depth 8
} else {
    'NIM health'
    Format-ProbeLine $primary 'primary'
    if ($selected -and $selected -ne $primary) {
        Format-ProbeLine $selected 'fallback'
    }
    if ($primary.Ok) {
        '  fallback: not needed'
    } elseif (-not $primary.Retryable) {
        '  fallback: skipped (primary failure is not an availability error)'
    }
    if ($selected) {
        "  selected: $($selected.Model)"
        $reply = if ($selected.Reply) { $selected.Reply.Trim() } elseif ($selected.Reasoning) { '(reasoning only, no text content)' } else { '(empty)' }
        "  reply: $reply"
        "  finish_reason: $($selected.Finish)"
        "  usage: prompt=$($selected.PromptTokens) completion=$($selected.CompletionTokens) total=$($selected.TotalTokens)"
        '  health: OK'
    } else {
        "  error: $($primary.Error)"
        '  health: FAIL'
    }
}

if ($selected) { exit 0 } else { exit 2 }
