param(
    [Parameter(Mandatory = $true)]
    [string]$Case
)

$ErrorActionPreference = 'Stop'

function Get-Text {
    param([string]$Relative)
    $path = Join-Path (Get-Location).Path $Relative
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
        throw "missing file: $Relative"
    }
    $bytes = [System.IO.File]::ReadAllBytes($path)
    if ($bytes.Length -ge 2 -and $bytes[0] -eq 0xFF -and $bytes[1] -eq 0xFE) {
        $text = [System.Text.Encoding]::Unicode.GetString($bytes, 2, $bytes.Length - 2)
    }
    elseif ($bytes.Length -ge 2 -and $bytes[0] -eq 0xFE -and $bytes[1] -eq 0xFF) {
        $text = [System.Text.Encoding]::BigEndianUnicode.GetString($bytes, 2, $bytes.Length - 2)
    }
    elseif ($bytes.Length -ge 3 -and $bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF) {
        $text = [System.Text.Encoding]::UTF8.GetString($bytes, 3, $bytes.Length - 3)
    }
    else {
        # Windows tools sometimes append UTF-16 without a BOM. Every fixture is
        # ASCII, so decoding as UTF-8 and dropping NULs recovers the text.
        $text = [System.Text.Encoding]::UTF8.GetString($bytes).Replace([string][char]0, "")
    }
    $text = $text.Replace("`r`n", "`n")
    $lines = foreach ($line in ($text -split "`n")) { $line.TrimEnd() }
    return ($lines -join "`n").TrimEnd([char]10)
}

function Expect-Exact {
    param([string]$Relative, [string]$Expected)
    $actual = Get-Text $Relative
    if ($actual -cne $Expected) {
        throw "$Relative expected [$Expected] but was [$actual]"
    }
}

function Expect-Lines {
    param([string]$Relative, [string[]]$Expected)
    $actual = @((Get-Text $Relative) -split "`n")
    if ($actual.Count -ne $Expected.Count) {
        throw "$Relative has $($actual.Count) line(s), expected $($Expected.Count)"
    }
    for ($index = 0; $index -lt $Expected.Count; $index++) {
        if ($actual[$index] -cne $Expected[$index]) {
            throw "$Relative line $($index + 1) expected [$($Expected[$index])] but was [$($actual[$index])]"
        }
    }
}

function Expect-Contains {
    param([string]$Relative, [string]$Needle)
    if (-not (Get-Text $Relative).Contains($Needle)) {
        throw "$Relative does not contain [$Needle]"
    }
}

function Expect-Missing {
    param([string]$Relative)
    $path = Join-Path (Get-Location).Path $Relative
    if (Test-Path -LiteralPath $path) {
        throw "path should not exist: $Relative"
    }
}

try {
    switch ($Case) {
        '0001' { Expect-Exact 'hello.txt' 'hello lab' }
        '0002' { Expect-Exact 'notes/summary.md' "# Summary`nThe harness lab is ready." }
        '0003' { Expect-Exact 'CHANGELOG.md' "# Changelog`n`n- initial fixture`n- added by the lab" }
        '0004' { Expect-Exact 'src/greeting.txt' 'Hello, Ramya!' }
        '0005' {
            if ((Get-Text 'src/app.txt').Contains('TODO')) {
                throw 'src/app.txt still contains TODO'
            }
            Expect-Contains 'src/app.txt' 'greeting: ready'
            Expect-Contains 'src/app.txt' 'status: draft'
        }
        '0006' { Expect-Exact 'answer.txt' '15' }
        '0007' { Expect-Exact 'total.txt' '60' }
        '0008' {
            $config = Get-Text 'config.json' | ConvertFrom-Json
            if ($config.name -cne 'lab') { throw "config.json name was [$($config.name)]" }
            if ([int]$config.retries -ne 3) { throw "config.json retries was [$($config.retries)]" }
            if ($config.enabled -ne $true) { throw "config.json enabled was [$($config.enabled)]" }
        }
        '0009' { Expect-Lines 'sorted.txt' @('apple', 'apple', 'banana', 'fig', 'pear') }
        '0010' { Expect-Lines 'unique.txt' @('pear', 'apple', 'fig', 'banana') }
        '0011' { Expect-Exact 'upper.txt' 'RAMYA HARNESS LAB' }
        '0012' { Expect-Exact 'count.txt' '6' }
        '0013' { Expect-Exact 'first.txt' '2026-10-20 boot ok' }
        '0014' { Expect-Lines 'combined.txt' @('alpha', 'beta') }
        '0015' {
            Expect-Exact 'new/greeting.txt' 'old greeting'
            Expect-Missing 'old/greeting.txt'
        }
        '0016' {
            Expect-Missing 'delete-me.txt'
            Expect-Exact 'deleted.txt' 'gone'
        }
        '0017' {
            Expect-Exact 'tree/one/a.txt' 'one'
            Expect-Exact 'tree/two/b.txt' 'two'
            Expect-Exact 'tree/three/c.txt' 'three'
        }
        '0018' {
            $lines = @((Get-Text 'report.md') -split "`n")
            if ($lines.Count -ne 2) {
                throw "report.md has $($lines.Count) line(s), expected 2"
            }
            $expected = @('- readme: README.md', '- numbers: data/numbers.txt')
            foreach ($line in $lines) {
                if ($expected -notcontains $line) {
                    throw "report.md has unexpected line [$line]"
                }
            }
        }
        '0019' {
            $lines = @((Get-Text 'src/app.txt') -split "`n")
            $last = $lines[$lines.Count - 1]
            if ($last -cne 'version: 1') {
                throw "src/app.txt last line expected [version: 1] but was [$last]"
            }
            Expect-Contains 'src/app.txt' 'TODO: greet the user'
            Expect-Contains 'src/app.txt' 'status: draft'
        }
        '0020' {
            $keep = Get-Text 'keep.txt'
            $copy = Get-Text 'copy.txt'
            if ($keep -cne 'keep this file unchanged') {
                throw "keep.txt was changed: [$keep]"
            }
            if ($copy -cne $keep) {
                throw "copy.txt [$copy] does not match keep.txt [$keep]"
            }
        }
        default { throw "unknown verification case: $Case" }
    }
}
catch {
    Write-Output "FAIL $Case : $($_.Exception.Message)"
    exit 1
}

Write-Output "PASS $Case"
exit 0
